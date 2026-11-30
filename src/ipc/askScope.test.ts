import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { call } from "./commands";

vi.mock(import("./mock"), async (importOriginal) => ({
  ...await importOriginal(),
  MOCK_MODE: true,
}));

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

it("scopes mock Search and Ask to the selected account", async () => {
  const search = (accountId: number | null, limit = 100) =>
    call("search", { args: { query: "", accountId, limit } });
  const ask = (accountId: number | null) =>
    call("ai_ask", { question: "", requestId: "test", accountId });

  const pending = Promise.all([
    search(null), search(1), search(2), search(2, 1),
    ask(null), ask(1), ask(2), ask(999),
    call("ai_ask", { question: "", requestId: "test" }),
  ]);
  await vi.advanceTimersByTimeAsync(1000);
  const [global, first, second, limited, allSources, firstSources, secondSources, missing, omitted] =
    await pending;
  expect(new Set(global.threads.map((thread) => thread.accountId))).toEqual(new Set([1, 2]));
  expect(first.threads.length).toBeGreaterThan(0);
  expect(second.threads.length).toBeGreaterThan(0);
  expect(first.threads.every((thread) => thread.accountId === 1)).toBe(true);
  expect(second.threads.every((thread) => thread.accountId === 2)).toBe(true);
  expect(limited.threads).toEqual(second.threads.slice(0, 1));

  for (const [result, searchResult] of [
    [allSources, global], [firstSources, first], [secondSources, second],
  ] as const) {
    expect(result.citations.map((source) => source.threadId)).toEqual(
      searchResult.threads.slice(0, 5).map((thread) => thread.id),
    );
  }
  expect(missing.citations).toEqual([]);
  expect(omitted).toEqual(allSources);
});

it("resolves filter contacts only in their own mailbox, and in All accounts", async () => {
  const filter = (accountId?: number | null) =>
    call("ai_search_filter", { request: "from Fontaine", accountId });
  const lookup = (accountId: number | null) =>
    call("suggest_contacts", { query: "Fontaine", accountId });
  const results = Promise.all([filter(1), filter(2), filter(null), filter(), filter(999), lookup(1), lookup(2)]);
  await vi.advanceTimersByTimeAsync(1000);
  const [work, home, all, omitted, unknown, workContacts, homeContacts] = await results;
  expect(workContacts).toEqual([]);
  expect(homeContacts).toMatchObject([{ name: "Léa Fontaine", email: "lea.fontaine@ensci.fr" }]);
  expect(work).toEqual({ kind: "query", query: "from:Fontaine" });
  expect(home).toEqual({ kind: "query", query: "from:lea.fontaine@ensci.fr" });
  expect(all).toEqual(home);
  expect(omitted).toEqual(all);
  expect(unknown).toEqual(work);
});
