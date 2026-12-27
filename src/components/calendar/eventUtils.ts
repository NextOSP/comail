// Event predicates and labels shared by every calendar surface (week/day grid,
// month view, drawer, detail popover, invite card).

import { calendarEditSnapshot } from "../../lib/calendarEdit";
import type { CalendarEvent } from "../../ipc/types";
import { startOfDayMs } from "../../lib/calendarGrid";
import { dateLocale } from "../../lib/dateLocale";

/** Default length of an event without an end time. */
export const DEFAULT_EVENT_MS = 30 * 60_000;

export function isCancelled(ev: CalendarEvent): boolean {
  return ev.status?.toUpperCase() === "CANCELLED" || ev.method?.toUpperCase() === "CANCEL";
}

/** Local events we organize can be dragged/resized; invites are read-only. */
export function isDraggable(ev: CalendarEvent): boolean {
  return ev.isLocal && !isCancelled(ev) && !ev.allDay && !ev.rrule && ev.seriesStartsAt == null;
}

export function eventEnd(ev: CalendarEvent): number {
  return ev.endsAt ?? ev.startsAt + DEFAULT_EVENT_MS;
}

/** A generated occurrence shares its database id with the whole series. */
export function eventEditorState(event: CalendarEvent) {
  const expected = calendarEditSnapshot(event);
  return {
    eventId: event.id,
    expected,
    editSeries: !!event.rrule || event.seriesStartsAt != null,
    prefill: {
      summary: event.summary ?? "",
      attendees: event.attendees.map(({ name, email }) => ({ name, email })),
      startsAt: expected.startsAt,
      endsAt: expected.endsAt ?? undefined,
      description: event.description ?? undefined,
      location: event.location ?? undefined,
      joinUrl: event.joinUrl ?? undefined,
      meetingProvider: event.meetingProvider ?? undefined,
      allDay: event.allDay,
      accountId: event.accountId,
      calendarId: event.calendarId,
    },
  };
}

export type RsvpKind = "accepted" | "tentative" | "declined" | "needs";

/** Our response to an invite; null for events we organize (nothing to answer). */
export function rsvpKind(ev: CalendarEvent): RsvpKind | null {
  if (ev.isLocal) return null;
  switch (ev.rsvpStatus?.toUpperCase()) {
    case "ACCEPTED":
      return "accepted";
    case "TENTATIVE":
      return "tentative";
    case "DECLINED":
      return "declined";
    default:
      return "needs";
  }
}

export const timeLabel = (ms: number) =>
  new Date(ms).toLocaleTimeString(dateLocale(), {
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });

export const timeRange = (start: number, end: number) =>
  `${timeLabel(start)} – ${timeLabel(end)}`;

/** Bucket events into each day they overlap (multi-day events land in every
 *  day they touch). Days with no events map to []. */
export function groupByDay(
  events: readonly CalendarEvent[],
  days: readonly number[],
): Map<number, CalendarEvent[]> {
  const map = new Map<number, CalendarEvent[]>();
  for (const day of days) {
    const end = startOfDayMs(day, 1);
    map.set(day, events.filter((ev) => ev.startsAt < end && eventEnd(ev) > day));
  }
  return map;
}

/** Drop cancelled events that overlap a live one: a rescheduled or replaced
 *  meeting shouldn't squeeze its replacement into half a column. Cancelled
 *  events with the slot to themselves stay visible (struck through). */
export function withoutShadowedCancels(events: readonly CalendarEvent[]): CalendarEvent[] {
  const live = events.filter((e) => !isCancelled(e));
  return events.filter(
    (e) =>
      !isCancelled(e) ||
      !live.some((l) => l.startsAt < eventEnd(e) && eventEnd(l) > e.startsAt),
  );
}

/** i18n key for a short recurrence label from an RRULE's FREQ (generic for
 *  rules we don't spell out, so any repeat is still surfaced). */
export function recurrenceKey(rrule: string | null): string | null {
  if (!rrule) return null;
  switch (/FREQ=([A-Z]+)/i.exec(rrule)?.[1]?.toUpperCase()) {
    case "DAILY":
      return "calendar:recurrence.daily";
    case "WEEKLY":
      return "calendar:recurrence.weekly";
    case "MONTHLY":
      return "calendar:recurrence.monthly";
    case "YEARLY":
      return "calendar:recurrence.yearly";
    default:
      return "calendar:recurrence.generic";
  }
}
