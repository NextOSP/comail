import { describe, expect, it } from "vitest";
import { baseLanguage, sameLanguage } from "./translate";

describe("baseLanguage", () => {
  it("drops the region but keeps the Chinese script", () => {
    expect(baseLanguage("fr-CA")).toBe("fr");
    expect(baseLanguage("EN_us")).toBe("en");
    expect(baseLanguage("zh")).toBe("zh-Hans");
    expect(baseLanguage("zh-TW")).toBe("zh-Hant");
    expect(baseLanguage("zh-Hant")).toBe("zh-Hant");
  });

  it("treats regional variants as the same language", () => {
    expect(sameLanguage("en-GB", "en")).toBe(true);
    expect(sameLanguage("zh-Hans", "zh-Hant")).toBe(false);
  });
});
