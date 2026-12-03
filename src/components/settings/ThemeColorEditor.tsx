import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { parseThemePalette, themeColorHex, themeColors, themePaletteCss, type ThemeMode, type ThemePalette } from "../../lib/themeColors";
import { Icon } from "../ui/Icon";
import { Button, SettingsGroup } from "./panelKit";

// App appearance is stored on this device, separately from synced mail.
const KEY = "comail.customColors";
const activeMode = (): ThemeMode => document.documentElement.dataset.theme === "carbon" ? "carbon" : "snow";
function read(): ThemePalette {
  try { return parseThemePalette(localStorage.getItem(KEY)); }
  catch { return parseThemePalette(null); }
}

function apply(palette: ThemePalette) {
  let style = document.getElementById("comail-custom-colors");
  if (!style) {
    style = document.createElement("style");
    style.id = "comail-custom-colors";
    document.head.append(style);
  }
  style.textContent = themePaletteCss(palette);
}

if (typeof document !== "undefined") apply(read());

export function ThemeColorEditor() {
  const { t } = useTranslation();
  const [palette, setPalette] = useState(read);
  const [mode, setMode] = useState(activeMode);
  useEffect(() => {
    const root = document.documentElement;
    const observer = new MutationObserver(() => setMode(activeMode()));
    observer.observe(root, { attributes: true, attributeFilter: ["data-theme"] });
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    apply(palette);
    try { localStorage.setItem(KEY, JSON.stringify(palette)); } catch { /* preview still works */ }
  }, [palette]);
  const patch = (id: (typeof themeColors)[number]["id"], value: string | undefined) => {
    if (value != null && !themeColorHex.test(value)) return;
    setPalette((previous) => {
      const next = { ...previous[mode] };
      if (value == null) delete next[id];
      else next[id] = value.toLowerCase();
      return { ...previous, [mode]: next };
    });
  };
  const changed = Object.keys(palette[mode]).length;
  const [open, setOpen] = useState(changed > 0);
  return (
    <SettingsGroup
      title={t("settings:customColors.title")}
      description={t(mode === "carbon" ? "settings:customColors.darkHint" : "settings:customColors.lightHint")}
      actions={changed > 0 && <Button size="sm" onClick={() => setPalette((current) => ({ ...current, [mode]: {} }))}>{t("settings:customColors.resetAll")}</Button>}
      flush
    >
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        className="flex w-full items-center gap-3 px-4 py-3 text-left hover:bg-bg2 focus-visible:outline focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent"
      >
        <span className="flex shrink-0 -space-x-1.5" aria-hidden>
          {themeColors.slice(0, 6).map(({ id, light, dark }) => (
            <span
              key={id}
              className="size-4 rounded-full border border-hairline-strong"
              style={{ background: palette[mode][id] ?? (mode === "carbon" ? dark : light) }}
            />
          ))}
        </span>
        <span className="min-w-0 flex-1 text-sm text-ink">
          {changed > 0
            ? t("settings:customColors.summaryChanged", { count: changed })
            : t("settings:customColors.summaryDefault")}
        </span>
        <Icon name="chevronDown" size={16} className={`shrink-0 text-ink-muted transition-transform ${open ? "rotate-180" : ""}`} />
      </button>
      {open && (
        <div className="grid grid-cols-1 gap-1 border-t border-hairline p-2 sm:grid-cols-2">
          {themeColors.map(({ id, token, light, dark }) => {
            const name = t(`settings:customColors.roles.${id}`);
            const custom = palette[mode][id];
            const value = custom ?? (mode === "carbon" ? dark : light);
            return (
              <div key={id} className="group flex items-center gap-3 rounded-control px-2 py-1.5 hover:bg-bg2" title={token}>
                <label
                  className="relative size-7 shrink-0 cursor-pointer rounded-full border border-hairline-strong shadow-sm transition-transform hover:scale-105"
                  style={{ background: value }}
                >
                  <input
                    type="color"
                    className="absolute inset-0 size-full cursor-pointer opacity-0"
                    aria-label={t("settings:customColors.pick", { color: name })}
                    value={value}
                    onChange={(event) => patch(id, event.currentTarget.value)}
                  />
                </label>
                <span className="min-w-0 flex-1">
                  <span className="flex items-center gap-1.5 truncate text-sm text-ink">
                    {name}
                    {custom && <span className="size-1.5 shrink-0 rounded-full bg-accent" aria-hidden />}
                  </span>
                  <span className="block font-mono text-2xs text-ink-faint uppercase">{value}</span>
                </span>
                {custom && (
                  <button
                    type="button"
                    className="flex size-6 shrink-0 items-center justify-center rounded-control text-ink-faint hover:bg-bg3 hover:text-ink"
                    aria-label={t("settings:customColors.resetOne", { color: name })}
                    title={t("settings:customColors.reset")}
                    onClick={() => patch(id, undefined)}
                  >
                    <Icon name="refresh" size={13} />
                  </button>
                )}
              </div>
            );
          })}
        </div>
      )}
    </SettingsGroup>
  );
}
