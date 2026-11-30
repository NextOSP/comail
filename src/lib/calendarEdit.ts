import type { CalendarEvent, CalendarEditSnapshot } from "../ipc/types";

/** Values as they stood when editing began. Generated occurrences edit their master. */
export function calendarEditSnapshot(event: CalendarEvent): CalendarEditSnapshot {
  return {
    summary: event.summary,
    description: event.description,
    location: event.location,
    joinUrl: event.joinUrl,
    startsAt: event.seriesStartsAt ?? event.startsAt,
    endsAt: (event.seriesStartsAt != null ? event.seriesEndsAt : event.endsAt) ?? null,
    allDay: event.allDay,
    attendees: event.attendees.map(({ email, name, partstat }) => ({ email, name, partstat })),
  };
}
