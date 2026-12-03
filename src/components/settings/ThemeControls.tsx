import { useTranslation } from "react-i18next";
import type { Settings } from "../../ipc/types";
import { accentHex } from "../../lib/accent";
import { themeColors } from "../../lib/themeColors";
import { Icon } from "../ui/Icon";

type ThemeSetting = Settings["theme"];
type Look = "snow" | "carbon";

const tone = (look: Look, id: (typeof themeColors)[number]["id"]) => {
  const role = themeColors.find((c) => c.id === id)!;
  return look === "carbon" ? role.dark : role.light;
};

/** A tiny inbox drawn in one theme's colors: top bar, a selected row, two more. */
function MiniInbox({ look, accent }: { look: Look; accent: string }) {
  const surface = tone(look, "surface");
  const line = tone(look, "border");
  const text = tone(look, "text");
  const faint = tone(look, "faint");
  const selected = tone(look, "selected");
  const dot = accentHex(accent, look);
  return (
    <div className="absolute inset-0 flex flex-col gap-1.5 p-2" style={{ background: tone(look, "base") }}>
      <div className="flex items-center gap-1">
        <span className="h-1.5 w-6 rounded-full" style={{ background: text, opacity: 0.8 }} />
        <span className="ml-auto h-1.5 w-3 rounded-full" style={{ background: dot }} />
      </div>
      <div className="flex flex-1 flex-col overflow-hidden rounded-[5px] border" style={{ background: surface, borderColor: line }}>
        {[0, 1, 2].map((i) => (
          <div
            key={i}
            className="flex flex-1 items-center gap-1 px-1.5"
            style={{ background: i === 0 ? selected : undefined, borderTop: i ? `1px solid ${line}` : undefined }}
          >
            <span className="size-1.5 shrink-0 rounded-full" style={{ background: i < 2 ? dot : "transparent" }} />
            <span className="h-1 w-5 rounded-full" style={{ background: text, opacity: i < 2 ? 0.75 : 0.45 }} />
            <span className="h-1 flex-1 rounded-full" style={{ background: faint, opacity: 0.45 }} />
          </div>
        ))}
      </div>
    </div>
  );
}

/** Light / Dark / System as picture cards, so the choice is seen, not read. */
export function ThemeModePicker({
  value,
  accent,
  onChange,
}: {
  value: ThemeSetting;
  accent: string;
  onChange: (theme: ThemeSetting) => void;
}) {
  const { t } = useTranslation();
  const options: { value: ThemeSetting; label: string }[] = [
    { value: "snow", label: t("settings:theme.light") },
    { value: "carbon", label: t("settings:theme.dark") },
    { value: "system", label: t("settings:theme.system") },
  ];
  return (
    <div className="grid grid-cols-3 gap-3" role="radiogroup" aria-label={t("settings:theme.mode")}>
      {options.map((o) => {
        const selected = o.value === value;
        return (
          <button
            key={o.value}
            type="button"
            role="radio"
            aria-checked={selected}
            onClick={() => onChange(o.value)}
            className="group flex flex-col gap-2 rounded-card text-left focus-visible:outline-none"
          >
            <span
              className={`relative block aspect-[16/10] w-full overflow-hidden rounded-card border transition-[border-color,box-shadow] duration-150 group-focus-visible:ring-2 group-focus-visible:ring-accent ${
                selected
                  ? "border-accent ring-1 ring-accent"
                  : "border-hairline group-hover:border-hairline-strong"
              }`}
            >
              {o.value === "system" ? (
                <>
                  <MiniInbox look="snow" accent={accent} />
                  <span className="absolute inset-0" style={{ clipPath: "polygon(55% 0, 100% 0, 100% 100%, 45% 100%)" }}>
                    <MiniInbox look="carbon" accent={accent} />
                  </span>
                </>
              ) : (
                <MiniInbox look={o.value} accent={accent} />
              )}
            </span>
            <span className="flex items-center gap-1.5 px-0.5 text-sm">
              <span
                className={`flex size-3.5 shrink-0 items-center justify-center rounded-full border ${
                  selected ? "border-accent bg-accent" : "border-hairline-strong"
                }`}
                aria-hidden
              >
                {selected && <Icon name="check" size={9} className="text-on-accent" />}
              </span>
              <span className={selected ? "font-medium text-ink" : "text-ink-muted"}>{o.label}</span>
            </span>
          </button>
        );
      })}
    </div>
  );
}

/** Zoom as one row of steps with a live "Aa" that grows across them. */
export function ZoomSteps({
  value,
  levels,
  format,
  onChange,
}: {
  value: number;
  levels: readonly number[];
  format: (level: number) => string;
  onChange: (level: number) => void;
}) {
  const { t } = useTranslation();
  const index = levels.indexOf(value);
  const step = (delta: number) => {
    const next = levels[index + delta];
    if (next != null) onChange(next);
  };
  const stepBtn =
    "flex size-7 shrink-0 items-center justify-center rounded-control text-ink-muted transition-colors hover:bg-bg2 hover:text-ink disabled:pointer-events-none disabled:opacity-35";
  return (
    <div className="flex items-center gap-1">
      <button type="button" className={stepBtn} disabled={index <= 0} onClick={() => step(-1)} aria-label={t("settings:zoom.smaller")}>
        <span className="text-xs font-medium" aria-hidden>A</span>
      </button>
      <div className="flex rounded-control border border-hairline bg-bg0 p-0.5" role="radiogroup" aria-label={t("settings:zoom.label")}>
        {levels.map((level) => {
          const selected = level === value;
          return (
            <button
              key={level}
              type="button"
              role="radio"
              aria-checked={selected}
              onClick={() => onChange(level)}
              className={`min-w-12 rounded-md px-2 py-1 text-xs tabular-nums transition-colors duration-100 ${
                selected ? "bg-bg1 font-medium text-ink shadow-sm" : "text-ink-faint hover:text-ink-muted"
              }`}
            >
              {format(level)}
            </button>
          );
        })}
      </div>
      <button type="button" className={stepBtn} disabled={index >= levels.length - 1} onClick={() => step(1)} aria-label={t("settings:zoom.bigger")}>
        <span className="text-base font-medium" aria-hidden>A</span>
      </button>
    </div>
  );
}
