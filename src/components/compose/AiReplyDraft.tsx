import { useCallback, useEffect, useId, useRef, useState } from "react";
import type { KeyboardEvent as ReactKeyboardEvent } from "react";
import { AnimatePresence, animate, motion, useReducedMotion } from "motion/react";
import type { AnimationPlaybackControls } from "motion/react";
import { useTranslation } from "react-i18next";
import { call } from "../../ipc/commands";
import { MOD_LABEL } from "../../lib/format";
import { errorMessage } from "../../ipc/errors";
import { subscribeEvent } from "../../ipc/events";
import type { ReplyLength, ReplyTone } from "../../ipc/types";
import { motionTokens } from "../kit/motion-tokens";
import { TextShimmer } from "../kit/text-shimmer/text-shimmer";
import { Button, IconButton } from "../ui/Button";
import { Icon } from "../ui/Icon";
import s from "./AiReplyDraft.module.css";

type Phase = "empty" | "thinking" | "streaming" | "rewriting" | "ready" | "error";
type Style = { tone: ReplyTone; length: ReplyLength };

const TONES: ReplyTone[] = ["friendly", "concise", "formal"];
const LENGTHS: ReplyLength[] = ["short", "medium", "long"];
const STYLE_KEY = "comail:reply-draft-style";

/** The last tone and length the reader picked, so the next reply starts there. */
function savedStyle(): Style {
  try {
    const v = JSON.parse(localStorage.getItem(STYLE_KEY) ?? "{}") as Partial<Style>;
    return {
      tone: TONES.includes(v.tone as ReplyTone) ? (v.tone as ReplyTone) : "friendly",
      length: LENGTHS.includes(v.length as ReplyLength) ? (v.length as ReplyLength) : "medium",
    };
  } catch {
    return { tone: "friendly", length: "medium" };
  }
}

/** Springs the draft box to its content height as text streams in or a
 *  rewrite changes length. A width change cuts straight to the new height. */
function useAutoHeight(reduced: boolean, mounted: boolean) {
  const outer = useRef<HTMLDivElement>(null);
  const inner = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const box = outer.current;
    const content = inner.current;
    if (!box || !content || typeof ResizeObserver === "undefined") return;
    let height = content.offsetHeight;
    let width = content.offsetWidth;
    let controls: AnimationPlaybackControls | undefined;
    const release = () => {
      box.style.height = "";
      box.style.overflow = "";
      controls = undefined;
    };
    const observer = new ResizeObserver(() => {
      const nextHeight = content.offsetHeight;
      const nextWidth = content.offsetWidth;
      const resized = nextWidth !== width;
      width = nextWidth;
      if (nextHeight === height) return;
      const from = controls ? box.getBoundingClientRect().height : height;
      height = nextHeight;
      controls?.stop();
      if (reduced || resized) return release();
      box.style.overflow = "hidden";
      controls = animate(box, { height: [from, nextHeight] }, { ...motionTokens.spring.snappy, onComplete: release });
    });
    observer.observe(content);
    return () => {
      observer.disconnect();
      controls?.stop();
    };
  }, [reduced, mounted]);
  return { outer, inner };
}

/** A compact radio group; arrow keys move the choice and one pill glides to it. */
function Pills<T extends string>({
  label,
  options,
  value,
  onChange,
  reduced,
}: {
  label: string;
  options: { value: T; label: string }[];
  value: T;
  onChange: (value: T) => void;
  reduced: boolean;
}) {
  const highlight = useId();
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const onKeyDown = (e: ReactKeyboardEvent<HTMLButtonElement>, index: number) => {
    const last = options.length - 1;
    const next =
      e.key === "ArrowRight" || e.key === "ArrowDown"
        ? index === last ? 0 : index + 1
        : e.key === "ArrowLeft" || e.key === "ArrowUp"
          ? index === 0 ? last : index - 1
          : e.key === "Home" ? 0 : e.key === "End" ? last : -1;
    if (next < 0) return;
    e.preventDefault();
    e.stopPropagation();
    const option = options[next];
    if (!option) return;
    onChange(option.value);
    refs.current[next]?.focus();
  };
  return (
    <div className={s.pills} role="radiogroup" aria-label={label}>
      {options.map((o, i) => {
        const selected = o.value === value;
        return (
          <button
            key={o.value}
            ref={(node) => {
              refs.current[i] = node;
            }}
            type="button"
            role="radio"
            aria-checked={selected}
            tabIndex={selected ? 0 : -1}
            className={s.pill}
            data-selected={selected || undefined}
            onClick={() => {
              if (!selected) onChange(o.value);
            }}
            onKeyDown={(e) => onKeyDown(e, i)}
          >
            {selected && (
              <motion.span
                layoutId={highlight}
                className={s.pillHighlight}
                aria-hidden="true"
                transition={reduced ? { duration: 0 } : motionTokens.spring.morph}
              />
            )}
            <span className={s.pillLabel}>{o.label}</span>
          </button>
        );
      })}
    </div>
  );
}

export interface AiReplyDraftProps {
  threadId: number;
  replyToMessageId: number | null;
  senderName: string | null;
  /** The app appends the account's signature, so the model skips its sign-off. */
  hasSignature: boolean;
  voice: boolean;
  /** Model shown on the draft ("" hides it). */
  model: string;
  /** Short reply options from `ai_quick_replies`; null while they load. */
  suggestions: string[] | null;
  onInsert: (text: string) => void;
  onClose: () => void;
  /** True once a draft exists or is being written, so the composer keeps the
   *  panel open after the reader starts typing in the body. */
  onActiveChange?: (active: boolean) => void;
}

/**
 * Reply with AI, under the reply body: pick a quick reply (or just Draft
 * reply) and the model streams a full email with a greeting; Tone and Length
 * rewrite it with one crossfade, the finished draft is editable, and Insert
 * (⌘↵ inside the panel) moves it into the reply.
 */
export function AiReplyDraft({
  threadId,
  replyToMessageId,
  senderName,
  hasSignature,
  voice,
  model,
  suggestions,
  onInsert,
  onClose,
  onActiveChange,
}: AiReplyDraftProps) {
  const { t } = useTranslation();
  const reduced = useReducedMotion() ?? false;
  const [style, setStyle] = useState<Style>(savedStyle);
  const [picked, setPicked] = useState<string | null>(null);
  const [phase, setPhase] = useState<Phase>("empty");
  const { outer, inner } = useAutoHeight(reduced, phase !== "empty");
  const [version, setVersion] = useState(0);
  const [chunks, setChunks] = useState<string[]>([]);
  const [text, setText] = useState("");
  const [lockHeight, setLockHeight] = useState<number>();
  const [error, setError] = useState("");
  const [announcement, setAnnouncement] = useState("");

  /** The draft including the reader's edits. */
  const current = useRef("");
  /** Bumped per run; a finished request that isn't the latest is ignored. */
  const runId = useRef(0);
  const latest = useRef({ threadId, replyToMessageId, senderName, hasSignature, voice });
  useEffect(() => {
    latest.current = { threadId, replyToMessageId, senderName, hasSignature, voice };
  });
  useEffect(() => () => void (runId.current += 1), []);

  const hasText = text.length > 0 || chunks.length > 0;
  const busy = phase === "thinking" || phase === "streaming" || phase === "rewriting";

  useEffect(() => {
    onActiveChange?.(phase !== "empty");
  }, [phase, onActiveChange]);

  const run = useCallback(
    async (mode: "draft" | "rewrite", next: Style, intent: string | null) => {
      const id = ++runId.current;
      const stale = () => runId.current !== id;
      const { threadId, replyToMessageId, senderName, hasSignature, voice } = latest.current;
      const previous = current.current;
      if (mode === "draft" && previous) setLockHeight(inner.current?.offsetHeight);
      setError("");
      setPhase(mode === "draft" ? "thinking" : "rewriting");
      setAnnouncement(t(mode === "draft" ? "compose:replyDraft.announceDrafting" : "compose:replyDraft.announceRewriting"));

      const finish = (final: string) => {
        current.current = final;
        setText(final);
        setChunks([]);
        setPhase("ready");
        setLockHeight(undefined);
        setAnnouncement(t("compose:replyDraft.announceReady"));
      };

      const requestId = mode === "draft" && !reduced ? crypto.randomUUID() : undefined;
      let streamed = "";
      let pending = "";
      let frame = 0;
      const flush = () => {
        frame = 0;
        if (stale() || !pending) return;
        const chunk = pending;
        pending = "";
        if (!streamed) {
          const lead = chunk.trimStart();
          if (!lead) return;
          streamed = lead;
          setVersion((v) => v + 1);
          setText("");
          setChunks([lead]);
          setPhase("streaming");
        } else {
          streamed += chunk;
          setChunks((list) => [...list, chunk]);
        }
      };
      const unlisten = requestId
        ? await subscribeEvent("ai:draft:token", (e) => {
            if (e.requestId !== requestId || stale()) return;
            pending += e.delta;
            if (!frame) frame = requestAnimationFrame(flush);
          })
        : () => {};
      try {
        const instruction =
          mode === "rewrite"
            ? "Rewrite this draft in the chosen tone and length. Keep what it says, its facts and its intent."
            : intent
              ? `Write the reply. The gist the user picked: "${intent}". Turn it into a complete email.`
              : "Write the natural reply to the latest message, answering what it asks.";
        const final = await call("ai_draft", {
          threadId,
          replyToMessageId,
          instruction,
          currentDraft: mode === "rewrite" ? previous : null,
          senderName,
          voice,
          hasSignature,
          tone: next.tone,
          length: next.length,
          requestId,
        });
        if (frame) cancelAnimationFrame(frame);
        if (stale()) return;
        const clean = final.trim();
        if (!clean) throw new Error(t("compose:replyDraft.empty"));
        if (!streamed) setVersion((v) => v + 1);
        // Let the last streamed words finish fading in before the text turns editable.
        if (streamed && !reduced) await new Promise((r) => setTimeout(r, 150));
        if (stale()) return;
        finish(clean);
      } catch (err) {
        if (frame) cancelAnimationFrame(frame);
        if (stale()) return;
        const reason = errorMessage(err);
        setError(reason);
        if (streamed) {
          current.current = streamed.trimEnd();
          setText(streamed.trimEnd());
        }
        setChunks([]);
        setPhase("error");
        setLockHeight(undefined);
        setAnnouncement(`${t("compose:replyDraft.failedTitle")} ${reason}`);
      } finally {
        unlisten();
      }
    },
    [inner, reduced, t],
  );

  const changeStyle = (next: Style) => {
    setStyle(next);
    try {
      localStorage.setItem(STYLE_KEY, JSON.stringify(next));
    } catch {
      /* private mode: the choice just isn't remembered */
    }
    if (phase === "empty") return;
    // A finished draft is restyled; one still being written starts over.
    const restart = phase === "thinking" || phase === "streaming" || (phase === "error" && !current.current);
    void run(restart ? "draft" : "rewrite", next, picked);
  };

  const pick = (intent: string) => {
    setPicked(intent);
    void run("draft", style, intent);
  };
  const regenerate = () => void run("draft", style, picked);

  const insert = () => {
    if (phase !== "ready") return;
    const draft = current.current.trim();
    if (draft) onInsert(draft);
  };

  const onKeyDown = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
      // ⌘↵ sends the reply everywhere else in the composer; in here it inserts.
      e.preventDefault();
      e.stopPropagation();
      insert();
    } else if (e.key === "Escape" && busy) {
      e.stopPropagation();
      runId.current += 1;
      setChunks([]);
      setLockHeight(undefined);
      setPhase(current.current ? "ready" : "empty");
    }
  };

  const editable = phase === "ready" || (phase === "error" && text.length > 0);
  const showSkeleton = phase === "thinking" && !hasText;
  const showErrorBlock = phase === "error" && !hasText;
  const dim = (phase === "thinking" || phase === "rewriting") && hasText;
  const fade = { duration: reduced ? 0 : 0.16, ease: [...motionTokens.ease.standard] as [number, number, number, number] };
  const exitFade = { opacity: 0, transition: { duration: reduced ? 0 : 0.1 } };

  let status: { key: string; node: React.ReactNode } | null = null;
  if (phase === "thinking")
    status = hasText
      ? { key: "drafting", node: <TextShimmer>{t("compose:replyDraft.drafting")}</TextShimmer> }
      : { key: "reading", node: <TextShimmer>{t("compose:replyDraft.reading")}</TextShimmer> };
  else if (phase === "streaming") status = { key: "writing", node: <TextShimmer>{t("compose:replyDraft.writing")}</TextShimmer> };
  else if (phase === "rewriting") status = { key: "rewriting", node: <TextShimmer>{t("compose:replyDraft.rewriting")}</TextShimmer> };
  else if (phase === "ready")
    status = { key: "ready", node: <><Icon name="check" size={13} />{t("compose:replyDraft.ready")}</> };
  else if (phase === "error")
    status = { key: "error", node: <><Icon name="alert" size={13} />{t("compose:replyDraft.failed")}</> };

  const toneOptions = TONES.map((v) => ({ value: v, label: t(`compose:replyDraft.tone_${v}`) }));
  const lengthOptions = LENGTHS.map((v) => ({ value: v, label: t(`compose:replyDraft.length_${v}`) }));

  const chips = (suggestions ?? []).map((q, i) => (
    <button
      key={q}
      type="button"
      style={{ animationDelay: `${(i + 1) * 60}ms` }}
      className={`co-chip-pop ${s.suggestion}`}
      aria-pressed={q === picked}
      onClick={() => pick(q)}
    >
      {q}
    </button>
  ));

  // Idle: one slim row (quick replies and Draft reply). The draft card only
  // opens once there is something to show.
  if (phase === "empty") {
    return (
      <section className={`co-fade-in ${s.compact}`} aria-label={t("compose:replyDraft.title")} data-testid="ai-reply-draft">
        <Icon name="sparkle" size={13} className={s.modelMark} />
        {suggestions == null ? (
          <TextShimmer className={s.suggesting}>{t("compose:replyDraft.suggesting")}</TextShimmer>
        ) : (
          chips
        )}
        <button type="button" className={`${s.suggestion} ${s.draftChip}`} onClick={regenerate}>
          {t(suggestions?.length ? "compose:replyDraft.draftOther" : "compose:replyDraft.draft")}
        </button>
        <span className={s.grow} />
        <IconButton icon="close" size="xs" label={t("compose:replyDraft.close")} onClick={onClose} />
      </section>
    );
  }

  return (
    <section
      className={`co-fade-in ${s.root}`}
      aria-label={t("compose:replyDraft.title")}
      data-testid="ai-reply-draft"
      onKeyDown={onKeyDown}
    >
      <div className={s.top}>
        <div className={s.suggestions} role="group" aria-label={t("compose:replyDraft.suggestions")}>
          {chips}
        </div>
        <IconButton icon="close" size="xs" label={t("compose:replyDraft.close")} onClick={onClose} />
      </div>

      <div className={s.draft} data-phase={phase}>
        <div className={s.head}>
          <span className={s.model}>
            <Icon name="sparkle" size={13} className={s.modelMark} />
            <span className={s.modelTitle}>{t("compose:replyDraft.cardTitle")}</span>
            {model && <span className={s.modelName}>{model}</span>}
          </span>
          <span className={s.status} aria-hidden="true">
            <AnimatePresence initial={false}>
              {status && (
                <motion.span
                  key={status.key}
                  className={s.statusItem}
                  data-phase={phase}
                  initial={{ opacity: 0 }}
                  animate={{ opacity: 1, transition: fade }}
                  exit={exitFade}
                >
                  {status.node}
                </motion.span>
              )}
            </AnimatePresence>
          </span>
        </div>

        <div ref={outer}>
          <div
            ref={inner}
            className={s.body}
            style={lockHeight ? { minHeight: lockHeight } : undefined}
            aria-busy={busy || undefined}
          >
            <AnimatePresence initial={false}>
              {showSkeleton && (
                <motion.div key="skeleton" className={s.skeleton} aria-hidden="true" initial={{ opacity: 0 }} animate={{ opacity: 1, transition: fade }} exit={exitFade}>
                  <span style={{ width: "22%" }} />
                  <span style={{ width: "92%" }} />
                  <span style={{ width: "74%" }} />
                </motion.div>
              )}
              {showErrorBlock && (
                <motion.div key="error" className={s.errorBlock} role="alert" initial={{ opacity: 0 }} animate={{ opacity: 1, transition: fade }} exit={exitFade}>
                  <Icon name="alert" size={15} />
                  <span>
                    <span className={s.errorTitle}>{t("compose:replyDraft.failedTitle")}</span>{" "}
                    <span className={s.errorCopy}>{error}</span>
                  </span>
                </motion.div>
              )}
              {hasText && (
                <motion.div
                  key={`v${version}`}
                  initial={{ opacity: 0, y: reduced ? 0 : 2 }}
                  animate={{ opacity: dim ? 0.4 : 1, y: 0, transition: { ...fade, delay: reduced || dim ? 0 : 0.04 } }}
                  exit={exitFade}
                >
                  {chunks.length ? (
                    <div className={s.text}>
                      {chunks.map((chunk, i) => (
                        <span key={i} className={s.chunk}>
                          {chunk}
                        </span>
                      ))}
                    </div>
                  ) : (
                    <div
                      className={s.text}
                      data-editable={editable || undefined}
                      contentEditable={editable ? "plaintext-only" : false}
                      suppressContentEditableWarning
                      spellCheck={editable}
                      role={editable ? "textbox" : undefined}
                      aria-multiline={editable || undefined}
                      aria-label={editable ? t("compose:replyDraft.editable") : undefined}
                      onInput={(e) => {
                        current.current = e.currentTarget.innerText;
                      }}
                    >
                      {text}
                    </div>
                  )}
                </motion.div>
              )}
            </AnimatePresence>
          </div>
        </div>

        <div className={s.controls}>
          <span className={s.controlLabel} aria-hidden="true">
            {t("compose:replyDraft.tone")}
          </span>
          <Pills
            label={t("compose:replyDraft.tone")}
            options={toneOptions}
            value={style.tone}
            onChange={(tone) => changeStyle({ ...style, tone })}
            reduced={reduced}
          />
          <span className={s.divider} aria-hidden="true" />
          <span className={s.controlLabel} aria-hidden="true">
            {t("compose:replyDraft.length")}
          </span>
          <Pills
            label={t("compose:replyDraft.length")}
            options={lengthOptions}
            value={style.length}
            onChange={(length) => changeStyle({ ...style, length })}
            reduced={reduced}
          />
        </div>
      </div>

      <div className={s.footer}>
        <Button size="sm" variant="ghost" icon="refresh" disabled={busy} onClick={regenerate}>
          {phase === "error" ? t("compose:replyDraft.tryAgain") : t("compose:replyDraft.regenerate")}
        </Button>
        <Button
          size="sm"
          variant="primary"
          disabled={phase !== "ready"}
          title={t("compose:replyDraft.insertTip", { kbd: `${MOD_LABEL}↵` })}
          onClick={insert}
        >
          {t("compose:replyDraft.insert")}
        </Button>
      </div>
      <p className={s.srOnly} role="status" aria-live="polite">
        {announcement}
      </p>
    </section>
  );
}
