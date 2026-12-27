import i18n from "../i18n";
import type { Opens } from "../ipc/types";
import { dateLocale } from "./dateLocale";

/** The time alone today, else with its date. */
function when(at: number, now: number): string {
  const [day, today] = [new Date(at), new Date(now)];
  const time = { hour: "2-digit", minute: "2-digit" } as const;
  if (day.toDateString() === today.toDateString()) return day.toLocaleTimeString(dateLocale(), time);
  const year = day.getFullYear() === today.getFullYear() ? {} : ({ year: "numeric" } as const);
  return day.toLocaleString(dateLocale(), { day: "numeric", month: "short", ...year, ...time });
}

/** The line under a tracked message and its tooltip. Null: it wasn't tracked. */
export function opensLine(opens: Opens | null | undefined, now = Date.now()): { text: string; title: string } | null {
  if (!opens) return null;
  if (opens.first == null || opens.last == null) {
    return { text: i18n.t("server:opens.notYet"), title: i18n.t("server:opens.limits.blocked") };
  }
  const text = i18n.t("server:opens.probably", { when: when(opens.first, now) });
  const last = i18n.t("server:opens.last", { when: when(opens.last, now), times: opens.count });
  return { text, title: `${opens.count > 1 ? `${last}\n` : ""}${i18n.t("server:opens.limits.ahead")}` };
}
