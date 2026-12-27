import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { call } from "../ipc/commands";
import { queryClient } from "../queries/client";
import { useUi } from "../stores/ui";
import { buildCommandContext } from "./context";

vi.mock("../ipc/commands", () => ({ call: vi.fn() }));

const detail = (threadId: number) => ({
  thread: { id: threadId },
  messages: [{
    id: threadId * 10, threadId, accountId: 1, isDraft: false, isOutgoing: false, bodyState: "cached",
    from: { name: null, email: "ana@example.test" }, replyTo: [], to: [], cc: [], subject: "Plan",
  }],
});

/** Threads load only when told to, like mail that comes from the server. */
let finish: Map<number, () => void>;
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const load = async (threadId: number) => {
  finish.get(threadId)!();
  await settle();
};

beforeEach(() => {
  finish = new Map();
  queryClient.clear();
  vi.mocked(call).mockImplementation(((_: string, args: { threadId: number }) =>
    new Promise((resolve) => finish.set(args.threadId, () => resolve(detail(args.threadId))))) as never);
  useUi.setState(useUi.getInitialState(), true);
  useUi.setState({ view: "inbox", visibleThreadIds: [1, 2, 3], selectedThreadId: 1, selectedIndex: 0 });
});

afterEach(() => {
  queryClient.clear();
  useUi.setState(useUi.getInitialState(), true);
});

describe("reply from the list", () => {
  it("still opens when the mouse moves the cursor while the email loads", async () => {
    buildCommandContext().compose("reply");
    await settle();
    useUi.getState().selectThread(2, 3);
    await load(1);
    expect(useUi.getState().composer?.replyTo?.threadId).toBe(1);
    expect(useUi.getState().openThreadId).toBe(1);
  });

  it("answers the checked email, not the cursor, and unchecks it", async () => {
    useUi.setState({ selection: [2] });
    buildCommandContext().compose("reply");
    await settle();
    await load(2);
    expect(useUi.getState().composer?.replyTo?.threadId).toBe(2);
    expect(useUi.getState().selection).toEqual([]);
  });

  it("opens the latest reply asked for", async () => {
    buildCommandContext([1]).compose("reply");
    await settle();
    buildCommandContext([2]).compose("reply");
    await settle();
    await load(1);
    expect(useUi.getState().composer).toBeNull();
    await load(2);
    expect(useUi.getState().composer?.replyTo?.threadId).toBe(2);
  });

  it("is called off by going somewhere else", async () => {
    buildCommandContext().compose("reply");
    await settle();
    useUi.getState().openThread(3);
    await load(1);
    expect(useUi.getState().composer).toBeNull();
  });
});
