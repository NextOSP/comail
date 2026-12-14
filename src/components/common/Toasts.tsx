import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { CircleAlert, Info, X } from "lucide-react";
import { useBetaUi } from "../../lib/betaUi";
import { toastExit } from "../../lib/exitAnimation";
import { useUi, type ToastItem } from "../../stores/ui";
import { Button as KitButton } from "../kit/button/button";
import { Button, IconButton } from "../ui/Button";
import { Icon } from "../ui/Icon";
import s from "./overlays.module.css";

/** Long or titled toasts stack: text gets the full width, buttons sit on a
 *  row beneath it. Short ones ("Archived · Undo") stay on one line. */
function isStacked(t: ToastItem): boolean {
  const hasActions = !!(t.actionLabel || t.secondaryLabel);
  return !!t.title || (hasActions && t.message.length > 64);
}

function ToastBody({ toast: t, remaining }: { toast: ToastItem; remaining: number }) {
  const text = t.countdown ? t.message.replace("{s}", String(remaining)) : t.message;
  const repeat = t.repeat && t.repeat > 1 ? ` (×${t.repeat})` : "";
  if (!t.title) return <>{text}{repeat}</>;
  return (
    <>
      <span className="block font-semibold text-ink">{t.title}{repeat}</span>
      <span className="mt-0.5 block text-ink-muted">{text}</span>
    </>
  );
}

export function Toasts() {
  const { t: tr } = useTranslation();
  const toasts = useUi((s) => s.toasts);
  const dismiss = useUi((s) => s.dismissToast);
  const beta = useBetaUi();
  const [, tick] = useState(0);

  const hasCountdown = toasts.some((t) => t.countdown);
  useEffect(() => {
    if (!hasCountdown) return;
    const t = setInterval(() => tick((x) => x + 1), 250);
    return () => clearInterval(t);
  }, [hasCountdown]);

  // Stays mounted while empty so the last toast has somewhere to animate out.
  // Toasts render on <body>: the app root is its own stacking context, so a
  // toast inside it would sit under Settings and other overlays that portal
  // to <body> (behind their blurred backdrop).
  if (beta) {
    return createPortal(
      <div className={s.toastRegion}>
        {toasts.map((t) => (
          <BetaToast key={t.id} toast={t} dismissLabel={tr("common:action.dismiss")} onDismiss={() => dismiss(t.id)} />
        ))}
      </div>,
      document.body,
    );
  }

  return createPortal(
    <div className="pointer-events-none fixed inset-x-0 bottom-5 z-50 flex flex-col items-center gap-2">
      {toasts.map((t) => {
        const msLeft = Math.max(0, t.expiresAt - Date.now());
        const remaining = Math.ceil(msLeft / 1000);
        // Fraction of time elapsed, for the countdown bar (undo-send toasts).
        const progress = t.countdown && t.durationMs ? 1 - msLeft / t.durationMs : 0;
        const isError = t.kind === "error";
        const stacked = isStacked(t);
        const button = (label: string, run: (() => void) | undefined, primary: boolean) => (
          <Button
            variant="ghost"
            size="sm"
            className={`px-2 ${primary ? "font-semibold !text-accent" : "font-medium !text-ink-muted"}`}
            onClick={() => {
              run?.();
              dismiss(t.id);
            }}
          >
            {label}
          </Button>
        );
        // Main action first when stacked (read left to right), last inline.
        const main = t.actionLabel ? button(t.actionLabel, t.onAction, true) : null;
        const second = t.secondaryLabel ? button(t.secondaryLabel, t.onSecondary, false) : null;
        const actions =
          main || second ? (
            stacked ? <>{main}{second}</> : <>{second}{main}</>
          ) : null;
        return (
          <div
            key={t.id}
            ref={toastExit}
            role={isError ? "alert" : "status"}
            aria-live={isError ? "assertive" : "polite"}
            className={`co-toast-in pointer-events-auto relative flex max-w-[min(30rem,92vw)] gap-2.5 overflow-hidden rounded-card border text-base text-ink shadow-elev-2 ${
              stacked ? "w-[min(26rem,92vw)] items-start py-2.5 pr-1.5 pl-3" : "items-center py-2 pr-1.5 pl-3"
            } ${isError ? "border-danger/25" : "border-hairline bg-bg1"}`}
            style={{
              // Tint mixed into the opaque surface: a translucent danger fill
              // lets the list underneath show through the floating toast.
              ...(isError && {
                background: "color-mix(in srgb, var(--danger) 5%, var(--bg1))",
              }),
            }}
          >
            <span
              className={`shrink-0 self-start ${isError ? "text-danger" : "text-ink-faint"}`}
              style={{ marginTop: stacked ? "0.125rem" : "0.1875rem" }}
            >
              <Icon name={isError ? "alert" : "info"} size={16} />
            </span>
            <span className="flex min-w-0 grow flex-col">
              <span className="break-words py-0.5 leading-snug">
                <ToastBody toast={t} remaining={remaining} />
              </span>
              {stacked && actions && (
                <span className="-ml-2 mt-1.5 flex flex-wrap items-center gap-1">{actions}</span>
              )}
            </span>
            {!stacked && actions}
            <IconButton
              icon="close"
              size="xs"
              label={tr("common:action.dismiss")}
              className="mt-0.5 shrink-0 self-start"
              onClick={() => dismiss(t.id)}
            />
            {t.countdown && (
              // Thin progress bar draining along the bottom edge.
              <span
                className="absolute inset-x-0 bottom-0 h-0.5 bg-accent/60"
                aria-hidden
                style={{ width: `${Math.max(0, (1 - progress) * 100)}%` }}
              />
            )}
            {t.progress !== undefined && (
              <span
                className="absolute inset-x-0 bottom-0 h-0.5 overflow-hidden bg-accent/10"
                aria-hidden
              >
                <span
                  className={`co-progress-fill absolute inset-y-0 left-0 bg-accent ${
                    t.progress == null ? "is-indeterminate" : "is-loading"
                  }`}
                  style={
                    t.progress == null
                      ? undefined
                      : {
                          width: `${Math.min(100, Math.max(0, t.progress * 100))}%`,
                        }
                  }
                />
              </span>
            )}
          </div>
        );
      })}
    </div>,
    document.body,
  );
}

/** BETA: the same toast on the kit's toast card (surface, hairline, floating shadow). */
function BetaToast({
  toast: t,
  dismissLabel,
  onDismiss,
}: {
  toast: ToastItem;
  dismissLabel: string;
  onDismiss: () => void;
}) {
  const msLeft = Math.max(0, t.expiresAt - Date.now());
  const remaining = Math.ceil(msLeft / 1000);
  const progress = t.countdown && t.durationMs ? 1 - msLeft / t.durationMs : 0;
  const isError = t.kind === "error";
  const Glyph = isError ? CircleAlert : Info;
  const stacked = isStacked(t);
  const button = (label: string, run: (() => void) | undefined, primary: boolean) => (
    <KitButton
      variant="ghost"
      size="sm"
      className={primary ? s.toastAction : s.toastActionQuiet}
      onClick={() => {
        run?.();
        onDismiss();
      }}
    >
      {label}
    </KitButton>
  );
  const main = t.actionLabel ? button(t.actionLabel, t.onAction, true) : null;
  const second = t.secondaryLabel ? button(t.secondaryLabel, t.onSecondary, false) : null;
  const close = (
    <KitButton variant="ghost" size="sm" className={s.toastClose} aria-label={dismissLabel} title={dismissLabel} onClick={onDismiss}>
      <X size={14} strokeWidth={1.75} aria-hidden="true" />
    </KitButton>
  );
  return (
    <div
      ref={toastExit}
      role={isError ? "alert" : "status"}
      aria-live={isError ? "assertive" : "polite"}
      className={s.toast}
      data-kind={t.kind}
      data-layout={stacked ? "stacked" : undefined}
    >
      <span className={s.toastIcon}>
        <Glyph size={16} strokeWidth={1.75} aria-hidden="true" />
      </span>
      {stacked ? (
        <>
          <span className={s.toastMain}>
            <span className={s.toastText}>
              {t.title && <span className={s.toastTitle}>{t.title}{t.repeat && t.repeat > 1 ? ` (×${t.repeat})` : ""}</span>}
              <span className={t.title ? s.toastDetail : undefined}>
                {t.countdown ? t.message.replace("{s}", String(remaining)) : t.message}
                {!t.title && t.repeat && t.repeat > 1 ? ` (×${t.repeat})` : ""}
              </span>
            </span>
            {(main || second) && <span className={s.toastStackedActions}>{main}{second}</span>}
          </span>
          {close}
        </>
      ) : (
        <>
          <span className={s.toastText}>{t.countdown ? t.message.replace("{s}", String(remaining)) : t.message}{t.repeat && t.repeat > 1 ? ` (×${t.repeat})` : ""}</span>
          <span className={s.toastActions}>
            {second}
            {main}
            {close}
          </span>
        </>
      )}
      {t.countdown && (
        <span className={s.toastBar} aria-hidden style={{ width: `${Math.max(0, (1 - progress) * 100)}%` }} />
      )}
      {t.progress !== undefined && (
        <span className={s.toastTrack} aria-hidden>
          <span
            className={`co-progress-fill ${s.toastFill} ${t.progress == null ? "is-indeterminate" : ""}`}
            style={t.progress == null ? undefined : { width: `${Math.min(100, Math.max(0, t.progress * 100))}%` }}
          />
        </span>
      )}
    </div>
  );
}
