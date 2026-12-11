import { useSyncExternalStore } from "react";
import { useUi } from "../stores/ui";
import { setBetaUi, useBetaUi } from "./betaUi";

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

export const isReadingPane = () => panes;

/** Whether the classic shell shows the open email beside the list. */
export function useReadingPane(): boolean {
  return useSyncExternalStore(
    (n) => {
      listeners.add(n);
      return () => listeners.delete(n);
    },
    () => panes,
    () => false,
  );
}

export function useAppLayout(): AppLayout {
  const beta = useBetaUi();
  const reading = useReadingPane();
  return beta ? "focus" : reading ? "panes" : "classic";
}

export function setAppLayout(next: AppLayout) {
  if (next === "focus") {
    setBetaUi(true);
    return;
  }
  setReadingPane(next === "panes");
  // Three panes keep the folder menu in view (on windows wide enough for it).
  if (next === "panes") useUi.getState().set({ sidebarPinned: true });
  setBetaUi(false);
}

export function toggleReadingPane() {
  setAppLayout(panes ? "classic" : "panes");
}
