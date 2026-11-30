/** Free-slot computation for "Share availability": intersect working hours
 *  with the local calendar and emit insertable HTML/text. */

import type { CalendarEvent } from "../ipc/types";
import { atLocalMinute, startOfDayMs } from "./calendarGrid";

export interface Slot {
  start: number;
  end: number;
}

export interface SlotOptions {
  /** ms epoch to search from (slots strictly in the future of this). */
  now: number;
  /** number of eligible days, including today when eligible */
  days: number;
  /** working window, local hours */
  dayStartHour: number;
  dayEndHour: number;
  /** slot length, minutes */
  durationMin: number;
  /** cap per day so the email stays short */
  maxPerDay: number;
  /** skip Saturday/Sunday */
  skipWeekends: boolean;
}

export const DEFAULT_SLOT_OPTIONS: Omit<SlotOptions, "now"> = {
  days: 5,
  dayStartHour: 9,
  dayEndHour: 17,
  durationMin: 30,
  maxPerDay: 3,
  skipWeekends: true,
};

/** The local dates the picker must check, including fully booked days. */
export function availabilityDays({ now, days, skipWeekends }: Pick<SlotOptions, "now" | "days" | "skipWeekends">): number[] {
  const result: number[] = [];
  for (let day = startOfDayMs(now); result.length < days; day = startOfDayMs(day, 1)) {
    const weekday = new Date(day).getDay();
    if (!skipWeekends || (weekday !== 0 && weekday !== 6)) result.push(day);
  }
  return result;
}

/** Check [start,end) for busy events. Occurrences of a recurring series share
 *  a row ID, so exclude the invitation only at its own start time. */
export function hasConflict(events: CalendarEvent[], start: number, end: number, inviteId?: number): boolean {
  return events.some((ev) => {
    if (ev.id === inviteId && ev.startsAt === start) return false;
    if (ev.allDay) return false;
    if (ev.status?.toUpperCase() === "CANCELLED") return false;
    if (ev.rsvpStatus?.toUpperCase() === "DECLINED") return false;
    const evEnd = ev.endsAt ?? ev.startsAt + 30 * 60_000;
    return ev.startsAt < end && evEnd > start;
  });
}

/** Free slots over the coming days, aligned to :00/:30 boundaries. */
export function computeFreeSlots(events: CalendarEvent[], opts: SlotOptions): Slot[] {
  const { now, dayStartHour, dayEndHour, durationMin, maxPerDay } = opts;
  const out: Slot[] = [];
  const stepMs = 30 * 60_000;
  const durMs = durationMin * 60_000;

  for (const day of availabilityDays(opts)) {
    const windowStart = atLocalMinute(day, dayStartHour * 60);
    const windowEnd = atLocalMinute(day, dayEndHour * 60);
    let taken = 0;
    for (let t = windowStart; t + durMs <= windowEnd && taken < maxPerDay; t += stepMs) {
      if (t <= now) continue;
      if (hasConflict(events, t, t + durMs)) continue;
      // Keep suggestions spread out: skip slots overlapping one already chosen.
      const last = out[out.length - 1];
      if (last && last.end > t) continue;
      out.push({ start: t, end: t + durMs });
      taken++;
    }
  }
  return out;
}

export function groupSlotsByDay(slots: Slot[]): Map<number, Slot[]> {
  const groups = new Map<number, Slot[]>();
  for (const s of slots) {
    const key = startOfDayMs(s.start);
    const list = groups.get(key) ?? [];
    list.push(s);
    groups.set(key, list);
  }
  return groups;
}

function fmtDay(ms: number, locale: string): string {
  return new Date(ms).toLocaleDateString(locale, {
    weekday: "long",
    month: "short",
    day: "numeric",
  });
}

function formatSlot(slot: Slot, locale: string): string {
  const options: Intl.DateTimeFormatOptions = { hour: "numeric", minute: "2-digit" };
  const start = new Date(slot.start);
  const end = new Date(slot.end);
  const zoned = { ...options, timeZoneName: "short" } as const;
  const startOptions = start.getTimezoneOffset() === end.getTimezoneOffset() ? options : zoned;
  return `${start.toLocaleTimeString(locale, startOptions)} – ${end.toLocaleTimeString(locale, zoned)}`;
}

/** A per-day list of times with each slot's own timezone, as email-safe HTML. */
export function formatSlotsHtml(slots: Slot[], locale: string, leadIn: string): string {
  const esc = (s: string) =>
    s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  let html = `<div>${esc(leadIn)}</div><ul>`;
  for (const [day, list] of groupSlotsByDay(slots)) {
    const times = list
      .map((s) => formatSlot(s, locale))
      .join(", ");
    html += `<li><b>${esc(fmtDay(day, locale))}</b>: ${esc(times)}</li>`;
  }
  html += "</ul>";
  return html;
}

/** Plain-text rendering of the same list (text/plain fallback). */
export function formatSlotsText(slots: Slot[], locale: string, leadIn: string): string {
  const lines = [leadIn, ""];
  for (const [day, list] of groupSlotsByDay(slots)) {
    const times = list
      .map((s) => formatSlot(s, locale))
      .join(", ");
    lines.push(`- ${fmtDay(day, locale)}: ${times}`);
  }
  return lines.join("\n");
}
