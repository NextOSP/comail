import { forwardSubject, replySubject } from "./subject";
import i18n from "../i18n";
import { call } from "../ipc/commands";
import { MOCK_MODE } from "../ipc/mock";
import type { ComposeWindowEvent } from "../ipc/types";
import type { ComposerState } from "../stores/ui";

/**
 * Pop-out compose windows. The desktop app can show a draft in its own window
 * (labelled `compose-<n>`, see src-tauri/src/compose_window.rs) that loads
 * this same bundle in a compose-only mode. The main window hands the
 * composer's state to Rust, which gives it to the new window on load; when the
 * window is done it reports back to the main window ("compose:window") so the
 * list refreshes and Undo Send shows where the user is.
 */

const LABEL_PREFIX = "compose-";

function currentLabel(): string | null {
  try {
    const internals = (window as { __TAURI_INTERNALS__?: { metadata?: { currentWindow?: { label?: unknown } } } })
      .__TAURI_INTERNALS__;
    const label = internals?.metadata?.currentWindow?.label;
    return typeof label === "string" ? label : null;
  } catch {
    return null;
  }
}

/** True in a pop-out compose window (dev: `?composeWindow` previews one in the browser). */
export const IS_COMPOSE_WINDOW: boolean =
  typeof window !== "undefined" &&
  ((currentLabel()?.startsWith(LABEL_PREFIX) ?? false) ||
    (import.meta.env.DEV && MOCK_MODE && new URLSearchParams(window.location.search).has("composeWindow")));

/** Separate windows exist only in the desktop app, and never nest. */
export function canPopOut(): boolean {
  return !MOCK_MODE && !IS_COMPOSE_WINDOW;
}

/** The window title for a composer: its subject, else the kind of message. */
export function composeWindowTitle(state: ComposerState): string {
  const subject = state.initial?.subject?.trim();
  if (subject) return subject;
  if (state.replyTo && state.mode !== "new") {
    const original = state.replyTo.subject.trim();
    if (original) {
      return state.mode === "forward"
        ? forwardSubject(original, (subject) => i18n.t("compose:forwardPrefix", { subject }))
        : replySubject(original, (subject) => i18n.t("compose:replyPrefix", { subject }));
    }
  }
  return i18n.t(`compose:modeTitles.${state.mode}`);
}

/** Open `state` in a new compose window. Rejects if the window couldn't open. */
export async function openComposeWindow(state: ComposerState): Promise<void> {
  await call("open_compose_window", { composer: state, title: composeWindowTitle(state) });
}

/** Tell the main window a pop-out composer finished. Best effort. */
export async function notifyMainWindow(event: ComposeWindowEvent): Promise<void> {
  if (MOCK_MODE) return;
  try {
    const { emitTo } = await import("@tauri-apps/api/event");
    await emitTo("main", "compose:window", event);
  } catch {
    // The main window refreshes on the backend's mail:updated anyway.
  }
}

/** Close this compose window for good (any unsaved-changes prompt already
 *  ran). It disappears at once but lives a moment longer, so the send sound
 *  started on the Send click isn't cut off. */
export async function closeThisWindow(): Promise<void> {
  if (MOCK_MODE) return;
  try {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    const win = getCurrentWindow();
    await win.hide().catch(() => {});
    window.setTimeout(() => void win.destroy().catch(() => window.close()), 1500);
  } catch {
    window.close();
  }
}
