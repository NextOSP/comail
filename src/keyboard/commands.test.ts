import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { queryClient } from "../queries/client";
import { SPLIT_IMPORTANT, useUi } from "../stores/ui";
import { ALL_COMMANDS } from "./commands";
import { buildCommandContext, inboxTabs } from "./context";
import { runAvailableCommand } from "./registry";

const preserved = {
  calendarDrawer: "week" as const,
  calendarFocusDay: 1746057600000,
  calendarView: "month" as const,
  sidebarPinned: true,
  accountFilter: 7,
};

beforeEach(() => {
  queryClient.clear();
  useUi.setState(useUi.getInitialState(), true);
  useUi.setState({
    ...preserved,
    calendarScreen: true,
    view: "sent",
    labelFilter: 90,
    folderFilter: 91,
    splitId: 92,
    searchOpen: true,
    searchQuery: "old query",
    openThreadId: 101,
    focusedMessageId: 102,
    selectedThreadId: 103,
    selectedIndex: 4,
    selection: [103, 104],
    selectAnchorId: 104,
  });
});

afterEach(() => {
  queryClient.clear();
  useUi.setState(useUi.getInitialState(), true);
});

async function runCommand(id: string) {
  const command = ALL_COMMANDS.find((candidate) => candidate.id === id);
  expect(command, id).toBeDefined();
  const context = buildCommandContext();
  expect(command!.when?.(context) ?? true).toBe(true);
  await command!.run(context);
}

function expectMailState(selectAnchorId: number | null = null) {
  expect(useUi.getState()).toMatchObject({
    ...preserved,
    calendarScreen: false,
    folderFilter: null,
    searchOpen: false,
    openThreadId: null,
    focusedMessageId: null,
    selectedThreadId: null,
    selectedIndex: 0,
    selection: [],
    selectAnchorId,
  });
}

describe("account switch commands", () => {
  it("reset the stale folder and selection when the scope changes", async () => {
    queryClient.setQueryData(["accounts"], [{ id: 3 }, { id: 8 }]);
    await runCommand("account-filter-1");
    expect(useUi.getState()).toMatchObject({
      accountFilter: 3,
      folderFilter: null,
      selection: [],
      selectAnchorId: null,
      selectedThreadId: null,
      selectedIndex: 0,
    });
  });

  it("leave the folder alone when re-picking the current account", async () => {
    queryClient.setQueryData(["accounts"], [{ id: 3 }, { id: 7 }]);
    await runCommand("account-filter-2");
    expect(useUi.getState()).toMatchObject({ accountFilter: 7, folderFilter: 91, selection: [103, 104] });
  });
});

describe("calendar to mail command navigation", () => {
  it("closes the full calendar and its drawer when Search opens", async () => {
    await runCommand("search");
    expect(useUi.getState()).toMatchObject({ searchOpen: true, calendarScreen: false, calendarDrawer: null });
  });

  it("uses the visible Focus board's own page length, date and view controls", async () => {
    const board = { previous: vi.fn(), next: vi.fn(), today: vi.fn(), setView: vi.fn() };
    useUi.setState({ calendarDrawer: null, focusCalendarControls: board });
    await runCommand("calendar-prev");
    await runCommand("calendar-next");
    await runCommand("calendar-jump-today");
    await runCommand("calendar-day-view");
    expect(board.previous).toHaveBeenCalledTimes(1);
    expect(board.next).toHaveBeenCalledTimes(1);
    expect(board.today).toHaveBeenCalledTimes(1);
    expect(board.setView).toHaveBeenCalledWith("day");
    expect(useUi.getState()).toMatchObject({ calendarFocusDay: null, calendarView: "day" });
  });

  it.each([false, true])("cached label command (isAuto=%s) returns to mail", async (isAuto) => {
    // Slot zero must follow label position, not query-cache insertion order.
    queryClient.setQueryData(["labels"], [
      { id: 99, name: "Later", position: 10, isAuto: false },
      { id: 42, name: "Target", position: 0, isAuto },
    ]);
    await runCommand("go-label-0");
    // Auto-label navigation historically retains the range-selection anchor.
    expectMailState(isAuto ? 104 : null);
    expect(useUi.getState()).toMatchObject({
      view: isAuto ? "inbox" : "all",
      splitId: null,
      labelFilter: 42,
      searchQuery: isAuto ? "" : "old query",
    });
  });

  it.each([
    "inbox", "starred", "drafts", "sent", "done", "snoozed", "trash", "spam", "all",
  ] as const)("go-%s uses the real command context to leave calendar", async (view) => {
    await runCommand(`go-${view}`);
    expectMailState();
    expect(useUi.getState()).toMatchObject({
      view,
      splitId: view === "inbox" ? SPLIT_IMPORTANT : null,
      labelFilter: null,
      searchQuery: "old query",
    });
  });
});

describe("visible inbox tab navigation", () => {
  beforeEach(() => {
    useUi.setState({
      calendarScreen: false, calendarDrawer: null, searchOpen: false, openThreadId: null,
      view: "inbox", splitId: SPLIT_IMPORTANT, folderFilter: null, labelFilter: null,
      selection: [], selectAnchorId: null,
    });
    queryClient.setQueryData(["splits"], [
      { id: 21, name: "Empty split", position: 0, query: {} },
      { id: 22, name: "Non-empty split", position: 1, query: {} },
    ]);
    queryClient.setQueryData(["settings"], { hideEmptyTabs: ["s21"] });
    queryClient.setQueryData(["unreadCounts", "tabTotals", 7], {
      inbox: 10, important: 5, other: 2, splits: { "21": 0, "22": 3 }, labels: {},
    });
  });

  it("jumps to the numbered visible tab, not a hidden empty tab", async () => {
    expect(inboxTabs().map((tab) => tab.key)).toEqual(["important", "s22", "other"]);
    await runCommand("split-tab-2");
    expect(useUi.getState().splitId).toBe(22);
    await runCommand("split-tab-3");
    expect(useUi.getState().splitId).toBe(-2);
    const fourth = ALL_COMMANDS.find((command) => command.id === "split-tab-4")!;
    expect(fourth.when?.(buildCommandContext())).toBe(false);
  });

  it("cycles through visible tabs but keeps an already-open empty tab visible", () => {
    buildCommandContext().cycleSplit(1);
    expect(useUi.getState().splitId).toBe(22);
    useUi.getState().selectInboxTab({ splitId: 21 });
    expect(inboxTabs().map((tab) => tab.key)).toEqual(["important", "s21", "s22", "other"]);
    buildCommandContext().cycleSplit(1);
    expect(useUi.getState().splitId).toBe(22);
    expect(inboxTabs().map((tab) => tab.key)).toEqual(["important", "s22", "other"]);
  });

  it("keeps hidden tabs available as manual move destinations", () => {
    useUi.setState({ selectedThreadId: 103, visibleThreadIds: [103] });
    const hiddenDestination = ALL_COMMANDS.find((command) => command.id === "move-to-tab-1")!;
    expect(hiddenDestination.when?.(buildCommandContext())).toBe(true);
  });

  it("keeps all tabs visible while totals for the active account are unavailable", () => {
    useUi.setState({ accountFilter: 8 });
    expect(inboxTabs().map((tab) => tab.key)).toEqual(["important", "s21", "s22", "other"]);
  });
});

describe("mail commands use only the workspace on screen", () => {
  const mailCommands = [
    "mark-done", "trash", "star", "read", "snooze", "move-to-folder", "label",
    "unsubscribe", "reply", "reply-all", "forward", "ai-summarize", "split-by-sender", "create-rule-from-thread",
    "select", "select-all", "extend-selection-down", "next-thread", "open-thread", "next-message",
  ];

  it.each([
    ["onboarding over a synced mailbox", { onboardingOpen: true, openThreadId: null }],
    ["calendar over a reader", { calendarScreen: true, openThreadId: 101 }],
    ["calendar over a selection", { calendarScreen: true, openThreadId: null }],
    ["Ask with cached search results", { calendarScreen: false, openThreadId: null, searchMode: "ask" as const }],
    ["empty search with an old selection", { calendarScreen: false, openThreadId: null, searchQuery: "" }],
    ["an event dialog over the inbox", { calendarScreen: false, searchOpen: false, openThreadId: null, eventCreate: {} }],
  ])("cannot act on mail in %s", (_label, surface) => {
    useUi.setState({ visibleThreadIds: [101, 103, 104], ...surface });
    const ctx = buildCommandContext();
    expect(ctx.targets).toEqual([]);
    expect(buildCommandContext([103]).targets).toEqual([]);
    expect(ctx.inConversation).toBe(false);
    expect(ctx.inMailList).toBe(false);
    for (const id of mailCommands) {
      const command = ALL_COMMANDS.find((c) => c.id === id)!;
      expect(command.when?.(ctx), id).toBe(false);
      expect(runAvailableCommand(command), id).toBe(false);
    }
    ctx.openSelected();
    expect(useUi.getState().selection).toEqual([103, 104]);
    expect(useUi.getState().openThreadId).toBe(surface.openThreadId);
    expect(useUi.getState().snoozeTarget).toBeNull();
  });

  it("creates a blank calendar event while a reader with attendees is hidden", async () => {
    queryClient.setQueryData(["thread", 101], { messages: [{ subject: "Private", from: { email: "private@example.test" }, to: [], cc: [] }] });
    await runCommand("create-event");
    expect(useUi.getState().eventCreate?.prefill).toBeUndefined();
  });

  it("restores actions on the same thread after closing the calendar", async () => {
    await runCommand("calendar-back-inbox");
    const ctx = buildCommandContext();
    expect(ctx.inConversation).toBe(true);
    expect(ctx.targets).toEqual([101]);
    await runCommand("snooze");
    expect(useUi.getState().snoozeTarget).toEqual([101]);
  });

  it("allows search result actions only for results present in the list", async () => {
    useUi.getState().openSearch({ query: "test" });
    useUi.setState({ visibleThreadIds: [101, 102], selection: [101, 104], selectedThreadId: 104 });
    expect(buildCommandContext().targets).toEqual([101]);
    await runCommand("snooze");
    expect(useUi.getState().snoozeTarget).toEqual([101]);
  });

  it("drops a search selection when returning to its underlying mailbox", () => {
    useUi.getState().openSearch({ query: "test" });
    useUi.setState({ calendarDrawer: null, visibleThreadIds: [101, 102], selection: [101, 102], selectedThreadId: 102 });
    buildCommandContext().escape();
    expect(useUi.getState().searchOpen).toBe(false);
    expect(buildCommandContext().targets).toEqual([]);
  });

  it("uses the right-clicked mail row without running shortcuts behind its menu", () => {
    useUi.setState({
      calendarScreen: false, searchOpen: false, openThreadId: null, selectedThreadId: 101,
      visibleThreadIds: [101, 103], selection: [],
      contextMenu: { x: 0, y: 0, targets: [103], unread: true, starred: false },
    });
    expect(buildCommandContext().targets).toEqual([]);
    expect(buildCommandContext([404]).targets).toEqual([]);
    buildCommandContext([103]).openSnooze();
    expect(useUi.getState().snoozeTarget).toEqual([103]);
    useUi.setState({ calendarScreen: true, snoozeTarget: null });
    expect(buildCommandContext([103]).targets).toEqual([]);
  });

  it("opens Ask from calendar and switches back to ordinary search", async () => {
    await runCommand("ask-ai");
    expect(useUi.getState()).toMatchObject({ calendarScreen: false, searchOpen: true, searchMode: "ask" });
    expect(buildCommandContext().targets).toEqual([]);
    await runCommand("search");
    expect(useUi.getState().searchMode).toBe("search");
  });

  it("keeps the mailbox actionable beside a calendar peek", async () => {
    useUi.setState({ calendarScreen: false, searchOpen: false, openThreadId: null });
    expect(buildCommandContext().inMailList).toBe(true);
    await runCommand("snooze");
    expect(useUi.getState().snoozeTarget).toEqual([103, 104]);
  });
});

describe("Esc on an inbox tab (#149)", () => {
  const onTab = (splitId: number | null, labelFilter: number | null = null) =>
    useUi.setState({
      calendarScreen: false, calendarDrawer: null, searchOpen: false, openThreadId: null,
      view: "inbox", splitId, labelFilter, folderFilter: null, selection: [], selectAnchorId: null,
    });

  it("returns from another tab to Important", () => {
    onTab(-2);
    buildCommandContext().escape();
    expect(useUi.getState()).toMatchObject({ view: "inbox", splitId: SPLIT_IMPORTANT, labelFilter: null });
  });

  it("returns from a label tab to Important", () => {
    onTab(null, 42);
    buildCommandContext().escape();
    expect(useUi.getState()).toMatchObject({ splitId: SPLIT_IMPORTANT, labelFilter: null });
  });

  it("returns from a unified folder to the inbox (#221)", () => {
    useUi.setState({
      calendarScreen: false, calendarDrawer: null, searchOpen: false, openThreadId: null,
      view: "sent", splitId: null, labelFilter: null, folderFilter: null, selection: [],
    });
    buildCommandContext().escape();
    expect(useUi.getState()).toMatchObject({ view: "inbox", splitId: SPLIT_IMPORTANT });
  });

  it("closes the email or clears the selection first", () => {
    onTab(-2);
    useUi.setState({ openThreadId: 5 });
    buildCommandContext().escape();
    expect(useUi.getState()).toMatchObject({ openThreadId: null, splitId: -2 });
    useUi.setState({ selection: [5, 6] });
    buildCommandContext().escape();
    expect(useUi.getState()).toMatchObject({ selection: [], splitId: -2 });
    buildCommandContext().escape();
    expect(useUi.getState().splitId).toBe(SPLIT_IMPORTANT);
  });

  it("stays put on Important and on the unsplit inbox", () => {
    onTab(SPLIT_IMPORTANT);
    buildCommandContext().escape();
    expect(useUi.getState().splitId).toBe(SPLIT_IMPORTANT);
    onTab(null);
    buildCommandContext().escape();
    expect(useUi.getState().splitId).toBeNull();
  });
});

describe("create-rule-from-thread (#199)", () => {
  it("is offered for one open thread and not for a multi-selection", () => {
    const command = ALL_COMMANDS.find((c) => c.id === "create-rule-from-thread")!;
    useUi.setState({ calendarScreen: false, searchOpen: false, selection: [], openThreadId: 101, visibleThreadIds: [101] });
    const single = buildCommandContext();
    expect(single.targets).toEqual([101]);
    expect(command.when?.(single)).toBe(true);
    expect(command.when?.(buildCommandContext([101, 103]))).toBe(false);
  });
});
