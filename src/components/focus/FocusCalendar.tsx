import { useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import i18n from "../../i18n";
import type { CalendarEvent as RawEvent } from "../../ipc/types";
import { errorMessage } from "../../ipc/errors";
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
  type CalendarEvent,
  type CalendarResponse,
  type CalendarSource,
} from "../kit/blocks/week-calendar/week-calendar";
import { DAY, dayOf, fromWall, toWall } from "../kit/blocks/week-calendar/calendar-time";
import { normalizeHex } from "../calendar/calendarColor";
import { eventEnd, isCancelled, rsvpKind, withoutShadowedCancels } from "../calendar/eventUtils";
import s from "./focus.module.css";

/** Board id for events on no calendar (invites, local-only), matching the classic sidebar's toggle. */
const LOCAL_ID = String(HIDDEN_LOCAL_CALENDAR);

const RSVP_IN: Record<string, CalendarResponse> = {
  accepted: "yes",
  tentative: "maybe",
  declined: "no",
  needs: "pending",
};
const RSVP_OUT = { yes: "accepted", maybe: "tentative", no: "declined" } as const;
const PARTSTAT: Record<string, CalendarResponse> = { ACCEPTED: "yes", TENTATIVE: "maybe", DECLINED: "no" };

/** "https://zoom.us/j/1" -> a Zoom or Meet conference; any other link stays a location. */
function conferenceOf(url: string | null) {
  if (!url) return undefined;
  const bare = url.replace(/^https?:\/\//i, "");
  if (/(^|\.)zoom\.us\//i.test(bare)) return { provider: "zoom" as const, url: bare };
  if (/^meet\.google\.com\//i.test(bare)) return { provider: "meet" as const, url: bare };
  return undefined;
}

function toBoard(ev: RawEvent, untitled: string): CalendarEvent {
  const rsvp = rsvpKind(ev);
  const conference = conferenceOf(ev.joinUrl);
  return {
    id: String(ev.id),
    title: ev.summary?.trim() || untitled,
    start: new Date(ev.startsAt),
    end: new Date(eventEnd(ev)),
    allDay: ev.allDay,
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
  const { data: settings } = useSettings();
  const { data: accounts } = useAccounts();
  const { data: rawCalendars } = useCalendars();

  // Mount-time choices: the board owns its date and view from then on.
  const [defaultDate] = useState(() => (focusDay != null ? new Date(focusDay) : undefined));
  const [defaultView] = useState<"day" | "week">(() => (storedView === "day" ? "day" : "week"));

  // The visible days, plus a week either side so swiping shows filled neighbors.
  const today = dayOf(toWall(defaultDate ?? new Date()));
  const [span, setSpan] = useState<[number, number]>([today - 7, today + 7]);
  const onChrome = (chrome: CalendarChrome) => {
    const from = chrome.days[0] - 7;
    const to = chrome.days[chrome.days.length - 1] + 8;
    setSpan((prev) => (prev[0] === from && prev[1] === to ? prev : [from, to]));
  };
  const { data: rawEvents } = useCalendarEvents(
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

  const raw = useMemo(() => withoutShadowedCancels(rawEvents ?? []), [rawEvents]);
  const rawById = useMemo(() => new Map(raw.map((ev) => [String(ev.id), ev])), [raw]);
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
    // Undoing a delete hands back the original event: recreate it with its details.
    const prior = rawById.get(ev.id);
    const accountId = prior?.accountId ?? accountFor(ev.calendarId);
    if (accountId == null) return;
    create.mutate(
      {
        accountId,
        calendarId: calendarArg(ev.calendarId),
        summary: ev.title,
        description: prior?.description ?? null,
        location: prior?.location ?? null,
        joinUrl: prior?.joinUrl ?? null,
        startsAt: ev.start.getTime(),
        endsAt: ev.end.getTime(),
        allDay: !!ev.allDay,
        attendees: prior?.attendees.map((a) => ({ name: a.name, email: a.email })),
      },
      { onError: failed },
    );
  };

  const onUpdate = (next: CalendarEvent, previous: CalendarEvent) => {
    const ev = rawById.get(next.id);
    if (!ev) return;
    if (next.rsvp !== previous.rsvp) {
      if (next.rsvp && next.rsvp !== "pending") {
        rsvp.mutate({ eventId: ev.id, response: RSVP_OUT[next.rsvp] }, { onError: failed });
      }
      return;
    }
    if (!ev.isLocal) return;
    const args = {
      eventId: ev.id,
      accountId: ev.accountId,
      summary: next.title,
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
    (timeOnly ? move : update).mutate(args, { onError: failed });
  };

  const onDelete = (ev: CalendarEvent) => {
    const prior = rawById.get(ev.id);
    if (!prior) return;
    del.mutate({ eventId: prior.id, notify: prior.isLocal }, { onError: failed });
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
      <CalendarBoard
        fill
        events={events}
        onEventsChange={(list) => setOverlay({ base: mappedRef.current, list })}
        onCreate={onCreate}
        onUpdate={onUpdate}
        onDelete={onDelete}
        calendars={calendars}
        hidden={hidden}
        onHiddenChange={(next) => set({ calendarHidden: [...next].map(Number) })}
        defaultDate={defaultDate}
        defaultView={defaultView}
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
