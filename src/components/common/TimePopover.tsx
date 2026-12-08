import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { CalendarDays, Info } from "lucide-react";
import { useBetaUi } from "../../lib/betaUi";
import { parseNaturalTime, snoozePresets } from "../../lib/snooze";
import { Button as KitButton } from "../kit/button/button";
import { Calendar } from "../kit/calendar/calendar";
import { Input as KitInput } from "../kit/input/input";
import { TimePicker } from "../kit/time-picker/time-picker";
import { Modal } from "../ui/Modal";
import s from "./overlays.module.css";
import { dateLocale, uses12HourClock } from "../../lib/dateLocale";

/**
 * Shared time picker for Snooze (H) and Send later (Cmd+Shift+L):
 * a free-text natural-language input plus preset buttons.
 */
export function TimePopover({
  title,
  verb,
  note,
  extra,
  onPick,
  onClose,
}: {
  title: string;
  verb: string;
  /** A caveat under the choices, e.g. that Send later needs the app open. */
  note?: string;
  /** Options under the choices, e.g. Send later's "Don't schedule yet". */
  extra?: React.ReactNode;
  onPick: (at: number, label: string) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const beta = useBetaUi();
  const [input, setInput] = useState("");
  const inputRef = useRef<HTMLInputElement>(null);
  const presets = useMemo(() => snoozePresets(), []);
  const parsed = useMemo(() => parseNaturalTime(input), [input]);

  useEffect(() => {
    inputRef.current?.focus();
  }, []);

  const onInputKey = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Enter" && parsed) {
      e.preventDefault();
      onPick(parsed.at, parsed.label);
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onClose();
    }
  };

  if (beta) {
    return (
      <Modal onClose={onClose} width={380} className={s.picker}>
        <KitInput
          ref={inputRef}
          label={title}
          value={input}
          onChange={(e) => setInput(e.target.value)}
          onKeyDown={onInputKey}
          placeholder={t("common:timePopover.placeholder")}
          spellCheck={false}
        />
        <div className={s.parseHint} data-ok={(input.trim() && parsed) || undefined}>
          {input.trim() &&
            (parsed ? `↵ ${verb} ${parsed.label}` : t("common:timePopover.keepTyping"))}
        </div>
        <div className={s.stack}>
          {presets.map((p) => (
            <button key={p.name} type="button" className={s.item} onClick={() => onPick(p.at, p.label)}>
              <span className={s.itemLabel}>{p.name}</span>
              <span className={s.itemMeta}>{p.label}</span>
            </button>
          ))}
        </div>
        <CustomTime verb={verb} onPick={onPick} />
        {extra}
        {note && (
          <p className={s.timeNote} role="note">
            <Info size={14} strokeWidth={1.75} aria-hidden="true" />
            <span>{note}</span>
          </p>
        )}
      </Modal>
    );
  }

  return (
    <Modal onClose={onClose} width={380} className="p-3">
      <div className="px-1 pb-2 text-sm font-semibold tracking-wide text-ink-faint uppercase">
        {title}
      </div>
      <input
        ref={inputRef}
        value={input}
        onChange={(e) => setInput(e.target.value)}
        onKeyDown={onInputKey}
        placeholder={t("common:timePopover.placeholder")}
        className="w-full rounded-control border border-hairline bg-bg0 px-3 py-2 text-md text-ink outline-none placeholder:text-ink-faint focus:border-accent/60"
      />
      <div className="min-h-[26px] px-1 pt-1.5 text-sm">
        {input.trim() &&
          (parsed ? (
            <span className="text-accent">
              ↵ {verb} {parsed.label}
            </span>
          ) : (
            <span className="text-ink-faint">{t("common:timePopover.keepTyping")}</span>
          ))}
      </div>
      <div className="mt-1 flex flex-col gap-0.5">
        {presets.map((p) => (
          <button
            key={p.name}
            className="flex items-center justify-between rounded-control px-3 py-1.5 text-left text-base text-ink hover:bg-bg2"
            onClick={() => onPick(p.at, p.label)}
          >
            <span>{p.name}</span>
            <span className="text-sm text-ink-faint">{p.label}</span>
          </button>
        ))}
      </div>
      {extra}
      {note && (
        <p role="note" className="mt-2 border-t border-hairline px-1 pt-2 text-xs leading-relaxed text-ink-faint">
          {note}
        </p>
      )}
    </Modal>
  );
}

const DAY = 86_400_000;
const midnight = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate());

/** Same wording as the parsed and preset labels ("Tomorrow, 9:00 AM"). */
function formatPick(d: Date, t: (key: string, opts?: Record<string, string>) => string) {
  const time = d.toLocaleTimeString(dateLocale(), { hour: "numeric", minute: "2-digit" });
  const days = Math.round((midnight(d).getTime() - midnight(new Date()).getTime()) / DAY);
  if (days === 0) return t("common:snoozeFmt.today", { time });
  if (days === 1) return t("common:snoozeFmt.tomorrow", { time });
  const date = d.toLocaleDateString(dateLocale(), { weekday: "short", month: "short", day: "numeric" });
  return t("common:snoozeFmt.dateAt", { date, time });
}

/** BETA: an exact date and time from the kit's calendar and time picker. */
function CustomTime({ verb, onPick }: { verb: string; onPick: (at: number, label: string) => void }) {
  const { t, i18n } = useTranslation();
  const [open, setOpen] = useState(false);
  const [day, setDay] = useState(() => new Date(Date.now() + DAY));
  const [time, setTime] = useState("09:00");
  const today = useMemo(() => midnight(new Date()), []);
  // The clock the date format uses (#217): 24-hour in Germany, or as set.
  const hour12 = useMemo(() => uses12HourClock(), [i18n.language]); // eslint-disable-line react-hooks/exhaustive-deps

  const [h, m] = time.split(":").map(Number);
  const at = new Date(day.getFullYear(), day.getMonth(), day.getDate(), h || 0, m || 0);
  const label = formatPick(at, t);
  const future = at.getTime() > Date.now();

  if (!open) {
    return (
      <button type="button" className={s.item} onClick={() => setOpen(true)}>
        <span className={s.itemIcon}>
          <CalendarDays size={15} strokeWidth={1.75} aria-hidden="true" />
        </span>
        <span className={s.itemLabel}>{t("common:timePopover.custom")}</span>
      </button>
    );
  }

  return (
    <div
      className={s.custom}
      onKeyDown={(e) => {
        // The calendar and time list own their keys (arrows, Enter, Home…):
        // keep them from the global shortcuts behind the dialog. Esc in the
        // open time list closes just that list; otherwise Esc closes the dialog.
        if (e.key === "Escape") {
          if ((e.target as HTMLElement).closest('[aria-expanded="true"], [role="listbox"]')) e.stopPropagation();
        } else if (!e.metaKey && !e.ctrlKey) {
          e.stopPropagation();
        }
      }}
    >
      <div className={s.customFoot}>
        <TimePicker
          label={t("common:timePopover.time")}
          value={time}
          onChange={setTime}
          format={hour12 ? "12h" : "24h"}
        />
        <KitButton variant="primary" disabled={!future} onClick={() => onPick(at.getTime(), label)}>
          {verb}
        </KitButton>
      </div>
      <Calendar value={day} onChange={setDay} minDate={today} locale={dateLocale()} />
      <div className={s.pickNote} data-ok={future || undefined}>
        {label}
      </div>
    </div>
  );
}
