import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useDateFormatSync, useKeyOverridesSync, useThemeSync } from "../../App";
import { call } from "../../ipc/commands";
import { MOCK_MODE } from "../../ipc/mock";
import { closeThisWindow } from "../../lib/composeWindow";
import { initSounds } from "../../lib/sound";
import { installIframeFocusGuard, installKeyboard } from "../../keyboard/registry";
import { useUi, type ComposerState } from "../../stores/ui";
import { EventCreate } from "../calendar/EventCreate";
import { ErrorBoundary } from "../common/ErrorBoundary";
import { Toasts } from "../common/Toasts";
import { Button } from "../ui/Button";
import { Composer } from "./Composer";

/** The handed-over composer, taken once per window (StrictMode runs effects twice). */
let payload: Promise<unknown> | null = null;
function takePayload(): Promise<unknown> {
  payload ??= call("take_compose_payload", {});
  return payload;
}

async function reveal() {
  if (MOCK_MODE) return;
  try {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    const win = getCurrentWindow();
    await win.show();
    await win.setFocus();
  } catch {
    /* Rust shows it after a grace period anyway */
  }
}

/**
 * Root of a pop-out compose window (see lib/composeWindow.ts): only the
 * composer, no list or sidebar, in either layout. The window closes once the
 * composer does - after Send (the main window shows Undo Send), Save draft,
 * Discard or Esc.
 */
export function ComposeWindow() {
  useThemeSync();
  useKeyOverridesSync();
  useDateFormatSync();
  useEffect(() => installKeyboard(), []);
  useEffect(() => installIframeFocusGuard(), []);
  useEffect(() => initSounds(), []);

  const { t } = useTranslation();
  const composer = useUi((s) => s.composer);
  const [phase, setPhase] = useState<"loading" | "open" | "empty">("loading");

  useEffect(() => {
    void takePayload()
      .then((state) => {
        if (state && typeof state === "object" && "mode" in state) {
          useUi.getState().openComposer(state as ComposerState, { here: true });
          setPhase("open");
        } else {
          // Reloaded, or opened without a draft: nothing to show.
          setPhase("empty");
        }
      })
      .catch(() => setPhase("empty"))
      .finally(() => requestAnimationFrame(() => void reveal()));
  }, []);

  useEffect(() => {
    if (phase === "open" && !composer) void closeThisWindow();
  }, [phase, composer]);

  // The window's close button (and Cmd+W) asks about unsaved changes first,
  // like Esc does.
  useEffect(() => {
    if (MOCK_MODE) return;
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void import("@tauri-apps/api/window")
      .then(({ getCurrentWindow }) =>
        getCurrentWindow().onCloseRequested((event) => {
          const ui = useUi.getState();
          if (ui.composer && (ui.composerDirty || ui.composerConfirmOpen)) {
            event.preventDefault();
            ui.set({ composerConfirmOpen: true });
          }
        }),
      )
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  return (
    <div className="relative isolate flex h-full flex-col bg-bg0 text-ink" data-compose-window>
      {composer ? (
        <ErrorBoundary resetKey="compose">
          <Composer
            key={`${composer.mode}-${composer.replyTo?.id ?? "new"}-${composer.draftId ?? 0}`}
            state={composer}
          />
        </ErrorBoundary>
      ) : (
        phase === "empty" && (
          <div className="flex flex-1 flex-col items-center justify-center gap-3 px-6 text-center text-base text-ink-muted">
            <p>{t("compose:windowEmpty")}</p>
            <Button onClick={() => void closeThisWindow()}>{t("compose:close")}</Button>
          </div>
        )
      )}
      <EventCreate />
      <Toasts />
    </div>
  );
}
