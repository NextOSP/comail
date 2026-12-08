/** "Set aside" (#212) is a snooze with no time to come back, stored as a wake
 *  time in the year 3000. Matches ASIDE_AT in the core's snoozes repo. */
export const ASIDE_AT = 32_503_680_000_000;

export function isSetAside(snoozedUntil: number | null | undefined): boolean {
  return snoozedUntil != null && snoozedUntil >= ASIDE_AT;
}
