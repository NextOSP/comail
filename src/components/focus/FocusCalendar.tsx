import { openUrl } from "@tauri-apps/plugin-opener";
import { isTeamsLink } from "../../lib/meeting";
import { reportEventSync } from "../../queries/meetings";
import { useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import i18n from "../../i18n";
import type { CalendarEvent as RawEvent } from "../../ipc/types";
import { errorMessage, parseError } from "../../ipc/errors";
import { calendarEditSnapshot } from "../../lib/calendarEdit";
import { scheduleCalendarDelete } from "../../queries/calendarDelete";
import {
  useAccounts,
  useCalendarEvents,
  useCalendars,
  useCreateEvent,
  useDeleteEvent,
  useMoveEvent,
  useRsvpEvent,
  useSettings,
  useUpdateEvent,
} from "../../queries/hooks";
import { HIDDEN_LOCAL_CALENDAR, useUi } from "../../stores/ui";
import {
  CalendarBoard,
  type CalendarChrome,
  type CalendarController,
  type CalendarEvent,
  type CalendarResponse,
  type CalendarSource,
} from "../kit/blocks/week-calendar/week-calendar";
import { DAY, dayOf, fromWall, toWall } from "../kit/blocks/week-calendar/calendar-time";
import { normalizeHex } from "../calendar/calendarColor";
import { CalendarEventsStatus } from "../calendar/CalendarEventsStatus";
import { StuckChanges } from "../calendar/StuckChanges";
import { eventEditorState, eventEnd, isCancelled, rsvpKind, withoutShadowedCancels } from "../calendar/eventUtils";
import s from "./focus.module.css";

/** Board id for events on no calendar (invites, local-only), matching the classic sidebar's toggle. */
const LOCAL_ID = String(HIDDEN_LOCAL_CALENDAR);
const registerControls = (controls: CalendarController | null) => useUi.getState().set({ focusCalendarControls: controls });

const RSVP_IN: Record<string, CalendarResponse> = {
  accepted: "yes",
  tentative: "maybe",
  declined: "no",
  needs: "pending",
};
const RSVP_OUT = { yes: "accepted", maybe: "tentative", no: "declined" } as const;
const PARTSTAT: Record<string, CalendarResponse> = { ACCEPTED: "yes", TENTATIVE: "maybe", DECLINED: "no" };

/** "https://zoom.us/j/1" -> a Teams, Zoom or Meet conference; any other link stays a location. */
function conferenceOf(url: string | null, pending?: boolean) {
  if (!url) return pending ? { provider: "teams" as const, url: "" } : undefined;
  const bare = url.replace(/^https?:\/\//i, "");
  if (/(^|\.)zoom\.us\//i.test(bare)) return { provider: "zoom" as const, url: bare };
  if (isTeamsLink(url)) return { provider: "teams" as const, url: bare };
  if (/^meet\.google\.com\//i.test(bare)) return { provider: "meet" as const, url: bare };
  return undefined;
}

// Recurring occurrences share their server-side series ID, but occupy different
// slots on the board and must open the details for the date actually clicked.
function boardId(ev: RawEvent) {
  return ev.seriesStartsAt != null || ev.rrule ? `${ev.id}:${ev.startsAt}` : String(ev.id);
}

// Keep the actual displayed event for optimistic edits and undo, even if a sync
// refreshes the list while the user is typing a title or dragging a block.
const originalEvents = new WeakMap<CalendarEvent, RawEvent>();

function toBoard(ev: RawEvent, untitled: string): CalendarEvent {
  const rsvp = rsvpKind(ev);
  const conference = conferenceOf(ev.joinUrl, ev.meetingPending);
  const event: CalendarEvent = {
    id: boardId(ev),
    title: ev.summary?.trim() || untitled,
    start: new Date(ev.startsAt),
    end: new Date(eventEnd(ev)),
    allDay: ev.allDay,
    series: ev.seriesStartsAt != null || !!ev.rrule,
    calendarId: ev.calendarId != null ? String(ev.calendarId) : LOCAL_ID,
    location: ev.location ?? (conference ? undefined : (ev.joinUrl ?? undefined)),
    description: ev.description ?? undefined,
    conference,
    organizer: ev.organizer ? { name: ev.organizer } : undefined,
    attendees: ev.attendees.map((a) => ({
      name: a.name || a.email,
      email: a.email,
      status: PARTSTAT[a.partstat?.toUpperCase() ?? ""] ?? "pending",
    })),
    rsvp: rsvp ? RSVP_IN[rsvp] : undefined,
    // Invites belong to their organizer: answer them, but never move or delete.
    readOnly: !ev.isLocal || isCancelled(ev),
  };
  originalEvents.set(event, ev);
  return event;
}

/**
 * BETA calendar: the kit's week calendar board
 * on comail's events. Drag to create, move and resize, click to edit in place,
 * answer invites from the details; every change goes through the same
 * backend calls as the classic grid.
 */
export function FocusCalendar() {
  const { t } = useTranslation();
  const untitled = t("calendar:noTitle");
  const set = useUi((st) => st.set);
  const pushToast = useUi((st) => st.pushToast);
  const hiddenIds = useUi((st) => st.calendarHidden);
  const accountFilter = useUi((st) => st.accountFilter);
  const focusDay = useUi((st) => st.calendarFocusDay);
  const storedView = useUi((st) => st.calendarView);
  const pendingDeletes = useUi((st) => st.pendingCalendarDeletes);
  const { data: settings } = useSettings();
  const { data: accounts } = useAccounts();
  const { data: rawCalendars } = useCalendars();

  // The visible days, plus a week either side so swiping shows filled neighbors.
  const anchor = dayOf(toWall(new Date(focusDay ?? Date.now())));
  const [span, setSpan] = useState<[number, number]>([anchor - 7, anchor + 7]);
  const onChrome = (chrome: CalendarChrome) => {
    const from = chrome.days[0] - 7;
    const to = chrome.days[chrome.days.length - 1] + 8;
    setSpan((prev) => (prev[0] === from && prev[1] === to ? prev : [from, to]));
  };
  const eventQuery = useCalendarEvents(
    fromWall(span[0] * DAY).getTime(),
    fromWall(span[1] * DAY).getTime(),
  );

  const calendars = useMemo<CalendarSource[]>(() => {
    const email = (id: number) => accounts?.find((a) => a.id === id)?.email;
    const list = (rawCalendars ?? [])
      .filter((c) => c.enabled)
      // The default calendar first: the board files new events on the first writable one.
      .sort((a, b) => Number(b.isDefault) - Number(a.isDefault))
      .map((c) => ({
        id: String(c.id),
        name: c.displayName || t("calendar:noTitle"),
        color: normalizeHex(c.color) ?? "var(--accent)",
        readOnly: c.readOnly,
        account: (accounts?.length ?? 0) > 1 ? email(c.accountId) : undefined,
      }));
    return [...list, { id: LOCAL_ID, name: t("calendar:invitesLocal"), color: "var(--accent)" }];
  }, [rawCalendars, accounts, t]);

  const rawEvents = eventQuery.data;
  const raw = useMemo(() => withoutShadowedCancels(rawEvents ?? []), [rawEvents]);
  const rawById = useMemo(() => new Map(raw.map((ev) => [boardId(ev), ev])), [raw]);
  const mapped = useMemo(() => raw.map((ev) => toBoard(ev, untitled)), [raw, untitled]);

  // The board edits optimistically; hold its list until the next fetch lands.
  const [overlay, setOverlay] = useState<{ base: CalendarEvent[]; list: CalendarEvent[] } | null>(null);
  const events = overlay && overlay.base === mapped ? overlay.list : mapped;
  const mappedRef = useRef(mapped);
  mappedRef.current = mapped;

  const hidden = useMemo(() => new Set(hiddenIds.map(String)), [hiddenIds]);

  const create = useCreateEvent();
  const update = useUpdateEvent();
  const move = useMoveEvent();
  const del = useDeleteEvent();
  const rsvp = useRsvpEvent();

  const failed = (err: unknown) => {
    setOverlay(null);
    pushToast({ kind: "error", message: errorMessage(err) });
  };

  const accountFor = (calendarId: string) =>
    rawCalendars?.find((c) => String(c.id) === calendarId)?.accountId ??
    accountFilter ??
    accounts?.[0]?.id ??
    null;
  const calendarArg = (calendarId: string) => (calendarId === LOCAL_ID ? null : Number(calendarId));

  const onCreate = (ev: CalendarEvent) => {
    const accountId = accountFor(ev.calendarId);
    if (accountId == null) return;
    create.mutate(
      {
        accountId,
        calendarId: calendarArg(ev.calendarId),
        summary: ev.title,
        description: null,
        location: null,
        joinUrl: null,
        startsAt: ev.start.getTime(),
        endsAt: ev.end.getTime(),
        allDay: !!ev.allDay,
      },
      { onSuccess: reportEventSync, onError: failed },
    );
  };

  const onUpdate = (next: CalendarEvent, previous: CalendarEvent) => {
    const ev = originalEvents.get(previous) ?? rawById.get(next.id);
    if (!ev) return;
    if (next.rsvp !== previous.rsvp) {
      if (next.rsvp && next.rsvp !== "pending") {
        rsvp.mutate({ eventId: ev.id, response: RSVP_OUT[next.rsvp] }, { onError: failed });
      }
      return;
    }
    if (!ev.isLocal || next.series) return;
    const args = {
      eventId: ev.id,
      expected: calendarEditSnapshot(ev),
      accountId: ev.accountId,
      summary: next.title === previous.title ? ev.summary ?? next.title : next.title,
      description: ev.description,
      location: ev.location,
      joinUrl: ev.joinUrl,
      startsAt: next.start.getTime(),
      endsAt: next.end.getTime(),
      allDay: ev.allDay,
      attendees: ev.attendees.map((a) => ({ name: a.name, email: a.email })),
      notify: true,
      ...(next.calendarId !== previous.calendarId ? { calendarId: calendarArg(next.calendarId) } : {}),
    };
    // Time-only changes patch the cache so the block stays where it was dropped.
    const timeOnly = next.title === previous.title && next.calendarId === previous.calendarId;
    const submitted = { ...ev, summary: args.summary, startsAt: args.startsAt, endsAt: args.endsAt };
    originalEvents.set(next, submitted);
    (timeOnly ? move : update).mutate(args, {
      onSuccess: (saved) => {
        if (!timeOnly) reportEventSync(saved); // useMoveEvent already reports it.
      },
      onError: (error) => {
        if (timeOnly) setOverlay(null); // useMoveEvent already shows the error.
        else failed(error);
        if (!timeOnly && parseError(error).code === "calendar_event_changed") {
          const editor = eventEditorState(ev);
          set({ eventCreate: { ...editor, prefill: { ...editor.prefill, summary: args.summary } } });
        }
      },
    });
  };

  const onDelete = (ev: CalendarEvent) => {
    const prior = rawById.get(ev.id);
    if (!prior) return;
    const message = t(ev.series ? "calendar:board.deletedSeries" : "calendar:board.deleted", { title: ev.title });
    scheduleCalendarDelete(prior.id, message, () => del.mutateAsync({ eventId: prior.id, notify: prior.isLocal }));
  };

  // "New event" (the toolbar button or N) opens comail's full event window,
  // with its natural-language AI field, instead of the board's small
  // popover. Dragging on empty time still sketches an event inline.
  const openFullCreate = () => set({ eventCreate: {} });
  const onClickCapture = (e: React.MouseEvent<HTMLDivElement>) => {
    const button = (e.target as HTMLElement).closest('button[aria-keyshortcuts="N"]');
    if (!button) return;
    e.preventDefault();
    e.stopPropagation();
    openFullCreate();
  };
  const onKeyDownCapture = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (e.key.toLowerCase() !== "n" || e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return;
    const target = e.target as HTMLElement;
    if (target.closest("input, textarea, [contenteditable='true'], [role='dialog'], [role='listbox']")) return;
    e.preventDefault();
    e.stopPropagation();
    openFullCreate();
  };

  return (
    <div className={s.calendar} onClickCapture={onClickCapture} onKeyDownCapture={onKeyDownCapture}>
      <StuckChanges />
      <CalendarBoard
        fill
        rangeStatus={!eventQuery.isSuccess && <CalendarEventsStatus query={eventQuery} />}
        events={pendingDeletes.length ? events.filter((ev) => {
          const rawEvent = rawById.get(ev.id);
          return !rawEvent || !pendingDeletes.includes(rawEvent.id);
        }) : events}
        onEventsChange={(list) => setOverlay({ base: mappedRef.current, list })}
        onCreate={onCreate}
        onUpdate={onUpdate}
        onDelete={onDelete}
        onEdit={(item) => {
          const ev = rawById.get(item.id);
          if (ev?.isLocal) set({ eventCreate: eventEditorState(ev) });
        }}
        onEditSeries={(item) => {
          const series = rawById.get(item.id);
          if (series?.isLocal) set({ eventCreate: eventEditorState(series) });
        }}
        calendars={calendars}
        hidden={hidden}
        onHiddenChange={(next) => set({ calendarHidden: [...next].map(Number) })}
        onJoin={(url) => void openUrl(url)}
        controllerRef={registerControls}
        anchorDay={focusDay == null ? null : anchor}
        onAnchorChange={(day) => set({ calendarFocusDay: fromWall(day * DAY).getTime() })}
        defaultView={storedView === "day" ? "day" : "week"}
        onViewChange={(v) => {
          if (v === "day" || v === "week") set({ calendarView: v });
        }}
        onChromeChange={onChrome}
        weekStartsOn={settings?.calendarWeekStart === "sunday" ? 0 : 1}
        locale={i18n.language}
      />
    </div>
  );
}
