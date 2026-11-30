import { afterEach, describe, expect, it, vi } from "vitest";
import { handleNotificationAction, meetingReminderOptions } from "./meetingReminder";

afterEach(() => vi.useRealTimers());

describe("meeting notification actions", () => {
  it("joins only the tapped meeting, once, and keeps other taps independent", () => {
    const first = meetingReminderOptions("https://meet.example.test/one");
    const second = meetingReminderOptions("https://meet.example.test/two");
    const focus = vi.fn();
    const join = vi.fn();
    const tap = (notification: unknown) => handleNotificationAction({ actionId: "tap", notification }, focus, join);

    tap({ id: second.id, title: "Mail" });
    tap({ ...first, actionTypeId: "an-earlier-session" });
    handleNotificationAction({ actionId: "dismiss", notification: second }, focus, join);
    expect(join).not.toHaveBeenCalled();
    expect(focus).toHaveBeenCalledTimes(2);

    tap(second);
    tap(second);
    handleNotificationAction(first, focus, join);
    expect(join.mock.calls).toEqual([
      ["https://meet.example.test/two"],
      ["https://meet.example.test/one"],
    ]);
  });

  it("leaves an expired, unidentified, or non-web link unopened", () => {
    vi.useFakeTimers();
    const reminder = meetingReminderOptions("https://meet.example.test/expired");
    const other = meetingReminderOptions("https://meet.example.test/live");
    expect(meetingReminderOptions(null)).toEqual({});
    expect(meetingReminderOptions("missing address")).toEqual({});
    expect(meetingReminderOptions("file:///notes")).toEqual({});
    const join = vi.fn();
    const focus = vi.fn();
    handleNotificationAction({ notification: other }, focus, join);
    handleNotificationAction({ actionId: "tap", notification: { id: reminder.id } }, focus, join);
    vi.advanceTimersByTime(15 * 60_000);
    handleNotificationAction({ actionId: "tap", notification: reminder }, focus, join);
    expect(join).not.toHaveBeenCalled();
  });
});
