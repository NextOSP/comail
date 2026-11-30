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
