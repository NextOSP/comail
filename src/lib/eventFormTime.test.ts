import { describe, expect, it } from "vitest";
import {
  changeAllDay, changeEventEndTime, eventTimeFields, eventTimeRange, moveEventDate, moveEventStartTime,
} from "./eventFormTime";
import { calendarPrefill } from "./calendarSuggestion";

const ms = (localTime: string) => new Date(localTime).getTime();

describe("event editor date ranges", () => {
  it("keeps the original ends of a multi-day meeting, including seconds", () => {
    const original = { startsAt: ms("2026-10-09T17:30:24"), endsAt: ms("2026-10-11T16:45:42") };
    const fields = eventTimeFields(original.startsAt, original.endsAt);
    expect(fields.endDate).toBe("2026-10-11");
    expect(eventTimeRange(fields, original)).toEqual(original);
    expect(eventTimeRange({ ...fields, endTime: "19:00" }, original)).toEqual({
      startsAt: original.startsAt, endsAt: ms("2026-10-11T19:00"),
    });
  });

  it("keeps an original instant in the repeated fall-back hour during an unrelated edit", () => {
    const startsAt = Date.parse("2026-11-01T01:35:29-05:00");
    const endsAt = Date.parse("2026-11-01T02:35:29-05:00");
    expect(eventTimeRange(eventTimeFields(startsAt, endsAt), { startsAt, endsAt })).toEqual({ startsAt, endsAt });
  });

  it("labels all-day events through their last included date, across a clock change", () => {
    const startsAt = ms("2026-03-07T00:00");
    const endsAt = ms("2026-03-10T00:00");
    const fields = eventTimeFields(startsAt, endsAt, true);
    expect(fields.endDate).toBe("2026-03-09");
    expect(eventTimeRange(fields)).toEqual({ startsAt, endsAt });
    const moved = moveEventDate(fields, "2026-03-08");
    expect(eventTimeRange(moved)).toEqual({ startsAt: ms("2026-03-08T00:00"), endsAt: ms("2026-03-11T00:00") });
  });

  it("keeps midnight ends overnight when toggling between timed and all day", () => {
    const fields = eventTimeFields(ms("2026-04-02T23:30"), ms("2026-04-03T00:00"));
    const allDay = changeAllDay(fields, true);
    expect(allDay.endDate).toBe("2026-04-02");
    expect(changeAllDay(allDay, false)).toEqual(fields);
  });

  it("keeps the duration when a changed start pushes the end past midnight", () => {
    const fields = eventTimeFields(ms("2026-08-03T20:30"), ms("2026-08-03T22:00"));
    expect(moveEventStartTime(fields, "23:30")).toMatchObject({ date: "2026-08-03", endDate: "2026-08-04", endTime: "01:00" });
    expect(changeEventEndTime(fields, "00:15")).toMatchObject({ endDate: "2026-08-04", endTime: "00:15" });
    expect(eventTimeRange({ ...fields, endDate: "" })).toBeNull();
    expect(eventTimeRange({ ...fields, endDate: "2026-08-01" })).toBeNull();
  });

  it("gives an all-day AI suggestion without an end the next local midnight", () => {
    const suggestion = { title: "Practice", start: "2026-03-08", end: null, allDay: true, location: "Studio", description: null };
    expect(calendarPrefill(suggestion)).toMatchObject({
      startsAt: ms("2026-03-08T00:00"), endsAt: ms("2026-03-09T00:00"), location: "Studio", allDay: true,
    });
  });
});
