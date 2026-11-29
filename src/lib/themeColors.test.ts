import { describe, expect, it } from "vitest";
import { parseThemePalette, themePaletteCss } from "./themeColors";

describe("custom theme colors", () => {
  it("keeps light and dark overrides separate and ignores invalid color fields", () => {
    const colors = parseThemePalette(JSON.stringify({
      snow: { base: "#E4EAF3", unknown: "#111111", text: "not a color" },
      carbon: { accent: "#6FD5D2", base: "bad" },
    }));
    expect(colors).toEqual({ snow: { base: "#e4eaf3" }, carbon: { accent: "#6fd5d2" } });
    expect(parseThemePalette("{broken")).toEqual({ snow: {}, carbon: {} });
  });

  it("sets both canvases and keeps accent button text readable", () => {
    const lines = themePaletteCss({
      snow: { base: "#e4eaf3", accent: "#111111" },
      carbon: { accent: "#6fd5d2" },
    }).split("\n");
    expect(lines[0]).toContain('--bg0: #e4eaf3 !important; --background: #e4eaf3 !important;');
    expect(lines[0]).toContain("--on-accent: #ffffff");
    expect(lines[1]).toContain("--on-accent: #000000");
    expect(lines[1]).not.toContain("--bg0");
  });
});
