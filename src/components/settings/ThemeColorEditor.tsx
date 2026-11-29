import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { parseThemePalette, themeColorHex, themeColors, themePaletteCss, type ThemeMode, type ThemePalette } from "../../lib/themeColors";
import { Button, SettingsGroup, SettingRow } from "./panelKit";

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
  return (
    <SettingsGroup
      title={t("settings:customColors.title")}
      description={t(mode === "carbon" ? "settings:customColors.darkHint" : "settings:customColors.lightHint")}
      actions={<Button size="sm" disabled={!Object.keys(palette[mode]).length} onClick={() => setPalette((current) => ({ ...current, [mode]: {} }))}>{t("settings:customColors.resetAll")}</Button>}
    >
      {themeColors.map(({ id, token, light, dark }) => {
        const name = t(`settings:customColors.roles.${id}`);
        const custom = palette[mode][id];
        const value = custom ?? (mode === "carbon" ? dark : light);
        return (
          <SettingRow key={id} label={name} hint={<code>{token}</code>}>
            <div className="flex flex-wrap items-center gap-2">
              <input type="color" className="h-7 w-9 cursor-pointer rounded-control border border-hairline bg-bg1" aria-label={t("settings:customColors.pick", { color: name })} value={value} onChange={(event) => patch(id, event.currentTarget.value)} />
              <span className="w-15 font-mono text-xs text-ink-muted">{value.toUpperCase()}</span>
              <Button size="sm" variant="ghost" aria-label={t("settings:customColors.resetOne", { color: name })} disabled={!custom} onClick={() => patch(id, undefined)}>{t("settings:customColors.reset")}</Button>
            </div>
          </SettingRow>
        );
      })}
    </SettingsGroup>
  );
}
