import { describe, expect, it } from "vitest";
import { createFormat, dateDay, DAY } from "../components/kit/blocks/week-calendar/calendar-time";

type Messages = { [key: string]: string | Messages };
const catalogs = import.meta.glob<Messages>("./locales/*/{calendar,common,settings}.json", {
  eager: true,
  import: "default",
});

function messages(catalog: Messages, prefix = ""): Map<string, string> {
  const result = new Map<string, string>();
  for (const [key, value] of Object.entries(catalog)) {
    const path = prefix + key;
    if (typeof value === "string") result.set(path, value);
    else for (const [name, text] of messages(value, path + ".")) result.set(name, text);
  }
  return result;
}

const parameters = (text: string) => text.match(/\{\{\w+\}\}/g)?.sort() ?? [];
const languages = Object.keys(catalogs)
  .filter((path) => path.endsWith("/calendar.json"))
  .map((path) => path.split("/")[2]);

describe.each(languages)("calendar labels in %s", (lang) => {
  it("provides the calendar copy and its interpolation values", () => {
    const source = messages(catalogs["./locales/en/calendar.json"]);
    const translated = messages(catalogs[`./locales/${lang}/calendar.json`]);
    const needsSingular = new Intl.PluralRules(lang).select(1) === "one";
    for (const [key, value] of source) {
      if (!needsSingular && key.endsWith("_one")) continue;
      const label = translated.get(key);
      expect(label?.trim(), key).toBeTruthy();
      expect(parameters(label ?? ""), key).toEqual(parameters(value));
    }
  });

  it("provides the shared search, sidebar and split controls", () => {
    const common = messages(catalogs[`./locales/${lang}/common.json`]);
    const settings = messages(catalogs[`./locales/${lang}/settings.json`]);
    for (const key of ["action.clearSearch", "sidebar.pin", "sidebar.unpin"]) {
      expect(common.get(key)?.trim(), key).toBeTruthy();
    }
    for (const key of ["splits.countAllLabel", "splits.countAllHint"]) {
      expect(settings.get(key)?.trim(), key).toBeTruthy();
    }
  });
});

it("reads the event's time range and duration in the calendar language", () => {
  const day = dateDay(2026, 11, 30) * DAY;
  const format = createFormat("zh");
  expect(format.spoken(day + 540, day + 600)).not.toContain(" to ");
  expect(format.length(75)).toContain("小时");
  expect(format.length(75)).toContain("分钟");
});
