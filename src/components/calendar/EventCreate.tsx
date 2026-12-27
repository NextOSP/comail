import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import i18n from "../../i18n";
import { errorMessage } from "../../ipc/errors";
import type { Address, CalendarEvent, MeetingProvider } from "../../ipc/types";
import { call } from "../../ipc/commands";
import {
  changeAllDay, changeEventEndTime, dateInput, eventTimeFields, eventTimeRange, moveEventDate, moveEventStartTime,
} from "../../lib/eventFormTime";
import { useBetaUi } from "../../lib/betaUi";
import { calendarDurationFormatter } from "../../lib/calendarGrid";
import { overlayExit } from "../../lib/exitAnimation";
import { isTeamsLink, meetingAsked } from "../../lib/meeting";
import { parseQuickAdd } from "../../lib/quickadd";
import { useAccounts, useCalendars, useCreateEvent, useUpdateEvent } from "../../queries/hooks";
import { reportEventSync, useMeetingProviders } from "../../queries/meetings";
import { useUi } from "../../stores/ui";
import { AiSparkle, AiSurface } from "../ui/Ai";
import { Button, IconButton } from "../ui/Button";
import { Toggle } from "../ui/Field";
import { Icon, type IconName } from "../ui/Icon";
import { Spinner } from "../ui/Spinner";
import { Modal } from "../ui/Modal";
import { DatePicker } from "../kit/date-picker/date-picker";
import { Dialog, DialogContent } from "../kit/dialog/dialog";
import { Input } from "../kit/input/input";
import { Select as KitSelect } from "../kit/select/select";
import { Switch } from "../kit/switch/switch";
import { TagInput } from "../kit/tag-input/tag-input";
import { Textarea } from "../kit/textarea/textarea";
import { TimePicker } from "../kit/time-picker/time-picker";
import { normalizeHex } from "./calendarColor";
import bs from "./calendar-beta.module.css";
import { dateLocale, uses12HourClock } from "../../lib/dateLocale";

const H_MS = 3_600_000;

type MeetingChoice = MeetingProvider | "none";

function trapTabFocus(e: KeyboardEvent<HTMLElement>) {
  if (e.key !== "Tab") return;
  const controls = Array.from(
    e.currentTarget.querySelectorAll<HTMLElement>("button, input, select, textarea, [tabindex]"),
  ).filter((el) => el.tabIndex >= 0 && !el.matches(":disabled") && el.getClientRects().length > 0);
  const first = controls[0];
  const last = controls[controls.length - 1];
  if (e.target === (e.shiftKey ? first : last)) {
    e.preventDefault();
    (e.shiftKey ? last : first)?.focus();
  }
}

/** One form row: muted icon in a fixed gutter, controls to its right
 *  (Proton / Front event editors). */
function Row({ icon, label, children }: { icon: IconName; label: string; children: ReactNode }) {
  return (
    <div className="flex gap-3">
      <span className="mt-2 flex w-4 shrink-0 justify-center text-ink-faint" title={label}>
        <Icon name={icon} size={15} />
      </span>
      <div className="min-w-0 flex-1">{children}</div>
    </div>
  );
}

function splitAttendees(raw: string): string[] {
  return raw
    .split(/[,;\s]+/)
    .map((s) => s.trim())
    .filter(Boolean);
}

function parseAttendees(raw: string): Address[] {
  return splitAttendees(raw)
    .filter((s) => s.includes("@"))
    .map((email) => ({ name: null, email }));
}

/** BETA: Esc inside an open time menu, date calendar or select list closes
 *  just that picker; the dialog stays open. */
function pickerOwnsEscape(target: EventTarget | null): boolean {
  return (
    target instanceof Element &&
    target.closest('[aria-expanded="true"], [role="listbox"], [role="option"]') != null
  );
}

/** Create-or-edit meeting modal (`B` / palette "Create event" / popover Edit).
 *  The top field takes natural language ("lunch with bob tomorrow 1pm 45m")
 *  and fills the form; attendees get an emailed ICS invite (or update) through
 *  the normal send pipeline. `eventCreate.eventId` switches it to edit mode. */
export function EventCreate() {
  const { t } = useTranslation();
  const open = useUi((s) => s.eventCreate);
  const set = useUi((s) => s.set);
  const pushToast = useUi((s) => s.pushToast);
  const { data: accounts } = useAccounts();
  const { data: calendars } = useCalendars();
  const create = useCreateEvent();
  const providersFor = useMeetingProviders();
  const update = useUpdateEvent();
  const quickRef = useRef<HTMLInputElement>(null);
  const closeRequestRef = useRef<() => void>(() => {});
  useEffect(() => {
    const requestClose = () => closeRequestRef.current();
    useUi.getState().set({ eventCreateCloseRequest: requestClose });
    return () => {
      if (useUi.getState().eventCreateCloseRequest === requestClose) {
        useUi.getState().set({ eventCreateCloseRequest: null });
      }
    };
  }, []);
  const beta = useBetaUi();
  const attendeesId = useId();
  const formatDuration = useMemo(() => calendarDurationFormatter(i18n.language), [i18n.language]);

  const initial = useMemo(() => {
    const p = open?.prefill;
    const hour = new Date();
    hour.setMinutes(0, 0, 0);
    return {
      summary: p?.summary ?? "",
      when: eventTimeFields(p?.startsAt ?? hour.getTime() + H_MS, p?.endsAt, p?.allDay),
      attendees: (p?.attendees ?? []).map((a) => a.email).join(", "),
      location: p?.location ?? "",
      joinUrl: p?.joinUrl ?? "",
      description: p?.description ?? "",
      meeting: (p?.meetingProvider ?? "none") as MeetingChoice,
    };
  }, [open]);

  const [summary, setSummary] = useState("");
  const [when, setWhen] = useState(initial.when);
  const { date, time, endDate, endTime, allDay } = when;
  const [attendeesRaw, setAttendeesRaw] = useState("");
  const [location, setLocation] = useState("");
  const [joinUrl, setJoinUrl] = useState("");
  const [description, setDescription] = useState("");
  const [quick, setQuick] = useState("");
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  const openerRef = useRef<HTMLElement | null>(null);
  const resumeRef = useRef<HTMLElement | null>(null);
  const [quickAiPending, setQuickAiPending] = useState(false);
  // "cal:<id>" targets a calendar collection, "acct:<id>" an account with no
  // writable calendar (local-only event); null = not yet touched (use default).
  const [calSelection, setCalSelection] = useState<string | null>(null);
  const [meetingPick, setMeetingPick] = useState<MeetingChoice>("none");

  // Seed from prefill (create-from-email) each time the modal opens.
  useEffect(() => {
    if (!open) return;
    openerRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setConfirmDiscard(false);
    setSummary(initial.summary);
    setWhen(initial.when);
    setAttendeesRaw(initial.attendees);
    setLocation(initial.location);
    setJoinUrl(initial.joinUrl);
    setDescription(initial.description);
    setQuick("");
    setCalSelection(null);
    setMeetingPick(initial.meeting);
    quickRef.current?.focus();
  }, [open, initial]);

  const quickPreview = useMemo(() => (quick.trim() ? parseQuickAdd(quick) : null), [quick]);

  if (!open) return null;

  const editingId = open.eventId ?? null;
  // Editing keeps the event on its own account; creating follows the filter.
  const fallbackAccountId =
    open.prefill?.accountId ?? useUi.getState().accountFilter ?? accounts?.[0]?.id ?? null;

  // Calendar picker (create only): enabled, writable calendars grouped by
  // account; an account without any gets a single local-only option.
  const writable = (calendars ?? []).filter((c) => c.enabled && !c.readOnly);
  const defaultSelectionFor = (accId: number | null): string | null => {
    if (accId == null) return null;
    const cals = writable.filter((c) => c.accountId === accId);
    const def = cals.find((c) => c.isDefault) ?? cals[0];
    return def ? `cal:${def.id}` : `acct:${accId}`;
  };
  const selection = calSelection ?? defaultSelectionFor(fallbackAccountId);
  const selectedCalendar = selection?.startsWith("cal:")
    ? writable.find((c) => c.id === Number(selection.slice(4)))
    : undefined;
  const accountId =
    editingId != null
      ? fallbackAccountId
      : (selectedCalendar?.accountId ??
        (selection?.startsWith("acct:") ? Number(selection.slice(5)) : fallbackAccountId));
  const calendarId = editingId == null ? (selectedCalendar?.id ?? null) : null;
  const calendarOptionCount = (accounts ?? []).reduce(
    (n, a) => n + Math.max(writable.filter((c) => c.accountId === a.id).length, 1),
    0,
  );

  const providers = providersFor(accountId);
  const saving = create.isPending || update.isPending;

  const editCalendar =
    editingId != null && open.prefill?.calendarId != null
      ? (calendars ?? []).find((c) => c.id === open.prefill!.calendarId)
      : undefined;

  const original = editingId != null ? open.prefill : undefined;
  const range = eventTimeRange(when, original);
  // The meeting is created with the event when it is saved. A Teams meeting
  // can't be taken off its event again; a Zoom one can.
  const hosted = original?.meetingProvider ?? null;
  const meetingChoices: MeetingChoice[] =
    hosted === "teams"
      ? ["teams"]
      : hosted === "zoom"
        ? ["none", "zoom"]
        : isTeamsLink(original?.joinUrl)
          ? ["none"]
          : ["none", ...providers];
  const meeting = meetingChoices.includes(meetingPick) ? meetingPick : "none";
  const meetingOptions = meetingChoices.map((value) => ({ value, label: t(`calendar:meeting.${value}`) }));
  const meetingNote =
    meeting === "none"
      ? null
      : hosted === meeting
        ? joinUrl || t("calendar:meeting.pending")
        : t("calendar:meeting.onSave");

  // Quick-add asked for an online meeting ("create team meeting 2pm tmr").
  const maybeAddMeeting = (text: string) => {
    const asked = meetingAsked(text);
    if (!asked || hosted) return;
    const pick = asked === "any" ? providers[0] : providers.find((p) => p === asked);
    if (pick) setMeetingPick(pick);
    else {
      pushToast({
        kind: "info",
        message: t(asked === "zoom" ? "calendar:meeting.needsZoom" : "calendar:meeting.needsMicrosoft"),
        durationMs: 4000,
      });
    }
  };

  // Natural-language fallback: anything the deterministic parser can't read
  // ("tao meeting ngay mai", any language) goes to the AI intent parser.
  const quickAi = async () => {
    const q = quick.trim();
    if (!q || quickAiPending) return;
    setQuickAiPending(true);
    try {
      const intent = await call("ai_command", { query: q });
      if (intent.kind === "create_event" && intent.startsAt != null) {
        const fields = eventTimeFields(intent.startsAt, intent.endsAt ?? undefined, intent.allDay === true);
        setSummary(intent.summary ?? q);
        setWhen(fields);
        if (intent.location) setLocation(intent.location);
        setQuick("");
        maybeAddMeeting(q);
      } else {
        pushToast({ kind: "info", message: t("calendar:create.quickAiMiss"), durationMs: 3500 });
      }
    } catch (e) {
      pushToast({ kind: "error", message: errorMessage(e) });
    } finally {
      setQuickAiPending(false);
    }
  };

  const applyQuick = () => {
    if (!quickPreview) return;
    const text = quick;
    const { summary: s, startsAt, endsAt, allDay: ad } = quickPreview;
    setSummary(s);
    setWhen(eventTimeFields(startsAt, endsAt, ad));
    setQuick("");
    maybeAddMeeting(text);
  };

  const finishClose = () => {
    setConfirmDiscard(false);
    set({ eventCreate: null });
    requestAnimationFrame(() => {
      const opener = openerRef.current;
      if (opener?.isConnected && opener !== document.body && !opener.closest("[inert]")) opener.focus();
      else document.querySelector<HTMLElement>('[data-testid="calendar-screen"] button')?.focus();
    });
  };
  const close = () => {
    // Saving may be waiting for a sign-in page in the browser.
    if (saving) void call("cancel_oauth", {}).catch(() => {});
    const pendingAttendee = document.getElementById(attendeesId);
    const pending = pendingAttendee instanceof HTMLInputElement ? pendingAttendee.value : "";
    const current = { summary, when, attendees: attendeesRaw, location, joinUrl, description, meeting: meetingPick };
    const calendarChanged = calSelection != null && calSelection !== defaultSelectionFor(fallbackAccountId);
    if (!quick && !calendarChanged && !pending.trim() && JSON.stringify(current) === JSON.stringify(initial)) {
      finishClose();
      return;
    }
    resumeRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setConfirmDiscard(true);
  };
  const keepEditing = () => {
    setConfirmDiscard(false);
    requestAnimationFrame(() => resumeRef.current?.isConnected && resumeRef.current.focus());
  };
  closeRequestRef.current = confirmDiscard ? keepEditing : close;
  const discardPrompt = confirmDiscard && (
    <Modal onClose={keepEditing} closeOnEsc labelledBy="event-discard-title" className="p-5">
      <div onKeyDown={beta ? undefined : trapTabFocus}>
        <h2 id="event-discard-title" className="text-lg font-semibold text-ink">{t("calendar:create.discardChanges")}</h2>
        <div className="mt-5 flex justify-end gap-3">
          <Button autoFocus onClick={keepEditing}>{t("common:action.cancel")}</Button>
          <Button variant="danger" onClick={finishClose}>{t("compose:discard")}</Button>
        </div>
      </div>
    </Modal>
  );

  // `pendingAttendee`: BETA attendee text typed but not yet a tag when
  // ⌘/Ctrl+Enter fires (the tag lands in state only after this render).
  const save = (pendingAttendee = "") => {
    if (accountId == null || !summary.trim() || saving || !range) return;
    const { startsAt, endsAt } = range;
    const raw = pendingAttendee.trim() ? `${attendeesRaw}, ${pendingAttendee}` : attendeesRaw;
    const unchangedGuests = original?.attendees?.map((a) => a.email).join(", ") === raw;
    const addresses = parseAttendees(raw);
    const attendees = unchangedGuests && original?.attendees
      ? original.attendees
      : addresses
          .filter((a, i) => addresses.findIndex((b) => b.email.toLowerCase() === a.email.toLowerCase()) === i)
          .map((a) => original?.attendees?.find((b) => b.email.toLowerCase() === a.email.toLowerCase()) ?? a);
    const args = {
      accountId,
      calendarId,
      summary: summary === original?.summary ? summary : summary.trim(),
      description: description === original?.description ? description : description.trim() || null,
      location: location === original?.location ? location : location.trim() || null,
      joinUrl: meeting !== "none" && meeting !== hosted
        ? null
        : joinUrl === original?.joinUrl ? joinUrl : joinUrl.trim() || null,
      startsAt,
      endsAt,
      allDay,
      attendees,
      // Left out when it stays as it was.
      onlineMeeting: meeting === (hosted ?? "none") ? undefined : meeting,
    };
    const done = (createdKey: "created" | "updated", saved: CalendarEvent) => {
      finishClose();
      if (reportEventSync(saved)) return;
      pushToast({
        kind: "info",
        message:
          attendees.length > 0
            ? t(`calendar:${createdKey}.withInvites`, { count: attendees.length })
            : t(`calendar:${createdKey}.plain`),
      });
    };
    const onError = (e: unknown) => pushToast({ message: errorMessage(e), kind: "error" });
    if (editingId != null) {
      update.mutate(
        { ...args, eventId: editingId, expected: open.expected, notify: true },
        { onSuccess: (saved) => done("updated", saved), onError },
      );
    } else {
      create.mutate(args, { onSuccess: (saved) => done("created", saved), onError });
    }
  };

  const inputCls =
    "h-8 rounded-control border border-hairline bg-bg0 px-2.5 text-[13px] text-ink outline-none transition placeholder:text-ink-faint focus:border-accent/60";
  const invites = parseAttendees(attendeesRaw).length > 0;
  const title = t(open.editSeries ? "calendar:edit.seriesTitle" : editingId != null ? "calendar:edit.title" : "calendar:create.title");
  const saveLabel =
    editingId != null
      ? invites
        ? t("calendar:edit.saveInvite")
        : t("calendar:edit.save")
      : invites
        ? t("calendar:create.saveInvite")
        : t("calendar:create.save");

  if (beta) {
    const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
      if (e.key === "Escape") {
        // Never let the global esc-stack see an Esc from inside the dialog:
        // it would close whatever sits under it as well.
        e.stopPropagation();
        if (!pickerOwnsEscape(e.target)) close();
      } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
        e.preventDefault();
        const el = e.target as HTMLElement;
        save(el.id === attendeesId ? ((el as HTMLInputElement).value ?? "") : "");
      }
    };
    const tags = splitAttendees(attendeesRaw);
    const invalid = tags.filter((s) => !s.includes("@"));
    const locale = dateLocale();
    const calendarOptions = (accounts ?? []).flatMap((a) => {
      const cals = writable.filter((c) => c.accountId === a.id);
      const multi = (accounts?.length ?? 0) > 1;
      const suffix = multi ? ` · ${a.email}` : "";
      return cals.length === 0
        ? [{ value: `acct:${a.id}`, label: `${t("calendar:create.localOnly")}${suffix}` }]
        : cals.map((c) => ({ value: `cal:${c.id}`, label: `${c.displayName ?? c.url}${suffix}` }));
    });
    return (<>
      <Dialog open onOpenChange={(o) => !o && close()}>
        <DialogContent
          title={title}
          data-testid="event-create"
          aria-describedby={undefined}
          style={{ width: "min(calc(100vw - 32px), 560px)" }}
          // Esc is handled in onKeyDown (an open picker first, then this
          // dialog), never by Radix, and never reaches the global esc-stack.
          onEscapeKeyDown={(e) => e.preventDefault()}
          onOpenAutoFocus={(e) => {
            e.preventDefault();
            quickRef.current?.focus();
          }}
          onKeyDown={onKeyDown}
        >
          <div className={bs.dialogBody}>
            {/* Smart quick-add: natural language fills the form below. */}
            <div>
              <div className={bs.quick}>
                <Input
                  ref={quickRef}
                  label={t("calendar:create.quickLabel")}
                  className={bs.quickInput}
                  autoComplete="off"
                  autoCorrect="off"
                  autoCapitalize="off"
                  spellCheck={false}
                  name="event-quickadd"
                  placeholder={t("calendar:create.quickPlaceholder")}
                  value={quick}
                  onChange={(e) => setQuick(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && !e.metaKey && !e.ctrlKey) {
                      e.preventDefault();
                      if (quickPreview) applyQuick();
                      else void quickAi();
                    }
                  }}
                />
                <span className={bs.quickIcon} aria-hidden>
                  <Icon name="sparkle" size={15} />
                </span>
                <span className={bs.quickEnd}>
                  {quickAiPending ? (
                    <Spinner />
                  ) : (
                    quick && (
                      <button
                        type="button"
                        className={bs.quickClear}
                        onClick={() => {
                          setQuick("");
                          quickRef.current?.focus();
                        }}
                        title={t("common:action.clear")}
                        aria-label={t("common:action.clear")}
                      >
                        <Icon name="close" size={12} />
                      </button>
                    )
                  )}
                </span>
              </div>
              <div className={bs.quickStatus} data-quiet={!quickPreview && !quickAiPending ? "" : undefined} aria-live="polite">
                {!quickPreview && quickAiPending && t("calendar:create.quickAiPending")}
                {!quickPreview && !quickAiPending && quick.trim().length >= 3 && t("calendar:create.quickAiHint")}
                {quickPreview && (
                  <>
                    {quickPreview.summary} ·{" "}
                    {new Date(quickPreview.startsAt).toLocaleString(dateLocale(), {
                      weekday: "short",
                      month: "short",
                      day: "numeric",
                      ...(quickPreview.allDay ? {} : { hour: "2-digit", minute: "2-digit" }),
                    })}
                    {". "}
                    {t("calendar:create.quickApply")}
                  </>
                )}
              </div>
            </div>

            <Input
              label={t("calendar:create.summary")}
              placeholder={t("calendar:create.summaryPlaceholder")}
              value={summary}
              onChange={(e) => setSummary(e.target.value)}
            />

            <div className={bs.when}>
              <DatePicker
                label={t("calendar:create.startDate")}
                locale={locale}
                showToday
                value={date ? new Date(`${date}T00:00`) : undefined}
                onChange={(d) => setWhen(moveEventDate(when, d ? dateInput(d.getTime()) : ""))}
              />
              {!allDay && (
                <TimePicker label={t("calendar:create.start")} format={uses12HourClock() ? "12h" : "24h"} value={time}
                  onChange={(next) => setWhen(moveEventStartTime(when, next, original))} />
              )}
              <DatePicker
                label={t("calendar:create.endDate")}
                locale={locale}
                showToday
                value={endDate ? new Date(`${endDate}T00:00`) : undefined}
                minDate={date ? new Date(`${date}T00:00`) : undefined}
                onChange={(d) => setWhen({ ...when, endDate: d ? dateInput(d.getTime()) : "" })}
              />
              {!allDay && (
                <TimePicker label={t("calendar:create.end")} format={uses12HourClock() ? "12h" : "24h"} value={endTime} onChange={(next) => setWhen(changeEventEndTime(when, next))} />
              )}
            </div>
            <div className={bs.whenMeta}>
              <Switch label={t("calendar:allDay")} checked={allDay} onCheckedChange={(checked) => setWhen(changeAllDay(when, checked))} />
              {!allDay && range && (
                <span className={bs.duration}>{formatDuration(Math.round((range.endsAt - range.startsAt) / 60_000))}</span>
              )}
            </div>

            {/* Calendar: pick the target account+calendar (create); read-only on
                edit - moving an event between calendars isn't supported. */}
            {editingId == null && calendarOptionCount > 1 && (
              <KitSelect
                label={t("calendar:create.calendar")}
                options={calendarOptions}
                value={selection ?? undefined}
                onValueChange={setCalSelection}
              />
            )}
            {editingId != null && editCalendar && (
              <div className={bs.staticField}>
                <span className={bs.staticLabel}>{t("calendar:create.calendar")}</span>
                <div className={bs.staticValue}>
                  <span
                    className={bs.swatch}
                    style={{ background: normalizeHex(editCalendar.color) ?? "var(--accent)" }}
                  />
                  <span>
                    {editCalendar.displayName ?? editCalendar.url}
                    <span className={bs.muted}>
                      {" · "}
                      {accounts?.find((a) => a.id === accountId)?.email ?? ""}
                    </span>
                  </span>
                </div>
              </div>
            )}

            <TagInput
              id={attendeesId}
              label={t("calendar:create.attendees")}
              placeholder={t("calendar:create.attendeesTagPlaceholder")}
              value={tags}
              onValueChange={(next) => {
                const flat = next.flatMap(splitAttendees);
                setAttendeesRaw(
                  flat
                    .filter((s, i) => flat.findIndex((o) => o.toLowerCase() === s.toLowerCase()) === i)
                    .join(", "),
                );
              }}
              description={
                invalid.length > 0
                  ? t("calendar:create.attendeesInvalid", { list: invalid.join(", "), count: invalid.length })
                  : invites
                    ? t("calendar:create.attendeesHint")
                    : undefined
              }
            />

            <Input
              label={t("calendar:create.location")}
              placeholder={t("calendar:create.locationPlaceholder")}
              value={location}
              onChange={(e) => setLocation(e.target.value)}
            />

            {meetingChoices.length > 1 && (
              <KitSelect
                label={t("calendar:meeting.label")}
                options={meetingOptions}
                value={meeting}
                onValueChange={(v) => setMeetingPick(v as MeetingChoice)}
              />
            )}
            {meetingNote ? (
              <div className={bs.staticField}>
                {meetingChoices.length === 1 && <span className={bs.staticLabel}>{t(`calendar:meeting.${meeting}`)}</span>}
                <span className={`${bs.muted} ${bs.meetingNote}`}>{meetingNote}</span>
              </div>
            ) : (
              <Input
                label={t("calendar:create.joinUrl")}
                placeholder="https://"
                value={joinUrl}
                onChange={(e) => setJoinUrl(e.target.value)}
              />
            )}

            <Textarea
              label={t("calendar:create.description")}
              rows={3}
              value={description}
              onChange={(e) => setDescription(e.target.value)}
            />

            <footer className={bs.footer}>
              <span className={bs.hint}>{t("calendar:create.saveHint")}</span>
              <Button variant="ghost" onClick={close}>
                {t("common:action.cancel")}
              </Button>
              <Button
                variant="primary"
                disabled={!summary.trim() || accountId == null || !range}
                busy={saving}
                onClick={() => save()}
              >
                {saveLabel}
              </Button>
            </footer>
          </div>
        </DialogContent>
      </Dialog>
      {discardPrompt}
    </>);
  }

  return (<>
    <div
      ref={overlayExit}
      className="co-overlay flex items-start justify-center pt-[10vh]"
      onMouseDown={(e) => {
        e.preventDefault();
        close();
      }}
      onKeyDown={(e) => {
        if (e.key === "Tab") {
          trapTabFocus(e);
        } else if (e.key === "Escape") {
          e.stopPropagation();
          close();
        } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
          e.preventDefault();
          save();
        }
      }}
    >
      <div
        data-testid="event-create"
        role="dialog"
        aria-modal="true"
        aria-label={title}
        className="co-fade-in flex max-h-[84vh] w-[540px] flex-col rounded-xl border border-hairline bg-bg1"
        style={{ boxShadow: "var(--elev-2)" }}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <header className="flex items-center justify-between px-5 pt-4">
          <h2 className="text-[13px] font-semibold text-ink-muted">
            {title}
          </h2>
          <IconButton icon="close" label={t("common:action.cancel")} onClick={close} />
        </header>

        <div className="min-h-0 overflow-y-auto px-5 pt-2 pb-4">
        {/* Smart quick-add: natural language fills the form below. */}
        <AiSurface className="relative">
          <AiSparkle size={15} className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2" />
          <input
            ref={quickRef}
            autoComplete="off"
            autoCorrect="off"
            autoCapitalize="off"
            spellCheck={false}
            name="event-quickadd"
            className="co-ai-fill w-full rounded-card py-2 pr-9 pl-8 text-base text-ink outline-none placeholder:text-ink-faint focus-visible:outline-none"
            placeholder={t("calendar:create.quickPlaceholder")}
            value={quick}
            onChange={(e) => setQuick(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.metaKey && !e.ctrlKey) {
                e.preventDefault();
                if (quickPreview) applyQuick();
                else void quickAi();
              }
            }}
          />
          {quickAiPending ? (
            <Spinner className="co-ai-icon absolute top-1/2 right-2.5 -translate-y-1/2" />
          ) : (
            quick && (
              <button
                type="button"
                onClick={() => {
                  setQuick("");
                  quickRef.current?.focus();
                }}
                title={t("common:action.clear")}
                aria-label={t("common:action.clear")}
                className="absolute top-1/2 right-2 flex size-5 -translate-y-1/2 items-center justify-center rounded-full text-ink-faint transition hover:bg-bg2 hover:text-ink"
              >
                <Icon name="close" size={12} />
              </button>
            )
          )}
        </AiSurface>
        <div className="co-ai-icon mt-1 mb-3 h-4 px-1 text-xs">
          {!quickPreview && quickAiPending && <span>{t("calendar:create.quickAiPending")}</span>}
          {!quickPreview && !quickAiPending && quick.trim().length >= 3 && (
            <span className="text-ink-faint">{t("calendar:create.quickAiHint")}</span>
          )}
          {quickPreview && (
            <>
              {quickPreview.summary} ·{" "}
              {new Date(quickPreview.startsAt).toLocaleString(dateLocale(), {
                weekday: "short",
                month: "short",
                day: "numeric",
                ...(quickPreview.allDay ? {} : { hour: "2-digit", minute: "2-digit" }),
              })}{" "}
 - {t("calendar:create.quickApply")}
            </>
          )}
        </div>

        {/* Title: the big, borderless headline field */}
        <input
          className="mb-3 w-full border-b border-hairline bg-transparent pb-2 text-[20px] font-semibold text-ink outline-none placeholder:text-ink-faint focus:border-accent/60"
          placeholder={t("calendar:create.summary")}
          value={summary}
          onChange={(e) => setSummary(e.target.value)}
        />

        <div className="flex flex-col gap-3">
          {/* When: date, start → end, duration; all-day switch below */}
          <Row icon="clock" label={t("calendar:create.section.when")}>
            <div className="grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)] items-end gap-2">
              <label className="flex min-w-0 flex-col gap-1 text-xs text-ink-muted">
                {t("calendar:create.startDate")}
                <input type="date" className={inputCls} value={date}
                  onChange={(e) => setWhen(moveEventDate(when, e.target.value))} />
              </label>
              {!allDay && (
                <label className="flex min-w-0 flex-col gap-1 text-xs text-ink-muted">
                  {t("calendar:create.start")}
                  <input type="time" className={inputCls} value={time}
                    onChange={(e) => setWhen(moveEventStartTime(when, e.target.value, original))} />
                </label>
              )}
              <label className="flex min-w-0 flex-col gap-1 text-xs text-ink-muted">
                {t("calendar:create.endDate")}
                <input type="date" className={inputCls} value={endDate} min={date}
                  onChange={(e) => setWhen({ ...when, endDate: e.target.value })} />
              </label>
              {!allDay && (
                <label className="flex min-w-0 flex-col gap-1 text-xs text-ink-muted">
                  {t("calendar:create.end")}
                  <input type="time" className={inputCls} value={endTime}
                    onChange={(e) => setWhen(changeEventEndTime(when, e.target.value))} />
                </label>
              )}
            </div>
            <div className="mt-2 flex items-center gap-3 text-[12.5px] text-ink-muted">
              <label className="inline-flex cursor-pointer items-center gap-2 select-none">
                <Toggle checked={allDay} onChange={(checked) => setWhen(changeAllDay(when, checked))} label={t("calendar:allDay")} />
                {t("calendar:allDay")}
              </label>
              {!allDay && range && (
                <span className="text-ink-faint tabular-nums">
                  {formatDuration(Math.round((range.endsAt - range.startsAt) / 60_000))}
                </span>
              )}
            </div>
          </Row>

          {/* Calendar: pick the target account+calendar (create); read-only on
              edit - moving an event between calendars isn't supported. */}
          {editingId == null && calendarOptionCount > 1 && (
            <Row icon="calendar" label={t("calendar:create.calendar")}>
              <div className="relative">
                <span
                  className="pointer-events-none absolute top-1/2 left-2.5 size-2.5 -translate-y-1/2 rounded-full"
                  style={{
                    background: normalizeHex(selectedCalendar?.color) ?? "var(--accent)",
                  }}
                />
                <select
                  aria-label={t("calendar:create.calendar")}
                  className={`${inputCls} w-full cursor-pointer pl-7`}
                  value={selection ?? ""}
                  onChange={(e) => setCalSelection(e.target.value)}
                >
                  {(accounts ?? []).map((a) => {
                    const cals = writable.filter((c) => c.accountId === a.id);
                    return (
                      <optgroup key={a.id} label={a.email}>
                        {cals.length === 0 ? (
                          <option value={`acct:${a.id}`}>{t("calendar:create.localOnly")}</option>
                        ) : (
                          cals.map((c) => (
                            <option key={c.id} value={`cal:${c.id}`}>
                              {c.displayName ?? c.url}
                            </option>
                          ))
                        )}
                      </optgroup>
                    );
                  })}
                </select>
              </div>
            </Row>
          )}
          {editingId != null && editCalendar && (
            <Row icon="calendar" label={t("calendar:create.calendar")}>
              <div className="flex h-8 items-center gap-2 text-[13px] text-ink-muted">
                <span
                  className="size-2.5 shrink-0 rounded-full"
                  style={{ background: normalizeHex(editCalendar.color) ?? "var(--accent)" }}
                />
                <span className="truncate">
                  {editCalendar.displayName ?? editCalendar.url}
                  <span className="text-ink-faint">
                    {" · "}
                    {accounts?.find((a) => a.id === accountId)?.email ?? ""}
                  </span>
                </span>
              </div>
            </Row>
          )}

          <Row icon="users" label={t("calendar:create.attendees")}>
            <input
              aria-label={t("calendar:create.attendees")}
              className={`${inputCls} w-full`}
              placeholder={t("calendar:create.attendeesPlaceholder")}
              value={attendeesRaw}
              onChange={(e) => setAttendeesRaw(e.target.value)}
            />
          </Row>

          <Row icon="pin" label={t("calendar:create.location")}>
            <input
              aria-label={t("calendar:create.location")}
              className={`${inputCls} w-full`}
              placeholder={t("calendar:create.location")}
              value={location}
              onChange={(e) => setLocation(e.target.value)}
            />
          </Row>

          <Row icon="video" label={t("calendar:create.joinUrl")}>
            <div className="flex flex-col gap-2">
              {meetingChoices.length > 1 && (
                <select
                  aria-label={t("calendar:meeting.label")}
                  className={`${inputCls} w-full cursor-pointer`}
                  value={meeting}
                  onChange={(e) => setMeetingPick(e.target.value as MeetingChoice)}
                >
                  {meetingOptions.map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}
                </select>
              )}
              {meetingNote ? (
                <span className="py-1 text-[12.5px] break-all text-ink-muted">
                  {meetingChoices.length === 1 && `${t(`calendar:meeting.${meeting}`)} · `}
                  {meetingNote}
                </span>
              ) : (
                <input
                  aria-label={t("calendar:create.joinUrl")}
                  className={`${inputCls} w-full`}
                  placeholder={t("calendar:create.joinUrl")}
                  value={joinUrl}
                  onChange={(e) => setJoinUrl(e.target.value)}
                />
              )}
            </div>
          </Row>

          <Row icon="notes" label={t("calendar:create.description")}>
            <textarea
              aria-label={t("calendar:create.description")}
              className={`${inputCls} block h-auto min-h-20 w-full resize-y py-2`}
              placeholder={t("calendar:create.description")}
              value={description}
              onChange={(e) => setDescription(e.target.value)}
            />
          </Row>
        </div>
        </div>

        <footer className="flex items-center gap-2 border-t border-hairline px-5 py-3">
          <span className="text-[11.5px] text-ink-faint">{t("calendar:create.saveHint")}</span>
          <div className="grow" />
          <Button variant="ghost" onClick={close}>
            {t("common:action.cancel")}
          </Button>
          <Button
            variant="primary"
            disabled={!summary.trim() || accountId == null || !range}
            busy={saving}
            onClick={() => save()}
          >
            {saveLabel}
          </Button>
        </footer>
      </div>
    </div>
    {discardPrompt}
  </>);
}
