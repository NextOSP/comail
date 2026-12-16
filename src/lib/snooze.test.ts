import { describe, expect, it } from "vitest";
import { parseNaturalTime } from "./snooze";

describe("calendar times in snooze and send later", () => {
  it.each([[2, 8], [10, 1]])("keeps the requested clock time through a clock change", (month, day) => {
    const now = new Date(2026, month, day - 1, 23, 45);
    const nine = new Date(2026, month, day, 9).getTime();
    for (const input of ["9am", "tomorrow 9am", "sunday 9am"]) {
      expect(parseNaturalTime(input, now)?.at).toBe(nine);
    }
    expect(parseNaturalTime("tonight", now)?.at).toBe(new Date(2026, month, day, 19).getTime());
    expect(parseNaturalTime("24h", now)?.at).toBe(now.getTime() + 24 * 3_600_000);
  });
});

describe("tonight and today times", () => {
  const day = (h: number, d = 16) => new Date(2026, 11, d, h).getTime();

  it("reads a tonight time without am/pm as the evening", () => {
    const afternoon = new Date(2026, 11, 16, 15);
    expect(parseNaturalTime("tonight 8", afternoon)?.at).toBe(day(20));
    expect(parseNaturalTime("tonight at 9", afternoon)?.at).toBe(day(21));
    expect(parseNaturalTime("tonight 8pm", afternoon)?.at).toBe(day(20));
    expect(parseNaturalTime("tonight 8", new Date(2026, 11, 16, 5))?.at).toBe(day(20));
    expect(parseNaturalTime("tonight 00:30", afternoon)?.at).toBe(new Date(2026, 11, 17, 0, 30).getTime());
    expect(parseNaturalTime("tonight 1", afternoon)?.at).toBe(day(1, 17));
  });

  it("rolls a passed tonight time to tomorrow", () => {
    expect(parseNaturalTime("tonight 8pm", new Date(2026, 11, 16, 21))?.at).toBe(day(20, 17));
  });

  it("refuses a today time that has already passed", () => {
    const afternoon = new Date(2026, 11, 16, 15);
    expect(parseNaturalTime("today 9am", afternoon)).toBeNull();
    expect(parseNaturalTime("today 11pm", afternoon)?.at).toBe(day(23));
  });
});
