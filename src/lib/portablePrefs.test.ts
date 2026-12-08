import { beforeEach, describe, expect, it } from "vitest";
import { applyPortablePrefs, collectPortablePrefs } from "./portablePrefs";

/** Node has no localStorage: a Map-backed stand-in. */
function memoryStorage(): Storage {
  const data = new Map<string, string>();
  return {
    get length() { return data.size; },
    clear: () => data.clear(),
    getItem: (k) => data.get(k) ?? null,
    key: (i) => [...data.keys()][i] ?? null,
    removeItem: (k) => void data.delete(k),
    setItem: (k, v) => void data.set(k, String(v)),
  };
}

let localStorage: Storage;

describe("portable interface preferences (#204)", () => {
  beforeEach(() => {
    localStorage = memoryStorage();
  });

  it("collects only preferences, not caches or counters", () => {
    localStorage.setItem("comail:betaUi", "1");
    localStorage.setItem("comail:focusCommandBar", "top");
    localStorage.setItem("comail:theme", "carbon");
    localStorage.setItem("comail:cmd-usage", "{}");
    expect(collectPortablePrefs(localStorage)).toEqual({ "comail:betaUi": "1", "comail:focusCommandBar": "top" });
  });

  it("applies known keys and reports whether anything changed", () => {
    localStorage.setItem("comail:betaUi", "1");
    expect(applyPortablePrefs({ "comail:betaUi": "1" }, localStorage)).toBe(false);
    expect(applyPortablePrefs({ "comail:betaUi": "0", "comail:fpsMeter": "1", "comail.viewer.wrap": 1 }, localStorage)).toBe(true);
    expect(localStorage.getItem("comail:betaUi")).toBe("0");
    expect(localStorage.getItem("comail:fpsMeter")).toBeNull();
    expect(localStorage.getItem("comail.viewer.wrap")).toBeNull();
  });
});

describe("autostartPref", () => {
  it("reads the file's Open at login choice", async () => {
    const { autostartPref, AUTOSTART_PREF } = await import("./portablePrefs");
    expect(autostartPref({ [AUTOSTART_PREF]: "1" })).toBe(true);
    expect(autostartPref({ [AUTOSTART_PREF]: "0" })).toBe(false);
    expect(autostartPref({})).toBeNull();
    expect(autostartPref(undefined)).toBeNull();
  });
});
