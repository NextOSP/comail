import { expect, it, vi } from "vitest";
import { call } from "./commands";
import { errorMessage, parseError } from "./errors";
import { setLanguage } from "../i18n";
import spanishErrors from "../i18n/locales/es/errors.json";

vi.mock(import("./mock"), async (original) => ({ ...await original(), MOCK_MODE: true }));

it("repairs a demo OAuth account and validates an attachment before opening it", async () => {
  const accounts = await call("list_accounts", {});
  const oauth = accounts.find(a => a.provider === "gmail")!;
  expect(await call("reauth_account", { accountId: oauth.id })).toMatchObject({ id: oauth.id, syncState: "idle" });
  const password = accounts.find(a => a.provider === "imap")!;
  await expect(call("reauth_account", { accountId: password.id })).rejects.toThrow("not an oauth provider");
  const list = await call("list_threads", { view: "all", limit: 100 });
  const summary = list.threads.find(t => t.hasAttachments)!;
  const detail = await call("get_thread", { threadId: summary.id });
  const file = detail.messages.flatMap(m => m.attachments)[0];
  await expect(call("open_attachment", { attachmentId: file.id })).resolves.toBeUndefined();
  await expect(call("open_attachment", { attachmentId: -1 })).rejects.toThrow("attachment not found");
});

it("expedites a scheduled send exactly once", async () => {
  const { draftId } = await call("save_draft", { args: { draftId: null, accountId: 1,
    to: [{ email: "recipient@example.test", name: null }], cc: [], bcc: [], mode: "new",
    subject: "Mock immediate send test", bodyText: "Test", inReplyToMessageId: null, attachments: [] } });
  const { actionId } = await call("queue_send", { args: { draftId, sendAt: Date.now() + 60_000 } });
  expect(await call("send_now", { actionId })).toEqual({ sent: true });
  expect(await call("send_now", { actionId })).toEqual({ sent: false });
  expect(await call("cancel_send", { actionId })).toEqual({ cancelled: false });
  const sent = await call("list_threads", { view: "sent", accountId: 1 });
  expect(sent.threads.filter(t => t.subject === "Mock immediate send test")).toHaveLength(1);
});

it("round-trips protected AI settings without replacing unrelated preferences", async () => {
  const start = await call("get_settings", {});
  const path = "synthetic-settings.json";
  const password = "test-fixture";
  try {
    await call("export_settings", { path, kind: "ai", includeSecrets: true, password });
    const locked = await call("inspect_settings_file", { path, password: null });
    expect(locked).toMatchObject({ kind: "ai", encrypted: true, settingCount: null, secretNames: null });
    await expect(call("inspect_settings_file", { path, password: "wrong" })).rejects.toThrow("wrong_password");
    const unlocked = await call("inspect_settings_file", { path, password });
    expect(unlocked.secretNames).toContain("aiApiKey");
    await call("set_settings", { settings: { ...start, aiModel: "temporary", zoomPercent: 180 } });
    const applied = await call("import_settings", { path, password, includeSecrets: false });
    expect(applied).toEqual({ kind: "ai", settingsApplied: unlocked.settingCount, secretsApplied: 0 });
    expect(await call("get_settings", {})).toMatchObject({ aiModel: start.aiModel, zoomPercent: 180 });
  } finally {
    await call("set_settings", { settings: start });
  }
});

it("assigns distinct label flags to names that normalize to the same keyword", async () => {
  const save = (name: string, id: number | null = null) =>
    call("save_label", { label: { id, name, color: "#555", position: 0 } });
  const first = await save("Review later");
  const second = await save("REVIEW_later");
  expect(first.keyword).toBe("Review_later");
  expect(second.keyword).toBe("REVIEW_later_2");
  expect((await save("Renamed review", second.id)).keyword).toBe(second.keyword);
});

it("shows the specific translated reason for label, inbox rule, and folder conflicts", async () => {
  const label = { id: null, name: "Translation test", color: "#555", position: 0 };
  const saved = await call("save_label", { label });
  const split = { id: null, name: label.name, position: 0, countAll: false, query: { labelTabId: saved.id } };
  const rule = await call("save_split", { split });
  async function check(failed: Promise<unknown>, key: keyof typeof spanishErrors) {
    const error = await failed.catch((err: unknown) => err);
    expect(parseError(error).messageKey).toBe(key);
    expect(errorMessage(error)).toBe(spanishErrors[key]);
  }
  try {
    await setLanguage("es");
    await check(call("save_label", { label }), "label_name_exists");
    await check(call("save_split", { split }), "label_tab_exists");
    await check(call("delete_split", { splitId: rule.id, expected: { ...rule, name: "Older" } }), "split_rule_changed");
    await check(call("perform_action", { args: { kind: "move", threadIds: [1], params: { targetFolderId: -999 } } }), "move_destination_unavailable");
    expect(errorMessage(new Error("Original diagnostic"))).toBe("Original diagnostic");
  } finally {
    await setLanguage("en");
    await call("delete_split", { splitId: rule.id });
    await call("delete_label", { labelId: saved.id });
  }
});
