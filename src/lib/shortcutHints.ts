import { useSyncExternalStore } from "react";

/**
 * "Show shortcut hints" (Settings > Appearance). Off hides the key badges
 * around the app (⌘1 on tabs while ⌘ is held, Esc beside Close, the Send
 * hint in the composer...). Shortcuts keep working, tooltips still name
 * them, and the screens that teach them (Keyboard shortcuts help, the key
 * editor, onboarding) keep theirs via [data-keep-shortcuts].
 *
 * Per device, stored in localStorage, and mirrored onto
 * <html data-shortcut-hints="off"> so one CSS rule (themes/app.css) hides
 * every badge without re-rendering anything.
 */
const KEY = "comail:showShortcutHints";
const listeners = new Set<() => void>();

let show = (() => {
  try {
    return typeof window === "undefined" || localStorage.getItem(KEY) !== "0";
  } catch {
    return true;
  }
})();

function mirror() {
  if (typeof document === "undefined") return;
  if (show) delete document.documentElement.dataset.shortcutHints;
  else document.documentElement.dataset.shortcutHints = "off";
}
mirror();

// Other windows (the pop-out composer) follow a change made in Settings.
if (typeof window !== "undefined") {
  window.addEventListener("storage", (e) => {
    if (e.key !== KEY) return;
    show = e.newValue !== "0";
    mirror();
    listeners.forEach((l) => l());
  });
}

export function setShowShortcutHints(next: boolean) {
  if (next === show) return;
  show = next;
  try {
    localStorage.setItem(KEY, next ? "1" : "0");
  } catch {
    /* storage blocked: lasts for this session */
  }
  mirror();
  listeners.forEach((l) => l());
}

export const showShortcutHints = () => show;

export function useShowShortcutHints(): boolean {
  return useSyncExternalStore(
    (n) => {
      listeners.add(n);
      return () => listeners.delete(n);
    },
    () => show,
    () => true,
  );
}
