import { onlineManager, QueryClient, QueryClientProvider, QueryObserver } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AvailabilityPicker } from "../components/calendar/AvailabilityPicker";
import i18n from "../i18n";
import type { Calendar, CalendarEvent } from "../ipc/types";
import { availabilityDays } from "../lib/availability";
import { startOfDayMs } from "../lib/calendarGrid";
import { useUi } from "../stores/ui";
import { availabilityEventsQuery } from "./availability";

const { call } = vi.hoisted(() => ({ call: vi.fn() }));
vi.mock("../ipc/commands", () => ({ call }));

const now = new Date(2026, 10, 30, 8).getTime();
vi.mock("../components/calendar/useNow", () => ({ useNow: () => now }));

const days = availabilityDays({ now, days: 5, skipWeekends: true });
const startMs = days[0];
const endMs = startOfDayMs(days[days.length - 1], 1);
const options = availabilityEventsQuery({ startMs, endMs });
const provider = {
  id: 3, accountId: 7, enabled: true, lastSyncedAt: null,
} satisfies Pick<Calendar, "id" | "accountId" | "enabled" | "lastSyncedAt">;
const loadedProvider = { ...provider, lastSyncedAt: now };
const busyEvent: CalendarEvent = {
  id: 1, accountId: provider.accountId, calendarId: provider.id, messageId: null,
  summary: "Busy", location: null, organizer: null, description: null, attendees: [],
  joinUrl: null, rsvpStatus: null, isLocal: false, rrule: null,
  startsAt: new Date(2026, 10, 30, 9).getTime(),
  endsAt: new Date(2026, 10, 30, 10).getTime(),
  allDay: false, status: "CONFIRMED", method: null,
};

const client = new QueryClient({ defaultOptions: { queries: { retryOnMount: false } } });
beforeEach(() => call.mockReset());
afterEach(() => {
  client.clear();
  onlineManager.setOnline(true);
  useUi.setState({ calendarHidden: [] });
});

describe("availability calendar readiness", () => {
  it("blocks slots when an enabled calendar fails its first sync, even if hidden", async () => {
    useUi.setState({ calendarHidden: [provider.id] });
    const error = new Error("Calendar sign-in expired");
    call.mockImplementation(async (command: string) => {
      if (command === "list_calendars") return [provider];
      if (command === "calendar_sync_now") throw error;
      return [];
    });
    client.setQueryData(["events", startMs, endMs], []);
    const result = await new QueryObserver(client, options).refetch();

    const html = renderToStaticMarkup(createElement(QueryClientProvider, { client },
      createElement(AvailabilityPicker, { onInsert: vi.fn(), onClose: vi.fn() }),
    ));
    expect(html).toContain('role="alert"');
    expect(html).toContain(i18n.t("errors:crash.retry"));
    expect(html).not.toContain("aria-pressed");
    expect(html).toMatch(/<button[^>]*disabled[^>]*>Insert/);
    expect(result.error).toBe(error);
    expect(call).not.toHaveBeenCalledWith("list_events", expect.anything());
  });

  it.each([
    { scenario: "local only", calendars: [] },
    { scenario: "provider disabled", calendars: [{ ...provider, enabled: false }] },
  ])("uses the local cache when $scenario", async ({ calendars }) => {
    onlineManager.setOnline(false);
    call.mockResolvedValueOnce(calendars).mockResolvedValueOnce([]);
    await expect(client.fetchQuery(options)).resolves.toEqual([]);
    expect(call.mock.calls).toEqual([
      ["list_calendars", { accountId: null }], ["list_events", { startMs, endMs }],
    ]);
  });

  it("uses an already loaded provider's busy events offline", async () => {
    onlineManager.setOnline(false);
    call.mockResolvedValueOnce([loadedProvider]).mockResolvedValueOnce([busyEvent]);
    await expect(client.fetchQuery(options)).resolves.toEqual([busyEvent]);
    expect(call).not.toHaveBeenCalledWith("calendar_sync_now", expect.anything());
  });

  it("waits for the retry and then reads events from the updated cache", async () => {
    const observer = new QueryObserver(client, options);
    call.mockResolvedValueOnce([provider]).mockRejectedValueOnce(new Error("Offline"))
      .mockResolvedValueOnce([provider]);
    expect((await observer.refetch()).isError).toBe(true);

    let finishSync = () => {};
    const sync = new Promise<void>((resolve) => { finishSync = resolve; });
    call.mockClear().mockResolvedValueOnce([provider, { ...provider, id: 4 }])
      .mockReturnValueOnce(sync).mockResolvedValueOnce([loadedProvider, { ...loadedProvider, id: 4 }])
      .mockResolvedValueOnce([busyEvent]);
    const retry = observer.refetch();
    await vi.waitFor(() => expect(call).toHaveBeenCalledWith("calendar_sync_now", { accountId: 7 }));
    expect(call).toHaveBeenCalledTimes(2);
    expect(client.getQueryState(options.queryKey)).toMatchObject({ fetchStatus: "fetching", data: undefined });

    finishSync();
    expect((await retry).data).toEqual([busyEvent]);
    expect(call.mock.calls.map(([command]) => command)).toEqual([
      "list_calendars", "calendar_sync_now", "list_calendars", "list_events",
    ]);
  });

  it("requires coverage even if the sync command returns without an error", async () => {
    call.mockResolvedValueOnce([provider]).mockResolvedValueOnce(undefined)
      .mockResolvedValueOnce([provider]);
    await expect(client.fetchQuery(options)).rejects.toThrow("Initial calendar sync is incomplete");
    expect(call).not.toHaveBeenCalledWith("list_events", expect.anything());
  });
});
