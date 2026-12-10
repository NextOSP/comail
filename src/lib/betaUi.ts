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
// top bar. Off by default; folders are always in the view menu too.
const MAILBOX_BAR_KEY = "comail:focusMailboxBar";
const mailboxBarListeners = new Set<() => void>();
let mailboxBar = (() => {
  try {
    return typeof window !== "undefined" && localStorage.getItem(MAILBOX_BAR_KEY) === "1";
  } catch {
    return false;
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
    () => false,
  );
}

// Focus: the floating command bar at the bottom. "full" shows the search
// field and the shortcuts that matter now, "compact" a small pill with the
// search icon and key badges only, "hidden" nothing (⌘K still opens search).
export type FocusCommandBar = "full" | "compact" | "hidden";
const COMMAND_BAR_KEY = "comail:focusCommandBar";
const commandBarListeners = new Set<() => void>();
let commandBar: FocusCommandBar = (() => {
  try {
    const v = typeof window === "undefined" ? null : localStorage.getItem(COMMAND_BAR_KEY);
    return v === "compact" || v === "hidden" ? v : "full";
  } catch {
    return "full";
  }
})();
export function setFocusCommandBar(next: FocusCommandBar) {
  if (next === commandBar) return;
  commandBar = next;
  try {
    localStorage.setItem(COMMAND_BAR_KEY, next);
  } catch {
    /* storage blocked: lasts for this session */
  }
  commandBarListeners.forEach((l) => l());
}
export function useFocusCommandBar(): FocusCommandBar {
  return useSyncExternalStore(
    (n) => {
      commandBarListeners.add(n);
      return () => commandBarListeners.delete(n);
    },
    () => commandBar,
    () => "full",
  );
}

// Focus: folders in the view menu as a tree (subfolders nested under their
// parent, opened and closed with a chevron) instead of a flat list with the
// full path under each name. On by default.
const FOLDER_TREE_KEY = "comail:focusFolderTree";
const folderTreeListeners = new Set<() => void>();
let folderTree = (() => {
  try {
    return typeof window === "undefined" || localStorage.getItem(FOLDER_TREE_KEY) !== "0";
  } catch {
    return true;
  }
})();
export function setFocusFolderTree(next: boolean) {
  if (next === folderTree) return;
  folderTree = next;
  try {
    localStorage.setItem(FOLDER_TREE_KEY, next ? "1" : "0");
  } catch {
    /* storage blocked: lasts for this session */
  }
  folderTreeListeners.forEach((l) => l());
}
export function useFocusFolderTree(): boolean {
  return useSyncExternalStore(
    (n) => {
      folderTreeListeners.add(n);
      return () => folderTreeListeners.delete(n);
    },
    () => folderTree,
    () => true,
  );
}

// Which folder branches are open in the Focus view menu, by tree node key.
// Branches start closed; the one holding the open folder opens by itself.
const FOLDER_OPEN_KEY = "comail:focusFolderOpen";
const folderOpenListeners = new Set<() => void>();
let folderOpen: ReadonlySet<string> = (() => {
  try {
    const raw = typeof window === "undefined" ? null : localStorage.getItem(FOLDER_OPEN_KEY);
    const list: unknown = raw ? JSON.parse(raw) : [];
    return new Set(Array.isArray(list) ? list.filter((k): k is string => typeof k === "string") : []);
  } catch {
    return new Set<string>();
  }
})();
const NO_OPEN: ReadonlySet<string> = new Set();
export function toggleFocusFolderOpen(key: string) {
  setFocusFolderOpen([key], !folderOpen.has(key));
}
/** Open (or close) several branches at once, e.g. the path to the open folder. */
export function setFocusFolderOpen(keys: string[], open: boolean) {
  if (keys.every((k) => folderOpen.has(k) === open)) return;
  const next = new Set(folderOpen);
  for (const k of keys) {
    if (open) next.add(k);
    else next.delete(k);
  }
  folderOpen = next;
  try {
    localStorage.setItem(FOLDER_OPEN_KEY, JSON.stringify([...next]));
  } catch {
    /* storage blocked: lasts for this session */
  }
  folderOpenListeners.forEach((l) => l());
}
export function useFocusFolderOpen(): ReadonlySet<string> {
  return useSyncExternalStore(
    (n) => {
      folderOpenListeners.add(n);
      return () => folderOpenListeners.delete(n);
    },
    () => folderOpen,
    () => NO_OPEN,
  );
}

// Focus view menu: which sections (Mailboxes, Labels, Folders) the user has
// opened or closed. A section not in here uses its default.
const MENU_SECTIONS_KEY = "comail:focusMenuSections";
const menuSectionListeners = new Set<() => void>();
let menuSections: Readonly<Record<string, boolean>> = (() => {
  try {
    const raw = typeof window === "undefined" ? null : localStorage.getItem(MENU_SECTIONS_KEY);
    const parsed: unknown = raw ? JSON.parse(raw) : {};
    return parsed && typeof parsed === "object" && !Array.isArray(parsed) ? (parsed as Record<string, boolean>) : {};
  } catch {
    return {};
  }
})();
const NO_SECTIONS: Readonly<Record<string, boolean>> = {};
export function setFocusMenuSection(key: string, open: boolean) {
  if (menuSections[key] === open) return;
  menuSections = { ...menuSections, [key]: open };
  try {
    localStorage.setItem(MENU_SECTIONS_KEY, JSON.stringify(menuSections));
  } catch {
    /* storage blocked: lasts for this session */
  }
  menuSectionListeners.forEach((l) => l());
}
export function useFocusMenuSections(): Readonly<Record<string, boolean>> {
  return useSyncExternalStore(
    (n) => {
      menuSectionListeners.add(n);
      return () => menuSectionListeners.delete(n);
    },
    () => menuSections,
    () => NO_SECTIONS,
  );
}

/* ---- Focus: open-email animation timing (per device) -------------------- */
// How long an opened email takes to grow in, and how long it waits first,
// in milliseconds. A duration of 0 turns the animation off.
export const FOCUS_OPEN_DURATIONS = [0, 200, 300, 450, 600] as const;
export const FOCUS_OPEN_DELAYS = [0, 50, 100, 200] as const;
export interface FocusOpenMotion {
  duration: number;
  delay: number;
}
const OPEN_MOTION_KEY = "comail:focusOpenMotion";
const DEFAULT_OPEN_MOTION: FocusOpenMotion = { duration: 300, delay: 0 };
const openMotionListeners = new Set<() => void>();
let openMotion: FocusOpenMotion = (() => {
  try {
    const raw = typeof window === "undefined" ? null : localStorage.getItem(OPEN_MOTION_KEY);
    const parsed = raw ? (JSON.parse(raw) as Partial<FocusOpenMotion>) : {};
    const ms = (v: unknown, fallback: number) =>
      typeof v === "number" && Number.isFinite(v) ? Math.min(Math.max(v, 0), 2000) : fallback;
    return {
      duration: ms(parsed.duration, DEFAULT_OPEN_MOTION.duration),
      delay: ms(parsed.delay, DEFAULT_OPEN_MOTION.delay),
    };
  } catch {
    return DEFAULT_OPEN_MOTION;
  }
})();
export function setFocusOpenMotion(patch: Partial<FocusOpenMotion>) {
  const next = { ...openMotion, ...patch };
  if (next.duration === openMotion.duration && next.delay === openMotion.delay) return;
  openMotion = next;
  try {
    localStorage.setItem(OPEN_MOTION_KEY, JSON.stringify(next));
  } catch {
    /* storage blocked: lasts for this session */
  }
  openMotionListeners.forEach((l) => l());
}
export function useFocusOpenMotion(): FocusOpenMotion {
  return useSyncExternalStore(
    (n) => {
      openMotionListeners.add(n);
      return () => openMotionListeners.delete(n);
    },
    () => openMotion,
    () => DEFAULT_OPEN_MOTION,
  );
}

// Focus: how threads look. "focus" is the kit look (avatars, message cards,
// accent times); "classic" uses the classic layout's thread style in Focus
// too: dense rows with a dot for unread, and an open conversation of flat
// one-line messages with soft cards and icon actions beside the subject.
export type FocusThreadStyle = "focus" | "classic";
const THREAD_STYLE_KEY = "comail:focusThreadStyle";
const threadStyleListeners = new Set<() => void>();
let threadStyle: FocusThreadStyle = (() => {
  try {
    return typeof window !== "undefined" && localStorage.getItem(THREAD_STYLE_KEY) === "classic" ? "classic" : "focus";
  } catch {
    return "focus";
  }
})();
export function setFocusThreadStyle(next: FocusThreadStyle) {
  if (next === threadStyle) return;
  threadStyle = next;
  try {
    localStorage.setItem(THREAD_STYLE_KEY, next);
  } catch {
    /* storage blocked: lasts for this session */
  }
  threadStyleListeners.forEach((l) => l());
}
export function useFocusThreadStyle(): FocusThreadStyle {
  return useSyncExternalStore(
    (n) => {
      threadStyleListeners.add(n);
      return () => threadStyleListeners.delete(n);
    },
    () => threadStyle,
    () => "focus",
  );
}

/** Whether an open conversation draws its kit (Focus) look: Focus is on and
 *  its thread style isn't classic. */
export function useKitReader(): boolean {
  const beta = useBetaUi();
  const style = useFocusThreadStyle();
  return beta && style !== "classic";
}
