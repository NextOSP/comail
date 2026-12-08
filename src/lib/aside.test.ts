import { describe, expect, it } from "vitest";
import { ASIDE_AT, isSetAside } from "./aside";

describe("isSetAside", () => {
  it("tells a set-aside thread from a snoozed one", () => {
    expect(isSetAside(ASIDE_AT)).toBe(true);
    expect(isSetAside(Date.now() + 86_400_000)).toBe(false);
    expect(isSetAside(null)).toBe(false);
    expect(isSetAside(undefined)).toBe(false);
  });

  it("matches the core's year-3000 marker", () => {
    expect(new Date(ASIDE_AT).getUTCFullYear()).toBe(3000);
  });
});
