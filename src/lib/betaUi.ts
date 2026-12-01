import { useSyncExternalStore } from "react";
import { useUi } from "../stores/ui";

/**
 * BETA UI: the opt-in "Focus" shell built on kit: one centered
 * column, rows that grow into the reader, a floating ⌘K command bar, and
 * kit tokens across every screen. Per-device, stored in
 * localStorage, so trying it never touches synced settings. The flag is
 * mirrored onto <html data-ui="beta"> so CSS can restyle without React
 * re-rendering every row.
 */
const KEY = "comail:betaUi";
const listeners = new Set<() => void>();

function read(): boolean {
  try {
    return localStorage.getItem(KEY) === "1";
  } catch {
    return false;
  }
}

// Dev review: `?beta=1` / `?beta=0` on the URL flips the flag (dev builds only).
if (import.meta.env.DEV && typeof window !== "undefined") {
  const flag = new URLSearchParams(window.location.search).get("beta");
  if (flag === "1" || flag === "0") {
    try {
      localStorage.setItem(KEY, flag);
    } catch {
      /* storage blocked */
    }
  }
}

let enabled = typeof window !== "undefined" && read();

function mirror() {
  if (typeof document === "undefined") return;
  if (enabled) document.documentElement.dataset.ui = "beta";
  else delete document.documentElement.dataset.ui;
}
mirror();

export function setBetaUi(next: boolean) {
  if (next === enabled) return;
  // Switching shells unmounts the composer even when its thread stays open.
  const ui = useUi.getState();
  if (ui.composerDirty) {
    ui.set({
      panel: null, paletteOpen: false, composerConfirmOpen: true,
      composerDestination: () => setBetaUi(next),
    });
    return;
  }
  // An autosaved session may have a newer body than its initial fields.
  if (ui.composer && ui.editingDraftId != null) ui.closeComposer();
  enabled = next;
  try {
    localStorage.setItem(KEY, next ? "1" : "0");
  } catch {
    /* storage blocked: the flag lasts for this session only */
  }
  mirror();
  listeners.forEach((l) => l());
}

export const toggleBetaUi = () => setBetaUi(!enabled);

/** The menu shortcut opens the Focus view menu or focuses its pinned sidebar. */
export const FOCUS_VIEW_MENU_EVENT = "comail:focus-view-menu";
export const isBetaUi = () => enabled;

/** Close a standalone composer before changing screens in Focus. */
export function leaveFocusCompose(): boolean {
  const ui = useUi.getState();
  if (ui.composer == null || ui.composer.replyTo != null) return true;
  if (ui.composerDirty) {
    ui.set({ composerConfirmOpen: true });
    return false;
  }
  ui.closeComposer();
  return true;
}

const subscribe = (notify: () => void) => {
  listeners.add(notify);
  return () => listeners.delete(notify);
};

export function useBetaUi(): boolean {
  return useSyncExternalStore(subscribe, isBetaUi, () => false);
}

/** Whether animations should play (users who ask for reduced motion get end states). */
export function motionAllowed(): boolean {
  return typeof window === "undefined" || !window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/* ---- BETA layout: list/reader width (per device) ----------------------- */
const WIDE_KEY = "comail:betaFullWidth";
const wideListeners = new Set<() => void>();
let fullWidth = (() => {
  try {
    return typeof window !== "undefined" && localStorage.getItem(WIDE_KEY) === "1";
  } catch {
    return false;
  }
})();

/** Full width: the mail list and the open email use the whole window
 *  instead of a comfortable centered column. */
export function setBetaFullWidth(next: boolean) {
  if (next === fullWidth) return;
  fullWidth = next;
  try {
    localStorage.setItem(WIDE_KEY, next ? "1" : "0");
  } catch {
    /* storage blocked: lasts for this session */
  }
  wideListeners.forEach((l) => l());
}
export const toggleBetaFullWidth = () => setBetaFullWidth(!fullWidth);
export function useBetaFullWidth(): boolean {
  return useSyncExternalStore(
    (n) => {
      wideListeners.add(n);
      return () => wideListeners.delete(n);
    },
    () => fullWidth,
    () => false,
  );
}

/* ---- BETA layout: open-email width (per device) ------------------------- */
const READER_WIDE_KEY = "comail:betaReaderFullWidth";
const readerListeners = new Set<() => void>();
let readerFullWidth = (() => {
  try {
    return typeof window !== "undefined" && localStorage.getItem(READER_WIDE_KEY) === "1";
  } catch {
    return false;
  }
})();

/** Full-width open email: off keeps the message at a readable line length
 *  even when the list itself is full width. */
export function setBetaReaderFullWidth(next: boolean) {
  if (next === readerFullWidth) return;
  readerFullWidth = next;
  try {
    localStorage.setItem(READER_WIDE_KEY, next ? "1" : "0");
  } catch {
    /* storage blocked: lasts for this session */
  }
  readerListeners.forEach((l) => l());
}
export function useBetaReaderFullWidth(): boolean {
  return useSyncExternalStore(
    (n) => {
      readerListeners.add(n);
      return () => readerListeners.delete(n);
    },
    () => readerFullWidth,
    () => false,
  );
}


/** Focus-only layout preferences, remembered on this device. */
function focusPreference(key: string) {
  const subscribers = new Set<() => void>();
  let value = false;
  try {
    value = typeof window !== "undefined" && localStorage.getItem(key) === "1";
  } catch {
    // Storage can be disabled in some browser previews.
  }
  const subscribe = (notify: () => void) => {
    subscribers.add(notify);
    return () => subscribers.delete(notify);
  };
  const snapshot = () => value;
  return {
    useValue: () => useSyncExternalStore(subscribe, snapshot, () => false),
    setValue(next: boolean) {
      if (next === value) return;
      value = next;
      try {
        localStorage.setItem(key, next ? "1" : "0");
      } catch {
        // The preference still applies for this session.
      }
      subscribers.forEach((notify) => notify());
    },
  };
}

const toolbarIcons = focusPreference("comail:focusToolbarIcons");
export const useFocusToolbarIcons = toolbarIcons.useValue;
export const setFocusToolbarIcons = toolbarIcons.setValue;
const sidebarPinned = focusPreference("comail:focusSidebarPinned");
export const useFocusSidebarPinned = sidebarPinned.useValue;
export const setFocusSidebarPinned = sidebarPinned.setValue;
