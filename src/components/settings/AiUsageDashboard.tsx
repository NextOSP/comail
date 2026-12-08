import { useMemo, useState, type KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";
import { niceCeiling, usageSeries, type UsageBucket, type UsageRange } from "../../lib/aiUsageSeries";
import { useAiUsage } from "../../queries/hooks";
import { Segmented, SettingsGroup } from "./panelKit";
import { dateLocale } from "../../lib/dateLocale";

const CHART_HEIGHT = 140;

/**
 * AI token use for one range (30 days, 90 days, 12 months): a headline total
 * compared with the period before, three supporting figures, and a column
 * chart (daily, or weekly for a year) with a tooltip per column. The range
 * control scopes every number below it.
 */
export function AiUsageDashboard() {
  const { t, i18n } = useTranslation();
  const { data: usage } = useAiUsage();
  const [range, setRange] = useState<UsageRange>("30d");
  const series = useMemo(() => usageSeries(usage?.days ?? [], range), [usage?.days, range]);
  const [active, setActive] = useState<number | null>(null);

  const lang = i18n.language;
  const compact = (n: number) =>
    new Intl.NumberFormat(lang, { notation: n >= 10_000 ? "compact" : "standard", maximumFractionDigits: 1 }).format(n);
  const full = (n: number) => Math.round(n).toLocaleString(lang);
  const shortDate = (d: Date) => d.toLocaleDateString(dateLocale(), { month: "short", day: "numeric" });
  const periodName = t(`settings:ai.usage.period.${range}`);

  const change = (() => {
    if (series.previousTokens === 0) {
      return series.tokens === 0 ? null : t("settings:ai.usage.changeNew", { period: periodName });
    }
    const ratio = series.tokens / series.previousTokens;
    // Past 10x a percentage stops meaning much ("+6090%"): say the multiple.
    if (ratio >= 10) return t("settings:ai.usage.changeTimes", { times: Math.round(ratio), period: periodName });
    const pct = Math.round((ratio - 1) * 100);
    if (pct === 0) return t("settings:ai.usage.changeSame", { period: periodName });
    return t(pct > 0 ? "settings:ai.usage.changeUp" : "settings:ai.usage.changeDown", {
      pct: Math.abs(pct),
      period: periodName,
    });
  })();

  const max = niceCeiling(Math.max(0, ...series.buckets.map((b) => b.tokens)));
  const ticks = [max, max / 2, 0];
  const n = series.buckets.length;
  const radius = n > 60 ? 2 : 4;
  const bucketLabel = (b: UsageBucket) =>
    series.unit === "week"
      ? t("settings:ai.usage.weekOf", { date: shortDate(b.start) })
      : b.start.toLocaleDateString(dateLocale(), { weekday: "short", month: "short", day: "numeric" });
  // A few evenly spaced dates under the axis: first, middle and last bucket.
  const xLabels = n > 0 ? [0, Math.floor((n - 1) / 2), n - 1] : [];

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    e.preventDefault();
    const from = active ?? n - 1;
    setActive(Math.max(0, Math.min(n - 1, from + (e.key === "ArrowLeft" ? -1 : 1))));
  };

  const stat = (label: string, value: string, sub?: string | null, title?: string) => (
    <div className="min-w-0 px-4 py-3" title={title}>
      <div className="truncate text-xs text-ink-faint">{label}</div>
      <div className="mt-1 truncate text-lg font-medium tabular-nums text-ink">{value}</div>
      {sub && <div className="mt-0.5 truncate text-xs text-ink-faint">{sub}</div>}
    </div>
  );

  const hovered = active != null ? series.buckets[active] : null;

  return (
    <SettingsGroup
      title={t("settings:ai.usage.section")}
      description={`${t("settings:ai.usage.allTime", {
        tokens: compact(usage?.totalTokens ?? 0),
        count: usage?.totalRequests ?? 0,
      })} ${t("settings:ai.usage.intro")}`}
      actions={
        <Segmented<UsageRange>
          value={range}
          onChange={(r) => {
            setRange(r);
            setActive(null);
          }}
          options={[
            { value: "30d", label: t("settings:ai.usage.range.30d") },
            { value: "90d", label: t("settings:ai.usage.range.90d") },
            { value: "12m", label: t("settings:ai.usage.range.12m") },
          ]}
        />
      }
      flush
    >
      <div className="grid grid-cols-[1.4fr_1fr_1fr_1fr] divide-x divide-hairline border-b border-hairline">
        <div className="min-w-0 px-4 py-3" title={full(series.tokens)}>
          <div className="truncate text-xs text-ink-faint">{t("settings:ai.usage.tokens")}</div>
          <div className="mt-1 truncate text-2xl font-medium tracking-tight tabular-nums text-ink">
            {compact(series.tokens)}
          </div>
          {change && <div className="mt-0.5 text-xs text-ink-muted">{change}</div>}
        </div>
        {stat(t("settings:ai.usage.requestsLabel"), full(series.requests))}
        {stat(t("settings:ai.usage.dailyAverage"), compact(Math.round(series.dailyAverage)), null, full(series.dailyAverage))}
        {stat(
          t("settings:ai.usage.busiestDay"),
          series.busiest ? compact(series.busiest.tokens) : "–",
          series.busiest ? shortDate(series.busiest.date) : null,
        )}
      </div>

      <div className="px-4 pt-10 pb-3">
        {series.tokens === 0 ? (
          <div
            className="flex items-center justify-center text-sm text-ink-faint"
            style={{ height: CHART_HEIGHT + 20 }}
          >
            {t("settings:ai.usage.empty")}
          </div>
        ) : (
          <div className="flex gap-2">
            {/* Y axis: three clean ticks, compact once they reach 10K. */}
            <div className="relative shrink-0 text-right text-2xs tabular-nums text-ink-faint" style={{ height: CHART_HEIGHT, width: 34 }}>
              {ticks.map((v, i) => (
                <span key={i} className="absolute right-0 -translate-y-1/2 leading-none" style={{ top: `${(1 - v / max) * 100}%` }}>
                  {compact(v)}
                </span>
              ))}
            </div>
            <div className="min-w-0 flex-1">
              <div
                className="relative outline-none focus-visible:ring-2 focus-visible:ring-accent/50 rounded-[4px]"
                style={{ height: CHART_HEIGHT }}
                role="group"
                aria-label={t(series.unit === "week" ? "settings:ai.usage.chartWeekly" : "settings:ai.usage.chartDaily")}
                tabIndex={0}
                onKeyDown={onKeyDown}
                onBlur={() => setActive(null)}
                onMouseLeave={() => setActive(null)}
              >
                {ticks.map((v, i) => (
                  <span
                    key={i}
                    className="pointer-events-none absolute inset-x-0 h-px bg-hairline"
                    style={{ top: `${(1 - v / max) * 100}%` }}
                    aria-hidden
                  />
                ))}
                <div className="absolute inset-0 flex items-end gap-[2px]">
                  {series.buckets.map((b, i) => (
                    <div
                      key={b.start.getTime()}
                      className="flex h-full min-w-0 flex-1 items-end justify-center"
                      onMouseEnter={() => setActive(i)}
                    >
                      {b.tokens > 0 && (
                        <span
                          className="block w-full max-w-6 transition-opacity duration-100"
                          style={{
                            height: `${Math.max(2, (b.tokens / max) * 100)}%`,
                            background: "var(--accent)",
                            borderRadius: `${radius}px ${radius}px 0 0`,
                            opacity: active == null || active === i ? 1 : 0.45,
                          }}
                        />
                      )}
                    </div>
                  ))}
                </div>
                {hovered && active != null && (
                  <div
                    className="pointer-events-none absolute z-10 rounded-control border border-hairline bg-bg1 px-2.5 py-1.5 whitespace-nowrap shadow-md"
                    style={{
                      left: `${((active + 0.5) / n) * 100}%`,
                      // Just above the hovered bar's tip, so it never covers
                      // the figures above the chart.
                      top: `${(1 - Math.min(hovered.tokens, max) / max) * 100}%`,
                      transform: `translate(${active < n * 0.2 ? "-10%" : active > n * 0.8 ? "-90%" : "-50%"}, calc(-100% - 6px))`,
                    }}
                    role="status"
                  >
                    <div className="text-sm font-medium tabular-nums text-ink">
                      {t("settings:ai.usage.tooltipTokens", { tokens: full(hovered.tokens) })}
                    </div>
                    <div className="text-xs text-ink-faint">
                      {bucketLabel(hovered)} · {t("settings:ai.usage.requests", { count: hovered.requests })}
                    </div>
                  </div>
                )}
              </div>
              <div className="relative mt-1.5 h-4 text-2xs text-ink-faint">
                {xLabels.map((i, k) => (
                  <span
                    key={i}
                    className="absolute top-0 whitespace-nowrap"
                    style={{
                      left: `${((i + 0.5) / n) * 100}%`,
                      transform: k === 0 ? "translateX(-25%)" : k === xLabels.length - 1 ? "translateX(-75%)" : "translateX(-50%)",
                    }}
                  >
                    {series.unit === "week"
                      ? series.buckets[i].start.toLocaleDateString(dateLocale(), { month: "short", year: "numeric" })
                      : shortDate(series.buckets[i].start)}
                  </span>
                ))}
              </div>
            </div>
          </div>
        )}
        {/* The same numbers as a table, for screen readers. */}
        <table className="sr-only">
          <caption>{t(series.unit === "week" ? "settings:ai.usage.chartWeekly" : "settings:ai.usage.chartDaily")}</caption>
          <tbody>
            {series.buckets
              .filter((b) => b.tokens > 0)
              .map((b) => (
                <tr key={b.start.getTime()}>
                  <th scope="row">{bucketLabel(b)}</th>
                  <td>{full(b.tokens)}</td>
                  <td>{t("settings:ai.usage.requests", { count: b.requests })}</td>
                </tr>
              ))}
          </tbody>
        </table>
      </div>
    </SettingsGroup>
  );
}
