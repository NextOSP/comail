import { expect, it, vi } from "vitest";
import { mockInvoke } from "./mock";
import type { SaveDraftArgs, ThreadDetail, ThreadPage } from "./types";

it("sends an autosaved draft from the newly selected mock account", async () => {
  vi.useFakeTimers();
  const invoke = async (command: Parameters<typeof mockInvoke>[0], args: unknown) => {
    const result = mockInvoke(command, args);
    await vi.advanceTimersByTimeAsync(75);
    return result;
  };
  try {
    const args: SaveDraftArgs = {
      draftId: null,
      accountId: 1,
      to: [],
      cc: [],
      bcc: [],
      subject: "Sender switch regression",
      bodyText: "Draft body",
      bodyHtml: null,
      mode: "new",
      inReplyToMessageId: null,
      attachments: [],
    };
    const created = await invoke("save_draft", { args });
    expect(created).toMatchObject({ draftId: expect.any(Number) });
    if (!created || typeof created !== "object" || !("draftId" in created)
        || typeof created.draftId !== "number") throw new Error("Missing draft ID");
    const { draftId } = created;
    const moved = { ...args, draftId, accountId: 2 };
    expect(await invoke("save_draft", { args: moved })).toEqual({ draftId });
    expect(await invoke("get_draft", { draftId })).toEqual(moved);

    const queue = { args: { draftId, sendAt: Date.now() + 1000 } };
    const receipt = await invoke("queue_send", queue);
    expect(await invoke("queue_send", queue)).toEqual(receipt);
    await expect(mockInvoke("save_draft", { args: moved })).rejects.toThrow("queued");
    expect(await invoke("reopen_draft", { draftId })).toEqual(moved);
    expect(await invoke("save_draft", { args: moved })).toEqual({ draftId });
    expect(await invoke("queue_send", queue)).not.toEqual(receipt);
    await vi.advanceTimersByTimeAsync(1000);

    const page = await invoke("list_threads", { view: "sent", accountId: 2 }) as ThreadPage;
    const thread = page.threads.find((summary) => summary.subject === args.subject);
    if (!thread) throw new Error("Sent thread missing from selected account");
    const detail = await invoke("get_thread", { threadId: thread.id }) as ThreadDetail;
    expect(detail.messages).toMatchObject([{ id: draftId, accountId: 2, isDraft: false }]);
    await expect(mockInvoke("save_draft", { args: moved })).rejects.toThrow("not found");
    await expect(mockInvoke("queue_send", queue)).rejects.toThrow("not found");
  } finally {
    vi.useRealTimers();
  }
});

it("lists a reply under Drafts while keeping the original conversation in the inbox", async () => {
  const [parent] = (await mockInvoke("list_threads", { view: "inbox", accountId: 1 }) as ThreadPage).threads;
  const detail = await mockInvoke("get_thread", { threadId: parent.id }) as ThreadDetail;
  const original = detail.messages.find((msg) => !msg.isDraft);
  if (!original) throw new Error("Test inbox has no original message");
  const args: SaveDraftArgs = {
    draftId: null, accountId: 1, mode: "reply", subject: "Draft reply",
    to: [original.from], cc: [], bcc: [], bodyText: "Reply text", inReplyToMessageId: original.id,
    attachments: [],
  };
  const { draftId } = await mockInvoke("save_draft", { args }) as { draftId: number };
  try {
    for (const view of ["drafts", "inbox"]) {
      const page = await mockInvoke("list_threads", { view, accountId: 1 }) as ThreadPage;
      expect(page.threads.map((thread) => thread.id)).toContain(parent.id);
    }
  } finally {
    await mockInvoke("delete_draft", { draftId });
  }
});
