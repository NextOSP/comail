import { describe, expect, it } from "vitest";
import { niceCeiling, usageSeries } from "./aiUsageSeries";

const NOW = new Date(2026, 11, 3, 15, 0); // Thu 3 Dec 2026, local

describe("usageSeries", () => {
  it("gives one daily bucket per day, ending today, with missing days as zero", () => {
    const s = usageSeries(
      [
        { date: "2026-12-03", totalTokens: 900, requests: 3 },
        { date: "2026-11-20", totalTokens: 100, requests: 1 },
      ],
      "30d",
      NOW,
    );
    expect(s.unit).toBe("day");
    expect(s.buckets).toHaveLength(30);
    expect(s.buckets[s.buckets.length - 1]?.tokens).toBe(900);
    expect(s.tokens).toBe(1000);
    expect(s.requests).toBe(4);
    expect(s.dailyAverage).toBeCloseTo(1000 / 30);
    expect(s.busiest?.tokens).toBe(900);
  });

  it("compares with the same-length period just before", () => {
    const s = usageSeries(
      [
        { date: "2026-12-03", totalTokens: 50, requests: 1 },
        { date: "2026-11-01", totalTokens: 70, requests: 1 }, // 33 days back: previous period
        { date: "2026-10-01", totalTokens: 999, requests: 1 }, // older than both
      ],
      "30d",
      NOW,
    );
    expect(s.tokens).toBe(50);
    expect(s.previousTokens).toBe(70);
  });

  it("groups 12 months into Monday-first weeks", () => {
    const s = usageSeries(
      [
        { date: "2026-11-30", totalTokens: 10, requests: 1 }, // Monday
        { date: "2026-12-03", totalTokens: 5, requests: 1 }, // Thursday, same week
      ],
      "12m",
      NOW,
    );
    expect(s.unit).toBe("week");
    const last = s.buckets[s.buckets.length - 1];
    expect(last.start.getDay()).toBe(1);
    expect(last.tokens).toBe(15);
    expect(s.buckets.every((b) => b.start.getDay() === 1)).toBe(true);
  });
});

describe("niceCeiling", () => {
  it("rounds up to 1, 2 or 5 steps", () => {
    expect(niceCeiling(0)).toBe(1);
    expect(niceCeiling(840)).toBe(1000);
    expect(niceCeiling(17_500)).toBe(20_000);
    expect(niceCeiling(31_000)).toBe(50_000);
  });
});
