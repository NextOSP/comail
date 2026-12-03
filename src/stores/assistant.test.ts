import { describe, expect, it } from "vitest";
import type { AssistantEvent, AssistantStep, AssistantTurn } from "../ipc/types";
import { adoptStarted, applyChatEvent, emptyChat, type ChatState } from "./assistant";

const turn = (id: string, over: Partial<AssistantTurn> = {}): AssistantTurn => ({
  id,
  chatId: "c1",
  question: "q",
  steps: [],
  answer: "",
  status: "working",
  error: null,
  model: "m",
  startedAt: 0,
  elapsedMs: 0,
  ...over,
});

const step = (id: string, over: Partial<AssistantStep> = {}): AssistantStep => ({
  id,
  tool: "search_inbox",
  args: {},
  status: "running",
  target: "quote",
  count: null,
  output: null,
  error: null,
  approval: null,
  draftId: null,
  startedAt: 0,
  endedAt: null,
  ...over,
});

const ev = (e: Record<string, unknown>, turnId = "t1", chatId = "c1") =>
  ({ chatId, turnId, ...e }) as AssistantEvent;

const play = (state: ChatState, events: AssistantEvent[]) => events.reduce(applyChatEvent, state);

describe("applyChatEvent", () => {
  it("streams, drops a preamble, and settles on the done turn", () => {
    const start: ChatState = { ...emptyChat, chatId: "c1", turns: [turn("t1")] };
    const out = play(start, [
      ev({ kind: "token", delta: "Let me " }),
      ev({ kind: "reset" }),
      ev({ kind: "step", step: step("s1") }),
      ev({ kind: "step", step: step("s1", { status: "done", count: 3 }) }),
      ev({ kind: "citations", citations: [{ messageId: 1, threadId: 2, subject: "S", from: "F", date: 0, snippet: "" }] }),
      ev({ kind: "token", delta: "The quote " }),
      ev({ kind: "token", delta: "is 5M [1]." }),
    ]);
    expect(out.turns[0].answer).toBe("The quote is 5M [1].");
    expect(out.turns[0].steps).toHaveLength(1);
    expect(out.turns[0].steps[0]).toMatchObject({ status: "done", count: 3 });
    expect(out.citations).toHaveLength(1);
    const done = applyChatEvent(out, ev({ kind: "done", turn: turn("t1", { status: "done", answer: "final", elapsedMs: 900 }) }));
    expect(done.turns[0]).toMatchObject({ status: "done", answer: "final", elapsedMs: 900 });
  });

  it("tracks waiting for approval and the decision", () => {
    const waiting = step("a1", {
      tool: "create_reply_draft",
      status: "waiting",
      approval: { preview: { kind: "rsvp", title: "Standup", response: "accepted" }, note: null, approved: null },
    });
    const out = play({ ...emptyChat, chatId: "c1", turns: [turn("t1")] }, [
      ev({ kind: "step", step: waiting }),
      ev({ kind: "status", status: "waiting" }),
    ]);
    expect(out.turns[0].status).toBe("waiting");
    const rejected = play(out, [
      ev({ kind: "status", status: "working" }),
      ev({ kind: "step", step: { ...waiting, status: "rejected", approval: { ...waiting.approval!, approved: false, note: "warmer" } } }),
    ]);
    expect(rejected.turns[0].status).toBe("working");
    expect(rejected.turns[0].steps[0].approval).toMatchObject({ approved: false, note: "warmer" });
  });

  it("adopts the local turn of a new chat, and ignores other chats", () => {
    const local: ChatState = { ...emptyChat, turns: [turn("local:1", { chatId: "" })] };
    const out = applyChatEvent(local, ev({ kind: "token", delta: "Hi" }, "t9", "c9"));
    expect(out.chatId).toBe("c9");
    expect(out.turns[0]).toMatchObject({ id: "t9", chatId: "c9", answer: "Hi" });
    expect(applyChatEvent(out, ev({ kind: "token", delta: "x" }, "t1", "other"))).toBe(out);
  });

  it("adopts the reply of assistant_send when no event came first", () => {
    const local: ChatState = { ...emptyChat, turns: [turn("local:1", { chatId: "" })] };
    const out = adoptStarted(local, { chatId: "c2", turnId: "t2", turn: turn("t2", { chatId: "c2" }) });
    expect(out.chatId).toBe("c2");
    expect(out.turns.map((t) => t.id)).toEqual(["t2"]);
    // Events already adopted it: only the chat id is confirmed.
    expect(adoptStarted(out, { chatId: "c2", turnId: "t2", turn: turn("t2") }).turns).toBe(out.turns);
  });
});
