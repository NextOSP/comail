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
