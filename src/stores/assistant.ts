import { create } from "zustand";
import { call } from "../ipc/commands";
import { errorMessage } from "../ipc/errors";
import type { AskCitation, AssistantEvent, AssistantTurn } from "../ipc/types";
import { queryClient } from "../queries/client";

export const assistantChatsKey = ["assistant", "chats"] as const;

/** A turn sent but not yet acknowledged carries a local id until its first event or reply. */
const LOCAL = "local:";

export interface ChatState {
  /** null = a new chat that has no id yet. */
  chatId: string | null;
  turns: AssistantTurn[];
  citations: AskCitation[];
  /** Reasoning streamed per turn, shown as a faint line while it works. */
  reasoning: Record<string, string>;
}

export const emptyChat: ChatState = { chatId: null, turns: [], citations: [], reasoning: {} };

function localTurn(question: string, accountModel = ""): AssistantTurn {
  return {
    id: `${LOCAL}${Date.now()}`,
    chatId: "",
    question,
    steps: [],
    answer: "",
    status: "working",
    error: null,
    model: accountModel,
    startedAt: Date.now(),
    elapsedMs: 0,
  };
}

/**
 * Apply one `ai:chat` event. Pure, so the stream can be replayed in tests.
 * Events for another chat are ignored; the first event of a just-sent turn
 * adopts the local placeholder (and, for a new chat, its id).
 */
export function applyChatEvent(state: ChatState, ev: AssistantEvent): ChatState {
  const pending = state.turns[state.turns.length - 1];
  const adoptable = pending?.id.startsWith(LOCAL) ?? false;
  if (state.chatId !== ev.chatId && !(state.chatId === null && adoptable)) return state;

  let index = state.turns.findIndex((t) => t.id === ev.turnId);
  let turns = state.turns;
  if (index < 0) {
    if (!adoptable) return state;
    index = turns.length - 1;
    turns = turns.map((t, i) => (i === index ? { ...t, id: ev.turnId, chatId: ev.chatId } : t));
  }
  const chatId = ev.chatId;
  const turn = turns[index];
  const put = (next: AssistantTurn): ChatState => ({
    ...state,
    chatId,
    turns: turns.map((t, i) => (i === index ? next : t)),
  });

  switch (ev.kind) {
    case "token":
      return put({ ...turn, answer: turn.answer + ev.delta });
    case "reset":
      return put({ ...turn, answer: "" });
    case "reasoning":
      return {
        ...put(turn),
        reasoning: { ...state.reasoning, [ev.turnId]: (state.reasoning[ev.turnId] ?? "") + ev.delta },
      };
    case "step": {
      const at = turn.steps.findIndex((s) => s.id === ev.step.id);
      const steps = at < 0 ? [...turn.steps, ev.step] : turn.steps.map((s, i) => (i === at ? ev.step : s));
      return put({ ...turn, steps });
    }
    case "status":
      return put({ ...turn, status: ev.status });
    case "citations":
      return { ...put(turn), citations: ev.citations };
    case "done":
      return put(ev.turn);
  }
}

/** Settle a turn's local id once `assistant_send` replies (events may not have come yet). */
export function adoptStarted(state: ChatState, started: { chatId: string; turnId: string; turn: AssistantTurn }): ChatState {
  if (state.turns.some((t) => t.id === started.turnId)) return { ...state, chatId: started.chatId };
  const last = state.turns[state.turns.length - 1];
  if (!last?.id.startsWith(LOCAL)) return state;
  return {
    ...state,
    chatId: started.chatId,
    turns: [...state.turns.slice(0, -1), { ...started.turn, steps: last.steps, answer: last.answer }],
  };
}

/** The newest turn, if any. */
const lastOf = <T,>(xs: T[]): T | undefined => xs[xs.length - 1];

export function isBusy(turn: AssistantTurn | undefined) {
  return turn?.status === "working" || turn?.status === "waiting";
}

interface AssistantStore extends ChatState {
  loading: boolean;
  /** Why the last send failed (no AI configured, already working...). */
  sendError: string | null;
  open: (chatId: string | null) => Promise<void>;
  send: (text: string, accountId: number | null) => Promise<void>;
  stop: () => Promise<void>;
  decide: (turnId: string, stepId: string, approve: boolean, note?: string) => Promise<void>;
  apply: (ev: AssistantEvent) => void;
}

export const useAssistant = create<AssistantStore>((set, get) => ({
  ...emptyChat,
  loading: false,
  sendError: null,

  open: async (chatId) => {
    if (chatId === null) {
      set({ ...emptyChat, loading: false, sendError: null });
      return;
    }
    set({ chatId, turns: [], citations: [], reasoning: {}, loading: true, sendError: null });
    try {
      const detail = await call("assistant_get", { chatId });
      // The user may have moved on while it loaded.
      if (get().chatId !== chatId) return;
      set({ turns: detail.turns, citations: detail.citations, loading: false });
    } catch (e) {
      if (get().chatId === chatId) set({ loading: false, sendError: errorMessage(e) });
    }
  },

  send: async (text, accountId) => {
    const question = text.trim();
    if (!question || isBusy(lastOf(get().turns))) return;
    const chatId = get().chatId;
    set({ turns: [...get().turns, localTurn(question)], sendError: null });
    try {
      const started = await call("assistant_send", { chatId, text: question, accountId });
      set(adoptStarted(get(), started));
      void queryClient.invalidateQueries({ queryKey: assistantChatsKey });
    } catch (e) {
      // Nothing started: take the question back out and say why.
      set({
        turns: get().turns.filter((t) => !t.id.startsWith(LOCAL)),
        sendError: errorMessage(e),
      });
    }
  },

  stop: async () => {
    const last = lastOf(get().turns);
    if (!last || !isBusy(last) || last.id.startsWith(LOCAL)) return;
    await call("assistant_stop", { turnId: last.id }).catch(() => {});
  },

  decide: async (turnId, stepId, approve, note) => {
    await call("assistant_decide", { turnId, stepId, approve, note: note ?? null });
  },

  apply: (ev) => {
    const next = applyChatEvent(get(), ev);
    if (next !== get()) set(next);
    if (ev.kind === "done") void queryClient.invalidateQueries({ queryKey: assistantChatsKey });
  },
}));
