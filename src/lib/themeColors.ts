export const themeColors = [
  { id: "accent", token: "--accent-color", light: "#714cb6", dark: "#9d7fd8", properties: ["--accent"] },
  { id: "base", token: "--base", light: "#f5f6f8", dark: "#141413", properties: ["--bg0", "--background"] },
  { id: "surface", token: "--surface", light: "#ffffff", dark: "#1b1b19", properties: ["--bg1", "--surface", "--surface-raised"] },
  { id: "hover", token: "--surface-muted", light: "#ebedf0", dark: "#232320", properties: ["--bg2", "--surface-muted"] },
  { id: "selected", token: "--selected-bg", light: "#efe8f8", dark: "#30283f", properties: ["--selected-bg"] },
  { id: "text", token: "--text", light: "#1c1e22", dark: "#ece9e2", properties: ["--text", "--foreground"] },
  { id: "muted", token: "--text-muted", light: "#696a6e", dark: "#a5a39c", properties: ["--text-muted", "--text-secondary"] },
  { id: "faint", token: "--text-faint", light: "#909195", dark: "#777670", properties: ["--text-faint"] },
  { id: "border", token: "--border", light: "#e4e6eb", dark: "#2c2c31", properties: ["--hairline", "--border", "--border-subtle"] },
  { id: "strong-border", token: "--border-strong", light: "#cfd2d7", dark: "#3a3a35", properties: ["--hairline-strong", "--border-strong"] },
  { id: "info", token: "--info", light: "#4c7ecb", dark: "#7ba3e3", properties: ["--info"] },
  { id: "star", token: "--star", light: "#e8a91c", dark: "#ffbf47", properties: ["--star"] },
  { id: "danger", token: "--danger", light: "#c0503f", dark: "#e0705e", properties: ["--danger"] },
  { id: "ok", token: "--ok", light: "#4f8f5c", dark: "#74b381", properties: ["--ok"] },
] as const;

export type ThemeMode = "snow" | "carbon";
export type ThemeColorId = (typeof themeColors)[number]["id"];
export type ThemeColors = Partial<Record<ThemeColorId, string>>;
export type ThemePalette = Record<ThemeMode, ThemeColors>;
export const themeColorHex = /^#[0-9a-f]{6}$/i;
function clean(value: unknown): ThemeColors {
  if (!value || typeof value !== "object") return {};
  return Object.fromEntries(themeColors.flatMap(({ id }) => {
    const color = (value as Record<string, unknown>)[id];
    return typeof color === "string" && themeColorHex.test(color) ? [[id, color.toLowerCase()]] : [];
  }));
}

export function parseThemePalette(raw: string | null): ThemePalette {
  try {
    const saved = JSON.parse(raw ?? "null");
    return { snow: clean(saved?.snow), carbon: clean(saved?.carbon) };
  } catch {
    return { snow: {}, carbon: {} };
  }
}

function accentText(color: string): string {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const c = parseInt(color.slice(i, i + 2), 16) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return r * 0.2126 + g * 0.7152 + b * 0.0722 > 0.179 ? "#000000" : "#ffffff";
}

export function themePaletteCss(palette: ThemePalette): string {
  return (["snow", "carbon"] as const).map((mode) => {
    const declarations = themeColors.flatMap(({ id, properties }) => {
      const value = palette[mode][id];
      if (!value || !themeColorHex.test(value)) return [];
      const items = properties.map((p) => `${p}: ${value} !important;`);
      if (id === "accent") {
        const text = accentText(value);
        items.push(`--on-accent: ${text} !important; --accent-foreground: ${text} !important;`);
      }
      return items;
    });
    return `:root[data-theme="${mode}"] { ${declarations.join(" ")} }`;
  }).join("\n");
}
