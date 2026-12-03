import type { AiUsageDay } from "../ipc/types";

export type UsageRange = "30d" | "90d" | "12m";

export interface UsageBucket {
  /** First day of the bucket (local midnight). */
  start: Date;
  /** Last day of the bucket (equal to start for daily buckets). */
  end: Date;
  tokens: number;
  requests: number;
}

export interface UsageSeries {
  buckets: UsageBucket[];
  /** Daily buckets for 30/90 days; weekly (Monday-first weeks) for 12 months. */
  unit: "day" | "week";
  tokens: number;
  requests: number;
  /** Tokens over the same-length period just before this one. */
  previousTokens: number;
  /** Mean tokens per calendar day in the range (days with no use count). */
  dailyAverage: number;
  /** The single day with the most tokens, if any day had use. */
  busiest: { date: Date; tokens: number } | null;
}

export function localDateKey(date: Date): string {
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}

const RANGE_DAYS: Record<UsageRange, number> = { "30d": 30, "90d": 90, "12m": 364 };

const addDays = (date: Date, n: number) => {
  const d = new Date(date);
  d.setDate(d.getDate() + n);
  return d;
};

/**
 * Slice daily usage into the chart's buckets for one range ending today, plus
 * the range's totals and the matching previous period for a comparison.
 * Days missing from `days` count as zero.
 */
export function usageSeries(days: AiUsageDay[], range: UsageRange, now = new Date()): UsageSeries {
  const byDate = new Map(days.map((d) => [d.date, d]));
  const today = new Date(now);
  today.setHours(0, 0, 0, 0);
  const span = RANGE_DAYS[range];
  const unit = range === "12m" ? "week" : "day";

  // Weekly buckets end on the current week; start on that week's Monday so
  // every bar is a whole week except the current, partial one.
  let first = addDays(today, -(span - 1));
  if (unit === "week") {
    const offset = (first.getDay() + 6) % 7; // days since Monday
    first = addDays(first, -offset);
  }

  const buckets: UsageBucket[] = [];
  let tokens = 0;
  let requests = 0;
  let busiest: UsageSeries["busiest"] = null;
  let calendarDays = 0;
  for (let cursor = first; cursor <= today; cursor = addDays(cursor, 1)) {
    const day = byDate.get(localDateKey(cursor));
    const dayTokens = day?.totalTokens ?? 0;
    const dayRequests = day?.requests ?? 0;
    tokens += dayTokens;
    requests += dayRequests;
    calendarDays += 1;
    if (dayTokens > 0 && (!busiest || dayTokens > busiest.tokens)) busiest = { date: new Date(cursor), tokens: dayTokens };
    const last = buckets[buckets.length - 1];
    if (unit === "week" && last && (cursor.getDay() + 6) % 7 !== 0) {
      last.end = new Date(cursor);
      last.tokens += dayTokens;
      last.requests += dayRequests;
    } else {
      buckets.push({ start: new Date(cursor), end: new Date(cursor), tokens: dayTokens, requests: dayRequests });
    }
  }

  let previousTokens = 0;
  for (let cursor = addDays(first, -calendarDays); cursor < first; cursor = addDays(cursor, 1)) {
    previousTokens += byDate.get(localDateKey(cursor))?.totalTokens ?? 0;
  }

  return {
    buckets,
    unit,
    tokens,
    requests,
    previousTokens,
    dailyAverage: calendarDays ? tokens / calendarDays : 0,
    busiest,
  };
}

/** Round an axis maximum up to a clean 1, 2 or 5 step so ticks read well. */
export function niceCeiling(value: number): number {
  if (value <= 0) return 1;
  const magnitude = 10 ** Math.floor(Math.log10(value));
  const scaled = value / magnitude;
  const step = scaled <= 1 ? 1 : scaled <= 2 ? 2 : scaled <= 5 ? 5 : 10;
  return step * magnitude;
}
