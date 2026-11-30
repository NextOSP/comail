import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { buildCommandContext } from "../keyboard/context";
import { useUi } from "../stores/ui";
import { scheduleCalendarDelete } from "./calendarDelete";

describe("calendar deletion during the undo window", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    useUi.setState(useUi.getInitialState(), true);
  });
  afterEach(() => {
    vi.useRealTimers();
    useUi.setState(useUi.getInitialState(), true);
  });

  it("can undo after leaving the calendar without touching the original event", async () => {
    const commit = vi.fn(async () => {});
    scheduleCalendarDelete(21, "Design review", commit);
    expect(useUi.getState().pendingCalendarDeletes).toEqual([21]);
    useUi.getState().setView("inbox");
    buildCommandContext().undo();
    await vi.advanceTimersByTimeAsync(7000);
    expect(commit).not.toHaveBeenCalled();
    expect(useUi.getState().pendingCalendarDeletes).toEqual([]);
    expect(useUi.getState().toasts).toEqual([]);
  });

  it("deduplicates a pending delete and keeps other events independently undoable", async () => {
    const first = vi.fn(async () => {});
    const second = vi.fn(async () => {});
    scheduleCalendarDelete(21, "Design review", first);
    scheduleCalendarDelete(21, "Design review", first);
    scheduleCalendarDelete(32, "Planning", second);
    expect(useUi.getState().toasts).toHaveLength(2);
    useUi.getState().toasts[1].onAction?.();
    await vi.advanceTimersByTimeAsync(5999);
    expect(first).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(first).toHaveBeenCalledTimes(1);
    expect(second).not.toHaveBeenCalled();
    expect(useUi.getState().pendingCalendarDeletes).toEqual([]);
  });

  it("drops the undo action at dispatch and shows the event again if saving fails", async () => {
    let reject!: (reason: Error) => void;
    scheduleCalendarDelete(21, "Planning", () => new Promise<void>((_resolve, fail) => { reject = fail; }));
    await vi.advanceTimersByTimeAsync(6000);
    expect(useUi.getState().lastUndo).toBeNull();
    expect(useUi.getState().pendingCalendarDeletes).toEqual([21]);
    reject(new Error("Could not save deletion"));
    await vi.advanceTimersByTimeAsync(0);
    expect(useUi.getState().pendingCalendarDeletes).toEqual([]);
    expect(useUi.getState().toasts).toMatchObject([{ kind: "error", message: "Could not save deletion" }]);
  });
});
