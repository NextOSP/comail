import { useEffect, useMemo, useState, type ReactNode } from "react";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { useTranslation } from "react-i18next";
import type { MessageDetail } from "../../ipc/types";
import { useSettings } from "../../queries/hooks";
import {
  TRANSLATE_LANGUAGES,
  baseLanguage,
  clearTranslation,
  detectMessageLanguage,
  dismissOffer,
  languageName,
  messagePlainText,
  neverOfferFor,
  sameLanguage,
  setShowOriginal,
  translateMessage,
  translateTarget,
  useTranslations,
} from "../../lib/translate";
import { DropdownMenu } from "../kit/dropdown-menu/dropdown-menu";
import { motionTokens } from "../kit/motion-tokens";
import { TextShimmer } from "../kit/text-shimmer/text-shimmer";
import { Button, IconButton } from "../ui/Button";
import { Icon } from "../ui/Icon";
import s from "./MessageTranslate.module.css";

const fade = { duration: motionTokens.duration.fast, ease: [...motionTokens.ease.standard] as [number, number, number, number] };

/** The language picker: every offered language, named in the app language
 *  with its own name beside it, filterable. */
function LanguagePicker({ value, onPick, label }: { value: string; onPick: (code: string) => void; label: string }) {
  const { t } = useTranslation();
  const items = useMemo(
    () =>
      TRANSLATE_LANGUAGES.map((code) => ({
        id: code,
        label: languageName(code),
        detail: languageName(code, code),
        current: sameLanguage(code, value),
        onSelect: () => onPick(code),
      })),
    [value, onPick],
  );
  return (
    <DropdownMenu
      label={label}
      items={items}
      align="end"
      dense
      filter={{ placeholder: t("thread:translate.findLanguage"), empty: t("thread:translate.noLanguage") }}
    />
  );
}

/**
 * The message body with translation around it. Mail detected (on device) in
 * another language gets a slim "Translate" offer; a translation streams in
 * paragraph by paragraph over the dimmed original, with Original/Translation,
 * a language picker and a status line naming the engine.
 */
export function MessageTranslate({ message, children }: { message: MessageDetail; children: ReactNode }) {
  const { t } = useTranslation();
  const reduced = useReducedMotion() ?? false;
  const { data: settings } = useSettings();
  const entry = useTranslations((st) => st.entries[message.id]);
  const dismissed = useTranslations((st) => st.dismissed[message.id] === true);
  const neverFor = useTranslations((st) => st.neverFor);
  const target = translateTarget(settings);
  const [detected, setDetected] = useState<string | null>(null);

  const bodyReady = message.bodyState !== "fetching" && !(message.bodyState === "none" && !message.textBody);
  useEffect(() => {
    if (!bodyReady || message.isOutgoing || message.isDraft) return;
    let live = true;
    void detectMessageLanguage(message).then((d) => {
      if (live && d && d.confidence >= 0.7) setDetected(d.code);
    });
    return () => {
      live = false;
    };
    // The detection is cached per message id; the body arriving re-runs it.
  }, [message.id, bodyReady]); // eslint-disable-line react-hooks/exhaustive-deps

  const source = entry?.source ?? detected;
  const sourceName = source ? languageName(source) : null;
  const offer =
    !entry &&
    settings?.translateOffer !== false &&
    detected != null &&
    !sameLanguage(detected, target) &&
    !dismissed &&
    !neverFor.includes(baseLanguage(detected));

  if (offer && detected) {
    return (
      <>
        <div className={`co-fade-in ${s.offer}`} role="region" aria-label={t("thread:translate.offerLabel")}>
          <Icon name="translate" size={14} className={s.offerIcon} />
          <span className={s.offerText}>{t("thread:translate.writtenIn", { language: sourceName })}</span>
          <span className={s.offerSep} aria-hidden>
            ·
          </span>
          <button type="button" className={s.offerAction} onClick={() => void translateMessage(message, target, detected)}>
            {t("thread:translate.translateTo", { language: languageName(target) })}
          </button>
          <span className={s.offerTools}>
            <DropdownMenu
              label={t("thread:translate.more")}
              iconOnly
              dense
              icon={<Icon name="dots" size={14} filled />}
              filter={{ placeholder: t("thread:translate.findLanguage"), empty: t("thread:translate.noLanguage") }}
              items={[
                ...TRANSLATE_LANGUAGES.filter((c) => !sameLanguage(c, target) && !sameLanguage(c, detected)).map((code) => ({
                  id: code,
                  label: t("thread:translate.translateTo", { language: languageName(code) }),
                  detail: languageName(code, code),
                  onSelect: () => void translateMessage(message, code, detected),
                })),
                {
                  id: "never",
                  label: t("thread:translate.neverFor", { language: sourceName }),
                  separatorBefore: true,
                  onSelect: () => neverOfferFor(detected),
                },
              ]}
            />
            <IconButton icon="close" size="xs" label={t("thread:translate.dismiss")} onClick={() => dismissOffer(message.id)} />
          </span>
        </div>
        {children}
      </>
    );
  }

  if (!entry) return <>{children}</>;

  const busy = entry.phase === "translating";
  const showTranslation = !entry.showOriginal && entry.phase !== "error";
  const engine =
    entry.engine === "on_device" ? t("thread:translate.onDevice") : entry.engine ? entry.engine : null;

  let status: { key: string; node: ReactNode };
  if (entry.phase === "error")
    status = {
      key: "error",
      node: (
        <span className={s.statusError} title={entry.error ?? undefined}>
          <Icon name="alert" size={13} />
          {t("thread:translate.failed")}
        </span>
      ),
    };
  else if (busy)
    status = {
      key: `busy-${entry.target}`,
      node: <TextShimmer>{t("thread:translate.translating", { language: languageName(entry.target) })}</TextShimmer>,
    };
  else
    status = {
      key: `done-${entry.target}-${entry.showOriginal}`,
      node: (
        <span className={s.statusDone}>
          {entry.showOriginal
            ? t("thread:translate.showingOriginal", { language: sourceName ?? t("thread:translate.original") })
            : sourceName
              ? t("thread:translate.translatedFrom", { language: sourceName })
              : t("thread:translate.translated")}
          {engine && !entry.showOriginal && <span className={s.engine}>{engine}</span>}
        </span>
      ),
    };

  // Streaming: translated paragraphs so far, then the rest of the original, dimmed.
  const original = messagePlainText(message).split(/\n{2,}/).filter((p) => p.trim());
  const translated = entry.text ? entry.text.split(/\n{2,}/) : [];
  const pending = busy ? original.slice(translated.length) : [];

  return (
    <>
      <div className={`co-fade-in ${s.bar}`} data-phase={entry.phase} role="region" aria-label={t("thread:translate.barLabel")}>
        <Icon name="translate" size={14} className={s.barIcon} />
        <div className={s.status} aria-live="polite">
          <AnimatePresence initial={false}>
            <motion.span
              key={status.key}
              className={s.statusItem}
              initial={reduced ? false : { opacity: 0 }}
              animate={{ opacity: 1, transition: fade }}
              exit={{ opacity: 0, transition: { duration: reduced ? 0 : 0.1 } }}
            >
              {status.node}
            </motion.span>
          </AnimatePresence>
        </div>
        {entry.phase === "error" ? (
          <Button size="sm" variant="secondary" icon="refresh" onClick={() => void translateMessage(message, entry.target, entry.source)}>
            {t("thread:translate.retry")}
          </Button>
        ) : (
          <div className={s.toggle} role="radiogroup" aria-label={t("thread:translate.view")}>
            {[
              { on: entry.showOriginal, label: t("thread:translate.original"), show: true },
              { on: !entry.showOriginal, label: t("thread:translate.translation"), show: false },
            ].map((o) => (
              <button
                key={o.label}
                type="button"
                role="radio"
                aria-checked={o.on}
                className={s.toggleOption}
                data-on={o.on || undefined}
                onClick={() => setShowOriginal(message.id, o.show)}
              >
                {o.on && (
                  <motion.span
                    layoutId={`translate-toggle-${message.id}`}
                    className={s.toggleHighlight}
                    transition={reduced ? { duration: 0 } : motionTokens.spring.morph}
                  />
                )}
                <span className={s.toggleLabel}>{o.label}</span>
              </button>
            ))}
          </div>
        )}
        <span className={s.quietMenu}>
          <LanguagePicker
            value={entry.target}
            label={languageName(entry.target)}
            onPick={(code) => void translateMessage(message, code, entry.source)}
          />
        </span>
        <IconButton icon="close" size="xs" label={t("thread:translate.close")} onClick={() => clearTranslation(message.id)} />
      </div>

      {showTranslation ? (
        <div className={s.body} lang={entry.target} aria-busy={busy || undefined}>
          {translated.length === 0 && busy ? (
            <div className={s.pendingAll}>
              {original.map((p, i) => (
                <p key={i} className={s.pending} lang={source ?? undefined}>
                  {p}
                </p>
              ))}
            </div>
          ) : (
            <>
              {translated.map((p, i) => (
                <p key={i} className={busy && !reduced ? s.live : undefined}>
                  {p}
                </p>
              ))}
              {pending.map((p, i) => (
                <p key={`o${i}`} className={s.pending} lang={source ?? undefined}>
                  {p}
                </p>
              ))}
            </>
          )}
        </div>
      ) : (
        children
      )}
    </>
  );
}
