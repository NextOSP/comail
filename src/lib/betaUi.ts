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

/** Window event that toggles the Focus top bar's view menu (the BETA
 *  stand-in for the classic sidebar; fired by the ⌘\ "menu" shortcut). */
export const FOCUS_VIEW_MENU_EVENT = "comail:focus-view-menu";
export const isBetaUi = () => enabled;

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

/** Focus top bar: icons only for Calendar, Compose and the account menu.
 *  Remembered on this device. */
const TOOLBAR_ICONS_KEY = "comail:focusToolbarIcons";
const toolbarIconsListeners = new Set<() => void>();
let toolbarIcons = (() => {
  try {
    // Icon-only is the default; only an explicit "0" brings the labels back.
    return typeof window === "undefined" || localStorage.getItem(TOOLBAR_ICONS_KEY) !== "0";
  } catch {
    return true;
  }
})();
export function setFocusToolbarIcons(next: boolean) {
  if (next === toolbarIcons) return;
  toolbarIcons = next;
  try {
    localStorage.setItem(TOOLBAR_ICONS_KEY, next ? "1" : "0");
  } catch {
    /* storage blocked: lasts for this session */
  }
  toolbarIconsListeners.forEach((l) => l());
}
export function useFocusToolbarIcons(): boolean {
  return useSyncExternalStore(
    (n) => {
      toolbarIconsListeners.add(n);
      return () => toolbarIconsListeners.delete(n);
    },
    () => toolbarIcons,
    () => true,
  );
}

// Focus: the row of unified mailbox buttons (Inbox, Starred, Sent...) in the
// top bar. On by default; folders are always in the view menu too.
const MAILBOX_BAR_KEY = "comail:focusMailboxBar";
const mailboxBarListeners = new Set<() => void>();
let mailboxBar = (() => {
  try {
    return typeof window === "undefined" || localStorage.getItem(MAILBOX_BAR_KEY) !== "0";
  } catch {
    return true;
  }
})();
export function setFocusMailboxBar(next: boolean) {
  if (next === mailboxBar) return;
  mailboxBar = next;
  try {
    localStorage.setItem(MAILBOX_BAR_KEY, next ? "1" : "0");
  } catch {
    /* storage blocked: lasts for this session */
  }
  mailboxBarListeners.forEach((l) => l());
}
export function useFocusMailboxBar(): boolean {
  return useSyncExternalStore(
    (n) => {
      mailboxBarListeners.add(n);
      return () => mailboxBarListeners.delete(n);
    },
    () => mailboxBar,
    () => true,
  );
}
