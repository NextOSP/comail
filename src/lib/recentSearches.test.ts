import { describe, expect, it } from "vitest";
import {
  clearRecentSearches,
  forgetSearch,
  loadRecentSearches,
  MAX_RECENT_SEARCHES,
  rememberSearch,
} from "./recentSearches";

function memoryStorage(): Storage {
  const map = new Map<string, string>();
  return {
    get length() {
      return map.size;
    },
    clear: () => map.clear(),
    getItem: (k) => map.get(k) ?? null,
    key: (i) => [...map.keys()][i] ?? null,
    removeItem: (k) => void map.delete(k),
    setItem: (k, v) => void map.set(k, v),
  };
}

describe("recent searches", () => {
  it("keeps the newest first, without duplicates", () => {
    const s = memoryStorage();
    rememberSearch("invoice", s);
    rememberSearch("from:anna", s);
    rememberSearch("Invoice", s);
    expect(loadRecentSearches(s)).toEqual(["Invoice", "from:anna"]);
  });

  it("replaces a search the next one continues", () => {
    const s = memoryStorage();
    rememberSearch("ann", s);
    rememberSearch("anna berg", s);
    expect(loadRecentSearches(s)).toEqual(["anna berg"]);
  });

  it("ignores blanks, caps the list, forgets and clears", () => {
    const s = memoryStorage();
    rememberSearch("   ", s);
    expect(loadRecentSearches(s)).toEqual([]);
    for (let i = 0; i < MAX_RECENT_SEARCHES + 3; i++) rememberSearch(`q${i} x`, s);
    expect(loadRecentSearches(s)).toHaveLength(MAX_RECENT_SEARCHES);
    expect(forgetSearch(`q${MAX_RECENT_SEARCHES + 2} x`, s)).toHaveLength(MAX_RECENT_SEARCHES - 1);
    clearRecentSearches(s);
    expect(loadRecentSearches(s)).toEqual([]);
  });
});
