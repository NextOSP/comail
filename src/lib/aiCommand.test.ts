import { describe, expect, it, vi } from "vitest";
import type { AiIntent } from "../ipc/types";
import { useUi } from "../stores/ui";
import { describeIntent, guessIntent, looksLikeInstruction, runAiCommand } from "./aiCommand";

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

const none: AiIntent = {
  kind: "none",
  summary: null,
  location: null,
  startsAt: null,
  endsAt: null,
  allDay: null,
  to: null,
  subject: null,
  body: null,
  query: null,
  view: null,
};

describe("looksLikeInstruction", () => {
  it("treats action sentences as instructions", () => {
    expect(looksLikeInstruction("create meeting tmr 8pm with Hoang")).toBe(true);
    expect(looksLikeInstruction("reply to Sam about the invoice")).toBe(true);
    expect(looksLikeInstruction("tạo cuộc họp 8h tối mai với Hoàng")).toBe(true);
    expect(looksLikeInstruction("lên lịch gọi với Duy thứ 6")).toBe(true);
  });

  it("keeps plain search terms as searches", () => {
    expect(looksLikeInstruction("invoice")).toBe(false);
    expect(looksLikeInstruction("create")).toBe(false);
    expect(looksLikeInstruction("quarterly report")).toBe(false);
    expect(looksLikeInstruction("from:john budget")).toBe(false);
    expect(looksLikeInstruction("creative brief")).toBe(false);
  });
});

describe("guessIntent", () => {
  it("names the row before the AI answers", () => {
    expect(guessIntent("create meeting tmr 8pm with Hoang")).toBe("event");
    expect(guessIntent("tạo cuộc họp với Hoàng")).toBe("event");
    expect(guessIntent("write an email to Mai about the quote")).toBe("email");
    expect(guessIntent("summarize this week")).toBe("other");
  });
});

describe("describeIntent", () => {
  it("shows what, when and where for an event", () => {
    const now = new Date(2026, 11, 4, 10, 0);
    const startsAt = new Date(2026, 11, 5, 20, 0).getTime();
    const read = describeIntent(
      { ...none, kind: "create_event", summary: "Meeting with Hoang", startsAt, location: "Office" },
      now,
    );
    expect(read.title).toBe("Meeting with Hoang");
    expect(read.detail).toMatch(/^Tomorrow, 8:00\sPM · Office$/);
  });

  it("explains when the AI could not tell what to do", () => {
    expect(describeIntent(none).detail).toBeTruthy();
  });
});
