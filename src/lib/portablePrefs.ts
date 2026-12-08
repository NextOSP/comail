/**
 * Interface preferences kept in this webview's localStorage rather than in
 * the settings row, which "All settings" exports carry too (#204). Only real
 * preferences belong here: not caches of synced settings (theme, accent,
 * font), usage counters, dismissed tips, or anything naming this machine's
 * folder, calendar or account ids.
 */
export const PORTABLE_PREF_KEYS = [
  "comail:betaUi",
  "comail:betaFullWidth",
  "comail:betaReaderFullWidth",
  "comail:focusCommandBar",
  "comail:focusFolderTree",
  "comail:focusMailboxBar",
  "comail:focusMenuSections",
  "comail:focusOpenMotion",
  "comail:focusToolbarIcons",
  "comail:showShortcutHints",
  "comail:reply-draft-style",
  "comail.customColors",
  "comail.sidebarPinned",
  "comail.calendarSidebar",
  "comail.viewer.wrap",
  "comail.viewer.info",
] as const;

const PORTABLE = new Set<string>(PORTABLE_PREF_KEYS);

/** "Open at login" lives in the OS, not in storage: it travels in the file
 *  under this key, "1" or "0", and the import switches it on or off. */
export const AUTOSTART_PREF = "comail:autostart";

/** The file's "Open at login" choice, or null when the file has none. */
export function autostartPref(prefs: Record<string, unknown> | undefined): boolean | null {
  const value = prefs?.[AUTOSTART_PREF];
  return value === "1" ? true : value === "0" ? false : null;
}

/** The preferences set on this device, by storage key. */
export function collectPortablePrefs(storage: Storage = localStorage): Record<string, string> {
  const out: Record<string, string> = {};
  for (const key of PORTABLE_PREF_KEYS) {
    try {
      const value = storage.getItem(key);
      if (value != null) out[key] = value;
    } catch {
      /* storage blocked */
    }
  }
  return out;
}

/** Store an imported file's preferences. Returns whether any changed, in
 *  which case the app reloads so every screen reads them. */
export function applyPortablePrefs(
  prefs: Record<string, unknown> | undefined,
  storage: Storage = localStorage,
): boolean {
  let changed = false;
  for (const [key, value] of Object.entries(prefs ?? {})) {
    if (!PORTABLE.has(key) || typeof value !== "string") continue;
    try {
      if (storage.getItem(key) === value) continue;
      storage.setItem(key, value);
      changed = true;
    } catch {
      /* storage blocked */
    }
  }
  return changed;
}
