import { expect, it } from "vitest";
import { useUi } from "../stores/ui";
import { openWaitingMailto, receiveMailtos } from "./mailtoQueue";
import { mockInvoke } from "../ipc/mock";
import type { ThreadDetail, ThreadPage } from "../ipc/types";

it("keeps links in order while a dirty inline reply is open", async () => {
  const list = await mockInvoke("list_threads", { view: "inbox", limit: 1 }) as ThreadPage;
  const thread = await mockInvoke("get_thread", { threadId: list.threads[0].id }) as ThreadDetail;
  const reply = { mode: "reply" as const, replyTo: thread.messages[0] };
  useUi.getState().openComposer(reply);
  useUi.getState().set({ composerDirty: true });
  try {
    receiveMailtos(["https://example.org", "mailto:first@example.org?subject=First", "mailto:second@example.org"]);
    expect(useUi.getState().composer).toBe(reply);
    expect(useUi.getState().composerConfirmOpen).toBe(false);
    useUi.getState().closeComposer();
    openWaitingMailto();
    expect(useUi.getState().composer?.initial).toMatchObject({ to: [{ email: "first@example.org" }], subject: "First" });
    useUi.getState().closeComposer();
    openWaitingMailto();
    expect(useUi.getState().composer?.initial?.to?.[0].email).toBe("second@example.org");
    useUi.getState().closeComposer();
    openWaitingMailto();
    expect(useUi.getState().composer).toBeNull();
  } finally {
    useUi.getState().closeComposer();
  }
});
