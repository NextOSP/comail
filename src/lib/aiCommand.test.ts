import { expect, it, vi } from "vitest";
import { useUi } from "../stores/ui";
import { runAiCommand } from "./aiCommand";

vi.mock(import("../ipc/mock"), async (importOriginal) => ({
  ...await importOriginal(),
  MOCK_MODE: true,
}));

it("opens a confirmation form with an AI event's all-day range and location", async () => {
  vi.useFakeTimers();
  try {
    vi.setSystemTime(new Date(2026, 2, 7, 12));
    const pending = runAiCommand("schedule all-day event tomorrow at Studio A");
    await vi.advanceTimersByTimeAsync(1000);
    await pending;
    expect(useUi.getState().eventCreate?.prefill).toMatchObject({
      location: "Studio A", allDay: true,
      startsAt: new Date(2026, 2, 8).getTime(), endsAt: new Date(2026, 2, 9).getTime(),
    });
    expect(useUi.getState().eventCreate?.prefill?.description).toBeUndefined();
  } finally {
    useUi.setState(useUi.getInitialState(), true);
    vi.useRealTimers();
  }
});
