import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { call } from "../../ipc/commands";
import type { MessageDetail } from "../../ipc/types";
import { ALL_COMMANDS } from "../../keyboard/commands";
import { runAvailableCommand } from "../../keyboard/registry";
import { queryClient } from "../../queries/client";
import { useUi, type ComposerState } from "../../stores/ui";
import { openConversationDraft } from "../thread/ConversationScreen";
import { afterQueued, showSendUndo } from "./Composer";

vi.mock(import("../../ipc/mock"), async (original) => ({ ...await original(), MOCK_MODE: true }));
vi.mock(import("../../ipc/commands"), { spy: true });

const ui = useUi.getState;

beforeEach(() => {
  vi.useFakeTimers();
  vi.clearAllMocks();
  useUi.setState(useUi.getInitialState(), true);
});

afterEach(() => {
  queryClient.clear();
  vi.clearAllTimers();
  vi.useRealTimers();
  useUi.setState(useUi.getInitialState(), true);
});

async function resolveIpc<T>(result: Promise<T>) {
  await vi.advanceTimersByTimeAsync(75);
  return result;
}

async function replyTarget() {
  const { threads } = await resolveIpc(call("list_threads", { view: "inbox", accountId: 1 }));
  const { messages } = await resolveIpc(call("get_thread", { threadId: threads[0].id }));
  const message = messages.find((candidate) => !candidate.isDraft);
  if (!message) throw new Error("Missing reply target");
  return message;
}

async function queueDraft(subject: string, replyTo?: MessageDetail) {
  const { draftId } = await resolveIpc(call("save_draft", {
    args: {
      draftId: null, accountId: 1, mode: replyTo ? "reply" : "new", subject,
      to: [{ email: "recipient@example.test", name: null }], cc: [], bcc: [],
      bodyText: "Draft text", inReplyToMessageId: replyTo?.id ?? null, attachments: [],
    },
  }));
  const queued = await resolveIpc(call("queue_send", { args: { draftId, sendAt: Date.now() + 10_000 } }));
  return { ...queued, draftId, replyTo };
}

function sendToast({ actionId, dispatchAt, draftId, replyTo }: Awaited<ReturnType<typeof queueDraft>>) {
  showSendUndo({ actionId, dispatchAt, reopen: { draftId, replyTo } });
  const { toasts } = ui();
  const toast = toasts[toasts.length - 1];
  if (!toast?.onAction || !toast.onSecondary) throw new Error("Missing send toast controls");
  return { undo: toast.onAction, sendNow: toast.onSecondary };
}

function keyboardUndo() {
  const command = ALL_COMMANDS.find((candidate) => candidate.id === "undo");
  if (!command) throw new Error("Missing Undo command");
  expect(runAvailableCommand(command)).toBe(true);
}

function startWriting(replyTo?: MessageDetail) {
  const composer: ComposerState = { mode: replyTo ? "reply" : "new", replyTo, initial: { subject: "Current editor" } };
  ui().openComposer(composer);
  ui().set({ composerDirty: true });
  return composer;
}

it("keeps a scheduled send queued when the writer chooses Keep Writing", async () => {
  const replyTo = await replyTarget();
  const queued = await queueDraft("Scheduled message", replyTo);
  const composer = startWriting(replyTo);

  openConversationDraft({ draftId: queued.draftId, copy: false, messages: [replyTo] });
  expect(ui().composerConfirmOpen).toBe(true);
  ui().set({ composerConfirmOpen: false });
  expect(ui().composer).toBe(composer);
  expect(ui().composerDirty).toBe(true);
  ui().closeComposer();
  expect(ui().composer).toBeNull();
  expect(ui().composerDestination).toBeNull();
  expect(call).not.toHaveBeenCalledWith("reopen_draft", { draftId: queued.draftId });
  expect(await resolveIpc(call("send_now", { actionId: queued.actionId }))).toEqual({ sent: true });
});

it("withdraws the scheduled send once when the writer confirms the switch", async () => {
  const replyTo = await replyTarget();
  const queued = await queueDraft("Scheduled message to edit", replyTo);
  const composer = startWriting(replyTo);

  openConversationDraft({ draftId: queued.draftId, copy: false, messages: [replyTo] });
  expect(ui().composer).toBe(composer);
  expect(call).not.toHaveBeenCalledWith("reopen_draft", { draftId: queued.draftId });
  const destination = ui().composerDestination;
  ui().closeComposer(destination);
  ui().closeComposer(destination);
  await vi.advanceTimersByTimeAsync(75);

  expect(vi.mocked(call).mock.calls.filter(([cmd]) => cmd === "reopen_draft")).toEqual([
    ["reopen_draft", { draftId: queued.draftId }],
  ]);
  expect(ui()).toMatchObject({
    composer: { draftId: queued.draftId, replyTo, initial: { subject: "Scheduled message to edit" } },
    editingDraftId: queued.draftId,
    composerDestination: null,
    composerConfirmOpen: false,
  });
});

it("drops the deferred draft request when the editor closes without confirmation", async () => {
  const replyTo = await replyTarget();
  const queued = await queueDraft("Still scheduled", replyTo);
  startWriting(replyTo);

  openConversationDraft({ draftId: queued.draftId, copy: false, messages: [replyTo] });
  expect(ui().composerConfirmOpen).toBe(true);
  ui().closeComposer();
  await vi.advanceTimersByTimeAsync(75);

  expect(call).not.toHaveBeenCalledWith("reopen_draft", { draftId: queued.draftId });
  expect(ui()).toMatchObject({ composer: null, composerDestination: null, composerConfirmOpen: false, editingDraftId: null });
});

it("lets a newer editor win while the draft card's request is loading", async () => {
  const replyTo = await replyTarget();
  const { draftId } = await queueDraft("Slow draft", replyTo);
  ui().openThread(replyTo.threadId);
  openConversationDraft({ draftId, copy: false, messages: [replyTo] });
  const newer: ComposerState = { mode: "new", initial: { subject: "Newer editor" } };
  ui().openComposer(newer);
  await vi.advanceTimersByTimeAsync(75);

  expect(ui().composer).toBe(newer);
  expect(ui().editingDraftId).toBeNull();
  expect(ui().composerDestination).toBeNull();
});

it("undoes the send on the clicked toast and leaves the newer send for keyboard Undo", async () => {
  const replyTo = await replyTarget();
  const first = await queueDraft("First send", replyTo);
  const firstToast = sendToast(first);
  const second = await queueDraft("Second send");
  sendToast(second);

  firstToast.undo();
  await vi.advanceTimersByTimeAsync(150);
  expect(call).toHaveBeenCalledWith("cancel_send", { actionId: first.actionId });
  expect(call).not.toHaveBeenCalledWith("cancel_send", { actionId: second.actionId });
  expect(ui().composer).toMatchObject({ draftId: first.draftId, replyTo });
  expect(ui().lastUndo).toMatchObject({ type: "send", actionId: second.actionId });

  keyboardUndo();
  await vi.advanceTimersByTimeAsync(150);
  expect(call).toHaveBeenCalledWith("cancel_send", { actionId: second.actionId });
  expect(ui().composer?.draftId).toBe(second.draftId);
  expect(ui().lastUndo).toBeNull();
});

it("cancels the send even when Keep Writing declines to reopen its draft", async () => {
  const queued = await queueDraft("Undo without replacing the reply");
  const toast = sendToast(queued);
  const composer = startWriting();

  toast.undo();
  toast.undo();
  await vi.advanceTimersByTimeAsync(150);
  expect(ui().composerConfirmOpen).toBe(true);
  ui().set({ composerConfirmOpen: false });
  expect(ui().composer).toBe(composer);
  expect(vi.mocked(call).mock.calls.filter(([cmd]) => cmd === "cancel_send")).toEqual([
    ["cancel_send", { actionId: queued.actionId }],
  ]);
  expect(call).not.toHaveBeenCalledWith("get_draft", { draftId: queued.draftId });
  expect(ui().lastUndo).toBeNull();
});

it("sends the older toast's message now and keeps the newer keyboard Undo", async () => {
  const first = await queueDraft("Send now");
  const firstToast = sendToast(first);
  const second = await queueDraft("Keep Undo");
  sendToast(second);

  firstToast.sendNow();
  expect(call).toHaveBeenCalledWith("send_now", { actionId: first.actionId });
  expect(ui().lastUndo).toMatchObject({ type: "send", actionId: second.actionId });
  keyboardUndo();
  await vi.advanceTimersByTimeAsync(150);
  expect(ui().composer?.draftId).toBe(second.draftId);
});

it("leaves a newer composer open when a send cancellation finishes", async () => {
  const queued = await queueDraft("Undo from the toast");
  const toast = sendToast(queued);
  toast.undo();
  const newer: ComposerState = { mode: "new", initial: { subject: "New editor" } };
  ui().openComposer(newer);
  await vi.advanceTimersByTimeAsync(150);

  expect(vi.mocked(call).mock.calls.filter(([cmd]) => cmd === "cancel_send")).toEqual([
    ["cancel_send", { actionId: queued.actionId }],
  ]);
  expect(call).not.toHaveBeenCalledWith("get_draft", { draftId: queued.draftId });
  expect(ui().composer).toBe(newer);
});

it("lets a newer draft request finish while an older send cancellation is pending", async () => {
  const queued = await queueDraft("Undo this message");
  const scheduled = await queueDraft("Edit this scheduled message");
  const toast = sendToast(queued);
  toast.undo();
  await vi.advanceTimersByTimeAsync(1);
  openConversationDraft({ draftId: scheduled.draftId, copy: false, messages: [] });
  await vi.advanceTimersByTimeAsync(150);

  expect(call).toHaveBeenCalledWith("cancel_send", { actionId: queued.actionId });
  expect(call).toHaveBeenCalledWith("reopen_draft", { draftId: scheduled.draftId });
  expect(call).not.toHaveBeenCalledWith("get_draft", { draftId: queued.draftId });
  expect(ui().composer?.draftId).toBe(scheduled.draftId);
});

it("Send + done on a scheduled reply archives the conversation right away (#218)", async () => {
  const replyTo = await replyTarget();
  const queued = await queueDraft("Later and done", replyTo);
  afterQueued({
    result: { actionId: queued.actionId, dispatchAt: queued.dispatchAt },
    draftId: queued.draftId,
    replyTo,
    sendAt: Date.now() + 3_600_000,
    markDone: true,
  });
  expect(call).toHaveBeenCalledWith("perform_action", {
    args: { kind: "archive", threadIds: [replyTo.threadId], params: undefined },
  });
});

it("a scheduled reply without Send + done leaves the conversation where it is", async () => {
  const replyTo = await replyTarget();
  const queued = await queueDraft("Later", replyTo);
  afterQueued({
    result: { actionId: queued.actionId, dispatchAt: queued.dispatchAt },
    draftId: queued.draftId,
    replyTo,
    sendAt: Date.now() + 3_600_000,
  });
  expect(call).not.toHaveBeenCalledWith("perform_action", expect.anything());
});
