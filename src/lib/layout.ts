import { useSyncExternalStore } from "react";
import { useUi } from "../stores/ui";
import { isBetaUi, setBetaUi, useBetaUi } from "./betaUi";

/**
 * App layout, picked in Settings > Appearance:
 * - "classic": sidebar and a full-width list; an open email replaces the list.
 * - "panes": three panes: sidebar, list, and the open email beside the list.
 * - "focus": the Focus shell (BETA UI).
 * Focus has its own flag (betaUi.ts); the reading pane is a second
 * per-device flag for the classic shell, so neither touches synced settings.
 */
export type AppLayout = "classic" | "panes" | "focus";

const KEY = "comail:readingPane";
const listeners = new Set<() => void>();

// Dev review: `?panes=1` / `?panes=0` on the URL flips the flag (dev builds only).
if (import.meta.env.DEV && typeof window !== "undefined") {
  const flag = new URLSearchParams(window.location.search).get("panes");
  if (flag === "1" || flag === "0") {
    try {
      localStorage.setItem(KEY, flag);
    } catch {
      /* storage blocked */
    }
  }
}

let panes = (() => {
  try {
    return typeof window !== "undefined" && localStorage.getItem(KEY) === "1";
  } catch {
    return false;
  }
})();

export function setReadingPane(next: boolean) {
  if (next === panes) return;
  panes = next;
  try {
    localStorage.setItem(KEY, next ? "1" : "0");
  } catch {
    /* storage blocked: lasts for this session */
  }
  listeners.forEach((l) => l());
}

/** Whether the classic shell shows the open email beside the list (never in
 *  Focus, which keeps its own reader). */
export const isReadingPane = () => panes && !isBetaUi();

export function useReadingPane(): boolean {
  const beta = useBetaUi();
  const on = useSyncExternalStore(
    (n) => {
      listeners.add(n);
      return () => listeners.delete(n);
    },
    () => panes,
    () => false,
  );
  return on && !beta;
}

/** Three panes while the search screen is an Ask AI chat, which takes the width
 *  of both the list and the email. */
export function useAskingInPanes(): boolean {
  const asking = useUi((s) => s.searchOpen && s.searchMode === "ask");
  return useReadingPane() && asking;
}

export function useAppLayout(): AppLayout {
  const beta = useBetaUi();
  const reading = useReadingPane();
  return beta ? "focus" : reading ? "panes" : "classic";
}

const currentLayout = (): AppLayout => (isBetaUi() ? "focus" : panes ? "panes" : "classic");

export function setAppLayout(next: AppLayout) {
  if (next === currentLayout()) return;
  // Every switch remounts the open email and its inline reply: settle unsaved
  // changes first, as the Focus switch does.
  const ui = useUi.getState();
  if (ui.composerDirty) {
    ui.set({
      panel: null, paletteOpen: false, composerConfirmOpen: true,
      composerDestination: () => setAppLayout(next),
    });
    return;
  }
  if (ui.composer && ui.editingDraftId != null) ui.closeComposer();
  if (next === "focus") {
    setBetaUi(true);
    return;
  }
  // Three panes keep the folder menu in view (on windows wide enough for it).
  if (next === "panes") ui.set({ sidebarPinned: true });
  setReadingPane(next === "panes");
  setBetaUi(false);
}

export function toggleReadingPane() {
  setAppLayout(currentLayout() === "panes" ? "classic" : "panes");
}
