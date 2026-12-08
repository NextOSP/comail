import i18n from "../i18n";
import type { Address } from "../ipc/types";
import { dateLocale, hourCycle } from "./dateLocale";

export const IS_MAC =
  typeof navigator !== "undefined" &&
  /Mac|iPhone|iPad/.test(navigator.platform ?? (navigator as unknown as { userAgentData?: { platform?: string } }).userAgentData?.platform ?? "");

/** Display string for the platform primary modifier. */
export const MOD_LABEL = IS_MAC ? "⌘" : "Ctrl";

/** Relative time for list rows: "09:42", "Tue", "Jun 30", "Jan 2 '25". */
export function relativeTime(ms: number, now = Date.now()): string {
  const d = new Date(ms);
  const nowD = new Date(now);
  const startOfToday = new Date(nowD.getFullYear(), nowD.getMonth(), nowD.getDate()).getTime();
  if (ms >= startOfToday) {
    // The list column fits "09:42": 24-hour unless the user asked for 12.
    return d.toLocaleTimeString(dateLocale(), {
      hour: "2-digit",
      minute: "2-digit",
      ...(hourCycle() === "h12" ? {} : { hour12: false }),
    });
  }
  const days = Math.floor((startOfToday - ms) / 86_400_000) + 1;
  if (days <= 6) {
    return d.toLocaleDateString(dateLocale(), { weekday: "short" });
  }
  if (d.getFullYear() === nowD.getFullYear()) {
    return d.toLocaleDateString(dateLocale(), { month: "short", day: "numeric" });
  }
  return d.toLocaleDateString(dateLocale(), { month: "short", day: "numeric", year: "2-digit" });
}

/** Date-header bucket for a thread-list row: a stable `key` (so consecutive
 *  rows collapse under one header) and a display `label`. Buckets: Today,
 *  Yesterday, This Week, This Month, then one per older month ("June 2026"). */
export function dateGroup(ms: number, now = Date.now()): { key: string; label: string } {
  const d = new Date(ms);
  const nowD = new Date(now);
  const startOfToday = new Date(nowD.getFullYear(), nowD.getMonth(), nowD.getDate()).getTime();
  const DAY = 86_400_000;
  if (ms >= startOfToday) return { key: "today", label: i18n.t("common:dateGroup.today") };
  if (ms >= startOfToday - DAY) return { key: "yesterday", label: i18n.t("common:dateGroup.yesterday") };
  if (ms >= startOfToday - 6 * DAY) return { key: "thisWeek", label: i18n.t("common:dateGroup.thisWeek") };
  if (d.getFullYear() === nowD.getFullYear() && d.getMonth() === nowD.getMonth()) {
    return { key: "thisMonth", label: i18n.t("common:dateGroup.thisMonth") };
  }
  const key = `${d.getFullYear()}-${d.getMonth()}`;
  const opts: Intl.DateTimeFormatOptions =
    d.getFullYear() === nowD.getFullYear()
      ? { month: "long" }
      : { month: "long", year: "numeric" };
  return { key, label: d.toLocaleDateString(dateLocale(), opts) };
}

/** Full calendar day for a date heading, e.g. "Tuesday, 8 Jan". */
export function longDate(ms: number): string {
  return new Date(ms).toLocaleDateString(dateLocale(), {
    weekday: "long",
    day: "numeric",
    month: "short",
  });
}

/** Long-form timestamp for message headers. */
export function longTime(ms: number): string {
  return new Date(ms).toLocaleString(dateLocale(), {
    weekday: "short",
    month: "short",
    day: "numeric",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function friendlyDate(ms: number): string {
  return new Date(ms).toLocaleDateString(dateLocale(), {
    weekday: "long",
    month: "long",
    day: "numeric",
  });
}

export function addressName(a: Address): string {
  if (a.name && a.name.trim()) return a.name.trim();
  return a.email.split("@")[0] ?? a.email;
}

export function firstName(a: Address): string {
  return addressName(a).split(/\s+/)[0] ?? addressName(a);
}

/**
 * The person this thread is "with": the first participant who isn't the
 * current user, falling back to the first participant. Mirrors the
 * "others first" rule in {@link participantSummary} so the contact pane and
 * the row summary agree on who the correspondent is.
 */
export function primaryCorrespondent(
  participants: Address[],
  selfEmails: Set<string>,
): Address | null {
  return (
    participants.find((p) => !selfEmails.has(p.email.toLowerCase())) ??
    participants[0] ??
    null
  );
}

/** "Ana, Priya, Tom" style participant summary for a thread row. */
export function participantSummary(participants: Address[], selfEmails: Set<string>): string {
  const others = participants.filter((p) => !selfEmails.has(p.email.toLowerCase()));
  const shown = (others.length > 0 ? others : participants).slice(0, 3);
  const names = shown.map((p, i) => (shown.length > 1 || i > 0 ? firstName(p) : addressName(p)));
  const extra = Math.max(0, (others.length || participants.length) - shown.length);
  return names.join(", ") + (extra > 0 ? ` +${extra}` : "");
}

export function formatSize(bytes: number | null): string {
  if (bytes == null) return "";
  const num = (n: number, digits: number) =>
    new Intl.NumberFormat(i18n.language, { maximumFractionDigits: digits, minimumFractionDigits: digits }).format(n);
  if (bytes < 1024) return `${num(bytes, 0)} ${i18n.t("common:unit.bytes")}`;
  if (bytes < 1024 * 1024) return `${num(bytes / 1024, 0)} ${i18n.t("common:unit.kilobytes")}`;
  if (bytes < 1024 * 1024 * 1024) return `${num(bytes / (1024 * 1024), 1)} ${i18n.t("common:unit.megabytes")}`;
  return `${num(bytes / (1024 * 1024 * 1024), 1)} ${i18n.t("common:unit.gigabytes")}`;
}

export function isValidEmail(s: string): boolean {
  return /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(s.trim());
}

export function initials(a: Address): string {
  const name = addressName(a);
  const parts = name.split(/\s+/).filter(Boolean);
  if (parts.length >= 2) return (parts[0][0] + parts[parts.length - 1][0]).toUpperCase();
  return name.slice(0, 2).toUpperCase();
}

/** Stable soft hue from a string, for avatar tinting. */
export function hueOf(s: string): number {
  let h = 0;
  for (let i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) % 360;
  return h;
}

/** Short, human label for an account chip: display name, else the local part. */
export function accountLabel(a: { displayName: string | null; email: string }): string {
  return a.displayName?.trim() || a.email.split("@")[0] || a.email;
}

/** Curated marker colors (same palette as label swatches); raw hue math can
 *  land on muddy tones, so automatic account colors pick from these instead. */
const ACCOUNT_PALETTE = ["#2563eb", "#16a34a", "#d97706", "#dc2626", "#7c3aed", "#0891b2", "#db2777", "#6b7280"];

/** Marker color for an account: the user's pick, else a stable palette pick. */
export function accountColor(
  a: { id: number; email: string },
  colors?: Record<string, string>,
): string {
  return colors?.[String(a.id)] || ACCOUNT_PALETTE[hueOf(a.email) % ACCOUNT_PALETTE.length];
}

/** Inbox-row name for an account: the user's short name, else `accountLabel`. */
export function accountShortName(
  a: { id: number; displayName: string | null; email: string },
  shortNames?: Record<string, string>,
): string {
  return shortNames?.[String(a.id)]?.trim() || accountLabel(a);
}
