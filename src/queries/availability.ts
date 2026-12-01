import { queryOptions } from "@tanstack/react-query";
import { call } from "../ipc/commands";

async function accountsMissingInitialSync() {
  const calendars = await call("list_calendars", { accountId: null });
  return new Set(
    calendars
      .filter((calendar) => calendar.enabled && calendar.lastSyncedAt === null)
      .map((calendar) => calendar.accountId),
  );
}

const initialCalendarCoverage = queryOptions({
  queryKey: ["availabilityCalendarCoverage"],
  networkMode: "always",
  retry: false,
  staleTime: 0,
  queryFn: async () => {
    const accounts = [...await accountsMissingInitialSync()];
    if (accounts.length === 0) return true;

    const outcomes = await Promise.allSettled(
      accounts.map((accountId) => call("calendar_sync_now", { accountId })),
    );
    const remaining = await accountsMissingInitialSync();
    if (remaining.size === 0) return true;

    const failure = outcomes.find((outcome, index) =>
      outcome.status === "rejected" && remaining.has(accounts[index]),
    );
    if (failure?.status === "rejected") throw failure.reason;
    throw new Error("Initial calendar sync is incomplete");
  },
});

export function availabilityEventsQuery({ startMs, endMs }: { startMs: number; endMs: number }) {
  return queryOptions({
    queryKey: ["events", "availability", startMs, endMs],
    queryFn: async ({ client }) => {
      await client.fetchQuery(initialCalendarCoverage);
      return call("list_events", { startMs, endMs });
    },
    networkMode: "always",
    retry: false,
    staleTime: 0,
  });
}
