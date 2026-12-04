import { describe, expect, it } from "vitest";
import { contrastRatio } from "./emailDark";

const rgb = (hex: string): [number, number, number, number] => [
  parseInt(hex.slice(1, 3), 16),
  parseInt(hex.slice(3, 5), 16),
  parseInt(hex.slice(5, 7), 16),
  1,
];

describe("contrastRatio", () => {
  it("matches the WCAG extremes", () => {
    expect(contrastRatio(rgb("#ffffff"), rgb("#000000"))).toBeCloseTo(21, 0);
    expect(contrastRatio(rgb("#777777"), rgb("#777777"))).toBeCloseTo(1, 5);
  });

  it("keeps white on a saturated purple button readable (not rescued)", () => {
    // The invitation's Yes button: was misread as a light surface.
    expect(contrastRatio(rgb("#ffffff"), rgb("#6e4fd6"))).toBeGreaterThan(2);
    expect(contrastRatio(rgb("#ffffff"), rgb("#4caf50"))).toBeGreaterThan(2);
  });

  it("flags white on a light surface as invisible", () => {
    expect(contrastRatio(rgb("#ffffff"), rgb("#f3f3f3"))).toBeLessThan(2);
    expect(contrastRatio(rgb("#ffffff"), rgb("#ffeb3b"))).toBeLessThan(2);
  });
});
