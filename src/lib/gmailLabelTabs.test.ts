import { describe, expect, it } from "vitest";
import type { Account, FolderInfo, Label } from "../ipc/types";
import { gmailLabelFolders } from "./gmailLabelTabs";
import { activeInboxTabKey, inboxNavTab, inboxTabOrder } from "./splitOrder";

const gmail: Account = { id: 2, provider: "gmail", email: "test@example.com", displayName: null, authKind: "oauth2", syncState: "idle" };
const imap: Account = { ...gmail, id: 1, provider: "imap" };
const folder = (id: number, name: string, accountId = 2, role: string | null = null): FolderInfo =>
  ({ id, imapName: name, displayName: name, accountId, role, delimiter: "/" });
const receipts = folder(12, "Work/Receipts");
const invoices = folder(9, "Invoices");
const folders = [
  receipts, folder(7, "All Mail", 2, "archive"), folder(8, "[Gmail]/Important"), invoices,
  folder(10, "Inbox", 2, "inbox"), folder(11, "Other account", 1), folder(13, "Other Gmail", 3),
  folder(14, "[Google Mail]/Starred"),
];
const marketing: Label = { id: 12, name: "Marketing", isAuto: true, color: "#fff", keyword: "marketing", position: 0 };

describe("Gmail label tabs", () => {
  it("uses only selectable account-specific user labels, keeping full nested names", () => {
    expect(gmailLabelFolders(true, 2, [imap, gmail], folders)).toEqual([invoices, receipts]);
    expect(gmailLabelFolders(true, null, [gmail], folders)).toEqual([invoices, receipts]);
  });

  it("leaves defaults alone with the setting off, for non-Gmail, unified mail or missing labels", () => {
    expect(gmailLabelFolders(false, 2, [gmail], folders)).toEqual([]);
    expect(gmailLabelFolders(true, 1, [imap, gmail], folders)).toEqual([]);
    expect(gmailLabelFolders(true, null, [imap, gmail], folders)).toEqual([]);
    expect(gmailLabelFolders(true, 2, [gmail], undefined)).toEqual([]);
    expect(inboxTabOrder([], [marketing], true).map((item) => item.kind)).toEqual(["important", "label", "other"]);
  });

  it("swaps out Comail categories and keeps folder identities separate from local labels", () => {
    const names = { important: "Important", other: "Other" };
    const customSplit = { id: 12, name: "Custom split", position: 1, query: {} };
    const tabs = inboxTabOrder([customSplit], [marketing], true, [receipts]).map((item) => inboxNavTab(item, names));
    expect(tabs.map((tab) => tab.name)).toEqual(["Important", "Custom split", "Work/Receipts", "Other"]);
    expect(tabs[2]).toEqual({ key: "f12", name: "Work/Receipts", folderId: 12 });
    expect(activeInboxTabKey(null, null, 12)).toBe(tabs[2].key);
    expect(activeInboxTabKey(12, null)).toBe("s12");
    expect(activeInboxTabKey(null, 12)).toBe("l12");
  });
});
