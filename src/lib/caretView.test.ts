import { describe, expect, it } from "vitest";
import { scrollToShow } from "./caretView";

describe("scrollToShow", () => {
  it("leaves a visible line alone", () => {
    expect(scrollToShow(100, 120, 0, 500)).toBe(0);
  });
  it("brings up a line under the floating bar", () => {
    expect(scrollToShow(490, 510, 0, 500)).toBe(22);
  });
  it("brings down a line above the view", () => {
    expect(scrollToShow(40, 60, 100, 500)).toBe(-72);
  });
  it("shows the start of a field taller than the view", () => {
    expect(scrollToShow(150, 900, 100, 500)).toBe(38);
    expect(scrollToShow(90, 900, 100, 500)).toBe(0);
  });
});
