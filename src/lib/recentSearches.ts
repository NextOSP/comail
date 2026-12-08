/**
 * The last searches typed on this device, newest first, for the empty search
 * page (#208). Kept in localStorage only: never synced or exported, and
 * cleared with Settings > Search > Clear search history.
 */
const KEY = "comail:recentSearches";
export const MAX_RECENT_SEARCHES = 10;

export function loadRecentSearches(storage: Storage = localStorage): string[] {
  try {
    const raw: unknown = JSON.parse(storage.getItem(KEY) ?? "[]");
    return Array.isArray(raw)
      ? raw.filter((q): q is string => typeof q === "string" && q.trim() !== "").slice(0, MAX_RECENT_SEARCHES)
      : [];
  } catch {
    return [];
  }
}

function save(list: string[], storage: Storage) {
  try {
    storage.setItem(KEY, JSON.stringify(list));
  } catch {
    /* storage blocked: the list just won't persist */
  }
}

/** Put `query` first. A query that continues the newest one ("ann" then
 *  "anna") replaces it, so half-typed words don't fill the list. */
export function rememberSearch(query: string, storage: Storage = localStorage): string[] {
  const q = query.trim();
  if (!q) return loadRecentSearches(storage);
  let list = loadRecentSearches(storage).filter((r) => r.toLowerCase() !== q.toLowerCase());
  const newest = list[0];
  if (newest && q.toLowerCase().startsWith(newest.toLowerCase())) list = list.slice(1);
  list = [q, ...list].slice(0, MAX_RECENT_SEARCHES);
  save(list, storage);
  return list;
}

export function forgetSearch(query: string, storage: Storage = localStorage): string[] {
  const list = loadRecentSearches(storage).filter((r) => r !== query);
  save(list, storage);
  return list;
}

export function clearRecentSearches(storage: Storage = localStorage) {
  try {
    storage.removeItem(KEY);
  } catch {
    /* nothing stored */
  }
}
