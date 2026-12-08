import i18n from "../i18n";

/**
 * The locale dates and times are written in (#217). By default the app's
 * language, as before; Settings > Appearance can pick a region format (German
 * dates with an English interface) and force a 12- or 24-hour clock.
 */
export type HourCycle = "auto" | "h12" | "h23";

/** Region formats offered in Settings, beside "Same as language". */
export const REGION_FORMATS = [
  "en-US",
  "en-GB",
  "en-AU",
  "en-CA",
  "de-DE",
  "de-AT",
  "de-CH",
  "fr-FR",
  "fr-CH",
  "es-ES",
  "it-IT",
  "nl-NL",
  "pt-BR",
  "pt-PT",
  "sv-SE",
  "da-DK",
  "nb-NO",
  "fi-FI",
  "pl-PL",
  "cs-CZ",
  "tr-TR",
  "vi-VN",
  "zh-CN",
  "ja-JP",
  "ko-KR",
] as const;

let region = "";
let cycle: HourCycle = "auto";
const valid = new Map<string, string>();

/** Apply the settings. Returns whether anything changed. */
export function setDateFormat(next: { region?: string | null; hourCycle?: string | null }): boolean {
  const r = (next.region ?? "").trim();
  const c: HourCycle = next.hourCycle === "h12" || next.hourCycle === "h23" ? next.hourCycle : "auto";
  if (r === region && c === cycle) return false;
  region = r;
  cycle = c;
  return true;
}

/** The hour cycle the user forced, or "auto". */
export function hourCycle(): HourCycle {
  return cycle;
}

/** BCP 47 tag for Intl and toLocale*String: the region format (or the app's
 *  language) with the chosen hour cycle. */
export function dateLocale(): string {
  const base = region || i18n.language || "en";
  const tag = cycle === "auto" ? base : `${base}-u-hc-${cycle}`;
  let out = valid.get(tag);
  if (out == null) {
    try {
      out = new Intl.DateTimeFormat(tag).resolvedOptions().locale ? tag : base;
    } catch {
      out = base;
    }
    valid.set(tag, out);
  }
  return out;
}

/** Whether times read with AM/PM in the current format. */
export function uses12HourClock(): boolean {
  // `hourCycle` is resolved by every engine Comail runs on, but older TS
  // lib typings leave it out.
  const hc = (new Intl.DateTimeFormat(dateLocale(), { hour: "numeric" }).resolvedOptions() as { hourCycle?: string })
    .hourCycle;
  return hc === "h11" || hc === "h12";
}
