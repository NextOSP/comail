import { afterEach, describe, expect, it } from "vitest";
import { dateLocale, setDateFormat, uses12HourClock } from "./dateLocale";

afterEach(() => {
  setDateFormat({ region: "", hourCycle: "auto" });
});

describe("dateLocale", () => {
  it("follows a region format with its own clock", () => {
    setDateFormat({ region: "de-DE" });
    expect(dateLocale()).toBe("de-DE");
    expect(uses12HourClock()).toBe(false);
    expect(new Date(2026, 11, 8, 14, 30).toLocaleDateString(dateLocale())).toBe("8.12.2026");
  });

  it("forces the hour cycle", () => {
    setDateFormat({ region: "en-US", hourCycle: "h23" });
    expect(uses12HourClock()).toBe(false);
    expect(new Date(2026, 11, 8, 14, 30).toLocaleTimeString(dateLocale(), { hour: "numeric", minute: "2-digit" })).toBe("14:30");
    setDateFormat({ region: "de-DE", hourCycle: "h12" });
    expect(uses12HourClock()).toBe(true);
  });

  it("reports whether anything changed", () => {
    expect(setDateFormat({ region: "fr-FR" })).toBe(true);
    expect(setDateFormat({ region: "fr-FR", hourCycle: null })).toBe(false);
  });
});
