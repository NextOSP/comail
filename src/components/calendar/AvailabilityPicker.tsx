import { useQuery } from "@tanstack/react-query";
import { useMemo, useState, type KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";
import {
  availabilityDays,
  computeFreeSlots,
  DEFAULT_SLOT_OPTIONS,
  formatSlotsHtml,
  groupSlotsByDay,
  type Slot,
} from "../../lib/availability";
import { useBetaUi } from "../../lib/betaUi";
import { startOfDayMs } from "../../lib/calendarGrid";
import { availabilityEventsQuery } from "../../queries/availability";
import { Dialog, DialogContent } from "../kit/dialog/dialog";
import { Select as KitSelect } from "../kit/select/select";
import { Button } from "../ui/Button";
import bs from "./calendar-beta.module.css";
import { CalendarEventsStatus } from "./CalendarEventsStatus";
import { useNow } from "./useNow";
import { dateLocale } from "../../lib/dateLocale";

function slotKey(s: Slot): string {
  return `${s.start}`;
}

/** Share-availability overlay (Cmd+Shift+S in a draft): suggests free slots
 *  from the local calendar; the picked ones are inserted into the email as
 *  formatted HTML. */
export function AvailabilityPicker({
  onInsert,
  onClose,
}: {
  onInsert: (html: string) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [durationMin, setDurationMin] = useState(30);
  const [days, setDays] = useState(5);
  const beta = useBetaUi();

  const now = useNow();
  const dates = useMemo(
    () => availabilityDays({ now, days, skipWeekends: DEFAULT_SLOT_OPTIONS.skipWeekends }),
    [now, days],
  );
  const query = useQuery(availabilityEventsQuery({
    startMs: dates[0],
    endMs: startOfDayMs(dates[dates.length - 1], 1),
  }));
  const events = query.isSuccess && !query.isPlaceholderData && query.fetchStatus === "idle"
    ? query.data : undefined;
  const slots = useMemo(() => events
    ? computeFreeSlots(events, { ...DEFAULT_SLOT_OPTIONS, now, days, durationMin })
    : [], [events, now, days, durationMin]);

  const [deselected, setDeselected] = useState<Set<string>>(new Set());
  const chosen = slots.filter((s) => !deselected.has(slotKey(s)));

  const toggle = (s: Slot) => {
    setDeselected((prev) => {
      const next = new Set(prev);
      const k = slotKey(s);
      if (next.has(k)) next.delete(k);
      else next.add(k);
      return next;
    });
  };

  const byDay = useMemo(() => [...groupSlotsByDay(slots)], [slots]);

  const insert = () => {
    if (chosen.length === 0) return;
    onInsert(formatSlotsHtml(chosen, dateLocale(), t("calendar:availability.leadIn")));
    onClose();
  };

  const fmtTime = (ms: number) =>
    new Date(ms).toLocaleTimeString(dateLocale(), { hour: "numeric", minute: "2-digit" });

  if (beta) {
    const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
      if (e.key === "Escape") {
        // Own the Esc so the global esc-stack doesn't also close the draft.
        e.stopPropagation();
        const target = e.target instanceof Element ? e.target : null;
        if (!target?.closest('[aria-expanded="true"], [role="listbox"], [role="option"]')) onClose();
      } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
        e.preventDefault();
        insert();
      }
    };
    return (
      <Dialog open onOpenChange={(o) => !o && onClose()}>
        <DialogContent
          title={t("calendar:availability.title")}
          description={t("calendar:availability.hint")}
          data-testid="availability-picker"
          style={{ width: "min(calc(100vw - 32px), 480px)" }}
          onEscapeKeyDown={(e) => e.preventDefault()}
          onKeyDown={onKeyDown}
        >
          <div className={bs.avail}>
            <div className={bs.availControls}>
              <KitSelect
                label={t("calendar:create.duration")}
                value={String(durationMin)}
                onValueChange={(v) => setDurationMin(Number(v))}
                options={[15, 30, 45, 60].map((m) => ({
                  value: String(m),
                  label: t("calendar:availability.minutes", { count: m }),
                }))}
              />
              <KitSelect
                label={t("calendar:availability.days")}
                value={String(days)}
                onValueChange={(v) => setDays(Number(v))}
                options={[3, 5, 7, 10].map((d) => ({
                  value: String(d),
                  label: t("calendar:availability.daysOption", { count: d }),
                }))}
              />
            </div>
            <div className={bs.availList}>
              {!events ? <CalendarEventsStatus query={query} /> : byDay.length === 0 ? (
                <p className={bs.drawerEmpty}>{t("calendar:availability.none")}</p>
              ) : (
                byDay.map(([day, list]) => (
                  <section key={day} className={bs.availDay}>
                    <h3 className={bs.availDayHead}>
                      {new Date(day).toLocaleDateString(dateLocale(), {
                        weekday: "long",
                        month: "short",
                        day: "numeric",
                      })}
                    </h3>
                    <div className={bs.slots}>
                      {list.map((s) => (
                        <button
                          key={slotKey(s)}
                          type="button"
                          className={bs.slot}
                          aria-pressed={!deselected.has(slotKey(s))}
                          onClick={() => toggle(s)}
                        >
                          {fmtTime(s.start)} – {fmtTime(s.end)}
                        </button>
                      ))}
                    </div>
                  </section>
                ))
              )}
            </div>
            <footer className={bs.availFoot}>
              <Button variant="ghost" onClick={onClose}>
                {t("common:action.cancel")}
              </Button>
              <Button variant="primary" disabled={chosen.length === 0} onClick={insert}>
                {t("calendar:availability.insert", { count: chosen.length })}
              </Button>
            </footer>
          </div>
        </DialogContent>
      </Dialog>
    );
  }

  return (
    <div
      className="co-overlay flex items-start justify-center pt-[14vh]"
      onMouseDown={onClose}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          onClose();
        } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
          e.preventDefault();
          insert();
        }
      }}
    >
      <div
        data-testid="availability-picker"
        className="co-fade-in w-[480px] rounded-xl border border-hairline bg-bg1 p-4"
        style={{ boxShadow: "var(--elev-2)" }}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <header className="mb-3 flex items-center justify-between">
          <h2 className="text-[14px] font-semibold text-ink">
            {t("calendar:availability.title")}
          </h2>
          <div className="flex items-center gap-2 text-[12px]">
            <select
              className="rounded-md border border-hairline bg-bg0 px-1.5 py-1 text-ink"
              value={durationMin}
              onChange={(e) => setDurationMin(Number(e.target.value))}
              aria-label={t("calendar:create.duration")}
            >
              {[15, 30, 45, 60].map((m) => (
                <option key={m} value={m}>
                  {m}m
                </option>
              ))}
            </select>
            <select
              className="rounded-md border border-hairline bg-bg0 px-1.5 py-1 text-ink"
              value={days}
              onChange={(e) => setDays(Number(e.target.value))}
              aria-label={t("calendar:availability.days")}
            >
              {[3, 5, 7, 10].map((d) => (
                <option key={d} value={d}>
                  {t("calendar:availability.daysOption", { count: d })}
                </option>
              ))}
            </select>
          </div>
        </header>

        <p className="mb-2 text-[11.5px] text-ink-faint">{t("calendar:availability.hint")}</p>

        <div className="max-h-[46vh] overflow-y-auto">
          {!events ? <CalendarEventsStatus query={query} /> : byDay.length === 0 ? (
            <p className="py-6 text-center text-[12.5px] text-ink-faint">
              {t("calendar:availability.none")}
            </p>
          ) : (
            byDay.map(([day, list]) => (
              <section key={day} className="mb-2.5">
                <h3 className="mb-1 text-[11.5px] font-semibold tracking-[0.12em] text-ink-faint uppercase">
                  {new Date(day).toLocaleDateString(dateLocale(), {
                    weekday: "long",
                    month: "short",
                    day: "numeric",
                  })}
                </h3>
                <div className="flex flex-wrap gap-1.5">
                  {list.map((s) => {
                    const off = deselected.has(slotKey(s));
                    return (
                      <button
                        key={slotKey(s)}
                        type="button"
                        aria-pressed={!off}
                        className={`rounded-md border px-2.5 py-1 text-[12px] tabular-nums transition-colors ${
                          off
                            ? "border-hairline text-ink-faint line-through opacity-60"
                            : "border-accent/50 bg-accent/10 text-accent"
                        }`}
                        onClick={() => toggle(s)}
                      >
                        {fmtTime(s.start)} – {fmtTime(s.end)}
                      </button>
                    );
                  })}
                </div>
              </section>
            ))
          )}
        </div>

        <footer className="mt-3 flex items-center justify-end gap-2">
          <button
            type="button"
            className="rounded-md px-3 py-1.5 text-[12.5px] text-ink-muted hover:bg-bg2 hover:text-ink"
            onClick={onClose}
          >
            {t("common:action.cancel")}
          </button>
          <button
            type="button"
            disabled={chosen.length === 0}
            className="rounded-md bg-accent px-3.5 py-1.5 text-[12.5px] font-semibold text-white hover:opacity-90 disabled:opacity-50"
            onClick={insert}
          >
            {t("calendar:availability.insert", { count: chosen.length })}
          </button>
        </footer>
      </div>
    </div>
  );
}
