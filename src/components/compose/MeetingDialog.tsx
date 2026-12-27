import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { errorMessage } from "../../ipc/errors";
import { call } from "../../ipc/commands";
import type { Address, CalendarEvent, MeetingProvider } from "../../ipc/types";
import { useBetaUi } from "../../lib/betaUi";
import { calendarDurationFormatter } from "../../lib/calendarGrid";
import { dateLocale, uses12HourClock } from "../../lib/dateLocale";
import { eventTimeFields } from "../../lib/eventFormTime";
import { nextMeetingStart } from "../../lib/meeting";
import { useCreateEvent } from "../../queries/hooks";
import { DatePicker } from "../kit/date-picker/date-picker";
import { Input } from "../kit/input/input";
import { Select } from "../kit/select/select";
import { Switch } from "../kit/switch/switch";
import { TimePicker } from "../kit/time-picker/time-picker";
import { Button } from "../ui/Button";
import { Toggle } from "../ui/Field";
import { Modal } from "../ui/Modal";
import s from "./meetingDialog.module.css";

const DURATIONS = [15, 30, 45, 60, 90, 120];
const NAMES: Record<MeetingProvider, string> = { teams: "Microsoft Teams", zoom: "Zoom" };

/** The composer's meeting panel: creates the event with its Teams or Zoom
 *  meeting on the From account, then hands it back for the email. */
export function MeetingDialog({
  accountId,
  providers,
  subject,
  guests,
  onCreated,
  onClose,
}: {
  accountId: number;
  providers: MeetingProvider[];
  subject: string;
  /** To and Cc, without the sender. Bcc stays private, so it isn't offered. */
  guests: Address[];
  onCreated: (event: CalendarEvent) => void;
  onClose: () => void;
}) {
  const { t, i18n } = useTranslation();
  const beta = useBetaUi();
  const create = useCreateEvent();
  const [provider, setProvider] = useState(providers[0]);
  const [title, setTitle] = useState(subject.trim());
  const initial = useMemo(() => eventTimeFields(nextMeetingStart()), []);
  const [date, setDate] = useState(initial.date);
  const [time, setTime] = useState(initial.time);
  const [minutes, setMinutes] = useState(30);
  const [invite, setInvite] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const formatDuration = useMemo(() => calendarDurationFormatter(i18n.language), [i18n.language]);
  const startsAt = new Date(`${date}T${time}`).getTime();
  const ready = Number.isFinite(startsAt) && !create.isPending;

  const close = () => {
    // Creating may be waiting for a sign-in page in the browser.
    if (create.isPending) void call("cancel_oauth", {}).catch(() => {});
    else onClose();
  };

  const submit = () => {
    if (!ready) return;
    setError(null);
    create.mutate(
      {
        accountId,
        summary: title.trim() || t("compose:meeting.defaultTitle"),
        startsAt,
        endsAt: startsAt + minutes * 60_000,
        attendees: invite ? guests : [],
        onlineMeeting: provider,
      },
      { onSuccess: onCreated, onError: (e) => setError(errorMessage(e)) },
    );
  };

  const providerOptions = providers.map((value) => ({ value, label: NAMES[value] }));
  const durations = DURATIONS.map((m) => ({ value: String(m), label: formatDuration(m) }));
  const people = guests.map((g) => g.name || g.email).join(", ");
  const note = !guests.length
    ? t("compose:meeting.noGuests")
    : invite
      ? t("compose:meeting.inviteOn", { count: guests.length })
      : t("compose:meeting.inviteOff");
  const field = "h-8 w-full rounded-control border border-hairline bg-bg0 px-2.5 text-[13px] text-ink outline-none focus:border-accent/60";

  return (
    <Modal
      onClose={close}
      closeOnEsc
      manageFocus
      width={500}
      title={beta ? t("compose:meeting.title") : undefined}
      labelledBy={beta ? undefined : "meeting-dialog-title"}
      className={beta ? "" : "p-5"}
    >
      <form
        className={s.form}
        data-testid="meeting-dialog"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        {!beta && (
          <h2 id="meeting-dialog-title" className="text-lg font-semibold text-ink">
            {t("compose:meeting.title")}
          </h2>
        )}
        {beta ? (
          <>
            {providers.length > 1 && (
              <Select
                label={t("compose:meeting.service")}
                options={providerOptions}
                value={provider}
                onValueChange={(v) => setProvider(v as MeetingProvider)}
              />
            )}
            <Input
              label={t("calendar:create.summary")}
              placeholder={t("compose:meeting.defaultTitle")}
              value={title}
              onChange={(e) => setTitle(e.target.value)}
            />
            <div className={s.when}>
              <DatePicker
                label={t("compose:meeting.date")}
                locale={dateLocale()}
                showToday
                value={date ? new Date(`${date}T00:00`) : undefined}
                onChange={(d) => setDate(d ? eventTimeFields(d.getTime()).date : "")}
              />
              <TimePicker
                label={t("calendar:create.start")}
                format={uses12HourClock() ? "12h" : "24h"}
                value={time}
                onChange={setTime}
              />
              <Select
                label={t("compose:meeting.duration")}
                options={durations}
                value={String(minutes)}
                onValueChange={(v) => setMinutes(Number(v))}
              />
            </div>
          </>
        ) : (
          <>
            {providers.length > 1 && (
              <label className={s.label}>
                {t("compose:meeting.service")}
                <select className={field} value={provider} onChange={(e) => setProvider(e.target.value as MeetingProvider)}>
                  {providerOptions.map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}
                </select>
              </label>
            )}
            <label className={s.label}>
              {t("calendar:create.summary")}
              <input
                className={field}
                placeholder={t("compose:meeting.defaultTitle")}
                value={title}
                onChange={(e) => setTitle(e.target.value)}
              />
            </label>
            <div className={s.when}>
              <label className={s.label}>
                {t("compose:meeting.date")}
                <input type="date" className={field} value={date} onChange={(e) => setDate(e.target.value)} />
              </label>
              <label className={s.label}>
                {t("calendar:create.start")}
                <input type="time" className={field} value={time} onChange={(e) => setTime(e.target.value)} />
              </label>
              <label className={s.label}>
                {t("compose:meeting.duration")}
                <select className={field} value={minutes} onChange={(e) => setMinutes(Number(e.target.value))}>
                  {durations.map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}
                </select>
              </label>
            </div>
          </>
        )}
        <div className={s.guests}>
          {guests.length > 0 && (
            <>
              {beta ? (
                <Switch label={t("compose:meeting.invite")} checked={invite} onCheckedChange={setInvite} />
              ) : (
                <span className={s.toggle}>
                  <Toggle checked={invite} onChange={setInvite} label={t("compose:meeting.invite")} />
                  {t("compose:meeting.invite")}
                </span>
              )}
              <span className={s.people} title={guests.map((g) => g.email).join(", ")}>{people}</span>
            </>
          )}
          <span className={s.note}>{note}</span>
        </div>
        {error && <p role="alert" className={s.error}>{error}</p>}
        <footer className={s.footer}>
          <Button variant="ghost" onClick={close}>{t("common:action.cancel")}</Button>
          <Button variant="primary" type="submit" busy={create.isPending} disabled={!ready}>
            {t("compose:meeting.create")}
          </Button>
        </footer>
      </form>
    </Modal>
  );
}
