// The assistant in the browser mock: a scripted agent run over the mock
// mailbox. It searches, reads the best match, stops on an approval card when
// asked to draft, reply or archive, revises once after a rejection, and
// streams a cited answer. Nothing here calls a model.

import { emitMockEvent } from "./mockEvents";
import type {
  ApprovalPreview,
  AskCitation,
  AssistantChat,
  AssistantChatDetail,
  AssistantEvent,
  AssistantStarted,
  AssistantStep,
  AssistantTurn,
} from "./types";

export interface MockAssistantDeps {
  /** The mock "Ask" retrieval: a grounded answer and its sources. */
  ask: (question: string, accountId: number | null) => { answer: string; citations: AskCitation[]; query: string };
  /** Save a draft in the mock mailbox; returns its id. */
  saveReply: (citation: AskCitation, body: string) => number;
  /** Archive threads in the mock mailbox. */
  archive: (threadIds: number[]) => void;
}

interface ChatRecord {
  chat: AssistantChat;
  turns: AssistantTurn[];
  citations: AskCitation[];
}

type Decision = { approve: boolean; note: string | null };

const MODEL = "openai/gpt-6-luna";

export function createMockAssistant(deps: MockAssistantDeps) {
  const chats = new Map<string, ChatRecord>();
  const timers = new Map<string, Set<ReturnType<typeof setTimeout>>>();
  const waiting = new Map<string, (d: Decision) => void>();
  let seq = 0;
  const newId = (p: string) => `${p}${Date.now().toString(36)}${(seq++).toString(36)}`;

  const sleep = (turnId: string, ms: number) =>
    new Promise<void>((resolve, reject) => {
      const set = timers.get(turnId);
      if (!set) return reject(new Error("stopped"));
      const t = setTimeout(() => {
        set.delete(t);
        resolve();
      }, ms);
      set.add(t);
    });

  type EventBody = AssistantEvent extends infer E ? (E extends AssistantEvent ? Omit<E, "chatId" | "turnId"> : never) : never;
  function emit(rec: ChatRecord, turn: AssistantTurn, ev: EventBody) {
    emitMockEvent("ai:chat", { chatId: rec.chat.id, turnId: turn.id, ...ev } as AssistantEvent);
  }

  function putStep(rec: ChatRecord, turn: AssistantTurn, step: AssistantStep) {
    const at = turn.steps.findIndex((s) => s.id === step.id);
    if (at < 0) turn.steps.push(step);
    else turn.steps[at] = step;
    emit(rec, turn, { kind: "step", step: { ...step } });
  }

  function step(tool: string, args: Record<string, unknown>, target: string | null): AssistantStep {
    return {
      id: newId("call_"),
      tool,
      args,
      status: "running",
      target,
      count: null,
      output: null,
      error: null,
      approval: null,
      draftId: null,
      threadId: null,
      startedAt: Date.now(),
      endedAt: null,
    };
  }

  async function approval(rec: ChatRecord, turn: AssistantTurn, s: AssistantStep, preview: ApprovalPreview) {
    s.status = "waiting";
    s.approval = { preview, note: null, approved: null };
    putStep(rec, turn, s);
    turn.status = "waiting";
    emit(rec, turn, { kind: "status", status: "waiting" });
    const waitStart = Date.now();
    const decision = await new Promise<Decision>((resolve) => waiting.set(`${turn.id}/${s.id}`, resolve));
    turn.startedAt += Date.now() - waitStart; // waiting is not work
    turn.status = "working";
    emit(rec, turn, { kind: "status", status: "working" });
    s.approval = { ...s.approval!, approved: decision.approve, note: decision.note };
    return decision;
  }

  async function stream(rec: ChatRecord, turn: AssistantTurn, text: string) {
    const words = text.split(/(?<=\s)/);
    for (let i = 0; i < words.length; i += 3) {
      const delta = words.slice(i, i + 3).join("");
      turn.answer += delta;
      emit(rec, turn, { kind: "token", delta });
      await sleep(turn.id, 34);
    }
  }

  async function run(rec: ChatRecord, turn: AssistantTurn, question: string) {
    const accountId = rec.chat.accountId;
    const found = deps.ask(question, accountId);

    const search = step("search_inbox", { query: found.query || question }, found.query || question);
    putStep(rec, turn, search);
    await sleep(turn.id, 650);
    for (const c of found.citations) {
      if (!rec.citations.some((x) => x.messageId === c.messageId)) rec.citations.push(c);
    }
    emit(rec, turn, { kind: "citations", citations: [...rec.citations] });
    search.status = "done";
    search.count = found.citations.length;
    search.output = found.citations.map((c, i) => `[${i + 1}] ${c.subject} · ${c.from}`).join("\n") || "No results.";
    search.endedAt = Date.now();
    putStep(rec, turn, search);

    // A follow-up ("draft a reply") is about what the chat already found.
    const top = found.citations[0] ?? rec.citations[0];
    if (found.citations[0]) {
      const read = step("read_email", { n: rec.citations.indexOf(top) + 1 }, top.subject);
      putStep(rec, turn, read);
      await sleep(turn.id, 550);
      read.status = "done";
      read.output = `${top.from}: ${top.snippet}`;
      read.endedAt = Date.now();
      putStep(rec, turn, read);
    }

    const n = top ? rec.citations.indexOf(top) + 1 : 0;
    const wantsReply = /\b(draft|reply|respond|answer him|answer her)\b|trả lời|soạn/i.test(question);
    const wantsArchive = /\barchive\b|lưu trữ/i.test(question);

    if (top && wantsReply) {
      let body = `Hi ${top.from.split(" ")[0]},\n\nThanks for your message about "${top.subject}". That works for us, let's go ahead.\n\nBest regards`;
      for (let attempt = 0; attempt < 2; attempt++) {
        const s = step("create_reply_draft", { message_id: top.messageId, body }, top.subject);
        const d = await approval(rec, turn, s, {
          kind: "draft",
          to: [top.from],
          cc: [],
          subject: top.subject.startsWith("Re:") ? top.subject : `Re: ${top.subject}`,
          body,
          replyTo: top.subject,
          draftId: null,
        });
        if (d.approve) {
          s.status = "running";
          putStep(rec, turn, s);
          await sleep(turn.id, 400);
          s.status = "done";
          s.draftId = deps.saveReply(top, body);
          s.threadId = top.threadId;
          s.output = JSON.stringify({ draft_id: s.draftId, status: "reply saved to Drafts in comail (not sent)" });
          s.endedAt = Date.now();
          putStep(rec, turn, s);
          await stream(rec, turn, `I saved a reply to ${top.from} in Drafts [${n}]. It isn't sent; open it to review and send when you're ready.`);
          return;
        }
        s.status = "rejected";
        s.endedAt = Date.now();
        putStep(rec, turn, s);
        if (attempt === 0 && d.note) {
          body = `Hi ${top.from.split(" ")[0]},\n\n${d.note.charAt(0).toUpperCase()}${d.note.slice(1)}.\n\nBest regards`;
          await sleep(turn.id, 500);
          continue;
        }
        await stream(rec, turn, "Okay, I didn't save anything. Tell me what you'd like the reply to say.");
        return;
      }
    }

    if (top && wantsArchive) {
      const ids = found.citations.slice(0, 3).map((c) => c.threadId);
      const s = step("modify_threads", { thread_ids: ids, action: "archive" }, null);
      const d = await approval(rec, turn, s, {
        kind: "threads",
        action: "archive",
        target: null,
        until: null,
        threads: found.citations.slice(0, 3).map((c) => ({ subject: c.subject, from: c.from })),
      });
      s.endedAt = Date.now();
      if (d.approve) {
        deps.archive(ids);
        s.status = "done";
        s.output = JSON.stringify({ status: "done", threads: ids.length });
        putStep(rec, turn, s);
        await stream(rec, turn, `Archived ${ids.length} conversation${ids.length === 1 ? "" : "s"}.`);
      } else {
        s.status = "rejected";
        putStep(rec, turn, s);
        await stream(rec, turn, "Okay, I left them in your inbox.");
      }
      return;
    }

    // Renumber the mock answer's [i] to the chat's citation numbers.
    const answer = found.answer.replace(/\[(\d+)\]/g, (_, i) => {
      const c = found.citations[Number(i) - 1];
      return c ? `[${rec.citations.indexOf(c) + 1}]` : `[${i}]`;
    });
    await stream(rec, turn, answer);
  }

  function finish(rec: ChatRecord, turn: AssistantTurn, status: AssistantTurn["status"]) {
    if (!timers.has(turn.id)) return;
    timers.get(turn.id)!.forEach(clearTimeout);
    timers.delete(turn.id);
    for (const key of [...waiting.keys()]) if (key.startsWith(`${turn.id}/`)) waiting.delete(key);
    turn.status = status;
    for (const s of turn.steps) if (s.status === "running" || s.status === "waiting") s.status = "stopped";
    turn.elapsedMs = Date.now() - turn.startedAt;
    rec.chat.updatedAt = Date.now();
    emit(rec, turn, { kind: "done", turn: structuredClone(turn) });
  }

  return {
    send(chatId: string | null, text: string, accountId: number | null): AssistantStarted {
      const question = text.trim();
      if (!question) throw new Error("empty message");
      let rec = chatId ? chats.get(chatId) : undefined;
      if (chatId && !rec) throw new Error(`chat ${chatId} not found`);
      if (rec?.turns.some((t) => t.status === "working" || t.status === "waiting")) {
        throw new Error("The assistant is still working on the last message.");
      }
      if (!rec) {
        const now = Date.now();
        const line = question.split("\n")[0];
        rec = {
          chat: {
            id: newId("chat_"),
            title: line.length > 60 ? `${line.slice(0, 60).trimEnd()}…` : line,
            accountId,
            createdAt: now,
            updatedAt: now,
          },
          turns: [],
          citations: [],
        };
        chats.set(rec.chat.id, rec);
      }
      const turn: AssistantTurn = {
        id: newId("turn_"),
        chatId: rec.chat.id,
        question,
        steps: [],
        answer: "",
        status: "working",
        error: null,
        model: MODEL,
        startedAt: Date.now(),
        elapsedMs: 0,
      };
      rec.turns.push(turn);
      rec.chat.updatedAt = Date.now();
      timers.set(turn.id, new Set());
      const record = rec;
      // Start on the next tick so the caller hears the reply first, as with Tauri.
      setTimeout(() => {
        run(record, turn, question).then(
          () => finish(record, turn, "done"),
          () => {}, // stopped
        );
      }, 0);
      return { chatId: rec.chat.id, turnId: turn.id, turn: structuredClone(turn) };
    },

    stop(turnId: string) {
      for (const rec of chats.values()) {
        const turn = rec.turns.find((t) => t.id === turnId);
        if (turn) finish(rec, turn, "stopped");
      }
    },

    decide(turnId: string, stepId: string, approve: boolean, note: string | null) {
      const resolve = waiting.get(`${turnId}/${stepId}`);
      if (!resolve) throw new Error("nothing is waiting for that approval");
      waiting.delete(`${turnId}/${stepId}`);
      resolve({ approve, note: note?.trim() || null });
    },

    list(): AssistantChat[] {
      return [...chats.values()].map((r) => ({ ...r.chat })).sort((a, b) => b.updatedAt - a.updatedAt);
    },

    get(chatId: string): AssistantChatDetail {
      const rec = chats.get(chatId);
      if (!rec) throw new Error(`chat ${chatId} not found`);
      return structuredClone({ chat: rec.chat, turns: rec.turns, citations: rec.citations });
    },

    rename(chatId: string, title: string) {
      const rec = chats.get(chatId);
      if (rec && title.trim()) rec.chat.title = title.trim();
    },

    remove(chatId: string) {
      const rec = chats.get(chatId);
      if (!rec) return;
      for (const t of rec.turns) finish(rec, t, "stopped");
      chats.delete(chatId);
    },
  };
}
