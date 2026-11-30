import { addDays, startOfDayMs } from "./calendarGrid";

const pad = (value: number) => String(value).padStart(2, "0");

export function dateInput(ms: number): string {
  const d = new Date(ms);
  return `${d.getFullYear().toString().padStart(4, "0")}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

function timeInput(ms: number): string {
  const d = new Date(ms);
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** The form shows the last included day. Calendar providers use an exclusive end. */
export function eventTimeFields(startsAt: number, endsAt?: number, allDay = false) {
  const end = endsAt != null && endsAt > startsAt
    ? endsAt
    : allDay ? startOfDayMs(startsAt, 1) : startsAt + 30 * 60_000;
  return {
    date: dateInput(startsAt), time: timeInput(startsAt), allDay,
    endDate: dateInput(allDay ? end - 1 : end), endTime: timeInput(end),
  };
}

type Fields = ReturnType<typeof eventTimeFields>;
type Original = { startsAt?: number; endsAt?: number; allDay?: boolean };

export function eventTimeRange(fields: Fields, original?: Original) {
  const { date, time, endDate, endTime, allDay } = fields;
  const initial = original?.startsAt != null && !!original.allDay === allDay
    ? eventTimeFields(original.startsAt, original.endsAt, allDay)
    : undefined;
  // Keep seconds and the original UTC offset during a repeated local hour
  // when the user did not change that end of the range.
  const startsAt = original?.startsAt != null && initial?.date === date && (allDay || initial.time === time)
    ? original.startsAt
    : new Date(`${date}T${allDay ? "00:00" : time}`).getTime();
  const endInput = new Date(`${endDate}T${allDay ? "00:00" : endTime}`).getTime();
  const endsAt = original?.endsAt != null && initial?.endDate === endDate && (allDay || initial.endTime === endTime)
    ? original.endsAt
    : allDay ? startOfDayMs(endInput, 1) : endInput;
  return Number.isFinite(startsAt) && endsAt > startsAt ? { startsAt, endsAt } : null;
}

/** Move both dates by the same number of local calendar days. */
export function moveEventDate(fields: Fields, date: string): Fields {
  const days = (Date.parse(date) - Date.parse(fields.date)) / 86_400_000;
  const end = new Date(`${fields.endDate}T12:00`).getTime();
  const endDate = Number.isFinite(days) && Number.isFinite(end)
    ? dateInput(addDays(end, days))
    : fields.endDate;
  return { ...fields, date, endDate };
}

export function moveEventStartTime(fields: Fields, time: string, original?: Original): Fields {
  const range = eventTimeRange(fields, original);
  const start = new Date(`${fields.date}T${time}`).getTime();
  if (!range || !Number.isFinite(start)) return { ...fields, time };
  const end = start + (range.endsAt - range.startsAt);
  return { ...fields, time, endDate: dateInput(end), endTime: timeInput(end) };
}

export function changeEventEndTime(fields: Fields, endTime: string): Fields {
  const overnight = endTime !== "" && fields.date === fields.endDate && endTime <= fields.time;
  const endDate = overnight ? dateInput(addDays(Date.parse(`${fields.date}T12:00`), 1)) : fields.endDate;
  return { ...fields, endTime, endDate };
}

export function changeAllDay(fields: Fields, allDay: boolean): Fields {
  let endDate = fields.endDate;
  // A timed midnight end belongs to the previous displayed all-day date.
  if (endDate && fields.endTime === "00:00" && allDay !== fields.allDay) {
    const shifted = dateInput(addDays(Date.parse(`${endDate}T12:00`), allDay ? -1 : 1));
    endDate = shifted < fields.date ? fields.date : shifted;
  }
  return { ...fields, allDay, endDate };
}
