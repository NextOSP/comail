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
