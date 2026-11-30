import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MessageDetail } from "../ipc/types";
import { call } from "../ipc/commands";
import { forwardBlock, forwardHtml, prepareComposeSource, replyRecipients } from "./composeSource";

vi.mock("../ipc/commands", () => ({ call: vi.fn() }));
const address = (email: string) => ({ name: null, email });
const original: MessageDetail = {
  id: 4, threadId: 2, accountId: 1, from: address("robot@example.test"),
  replyTo: [address("help@example.test"), address("lead@example.test")],
  to: [address("me@example.test"), address("LEAD@example.test"), address("team@example.test")],
  cc: [address("help@example.test"), address("peer@example.test")],
  subject: "Status", date: 1000, isRead: true, isStarred: false, isDraft: false,
  isOutgoing: false, snippet: "short preview", bodyState: "cached", textBody: null,
  htmlBody: '<p>Full original with final line</p><img src="data:image/png;base64,AAAA">',
  automationNote: null, attachments: [], listUnsubscribe: null, listUnsubscribePost: null, via: null,
};

describe("reply and forward source", () => {
  beforeEach(() => vi.resetAllMocks());
  it("honors all Reply-To addresses in manual and proposed replies and deduplicates Reply All", () => {
    const own = new Set(["me@example.test"]);
    expect(replyRecipients(original, false, own)).toEqual({ to: original.replyTo, cc: [] });
    expect(replyRecipients(original, true, own)).toEqual({
      to: [...(original.replyTo ?? []), address("team@example.test")], cc: [address("peer@example.test")],
    });
    expect(replyRecipients({ ...original, replyTo: [] }, false, own).to).toEqual([original.from]);
    const ownReplyTo = [address("me@example.test")];
    expect(replyRecipients({ ...original, replyTo: ownReplyTo }, false, own).to).toEqual(ownReplyTo);
    expect(replyRecipients({ ...original, isOutgoing: true }, false, own).to).toEqual(original.to.slice(1));
  });

  it("recovers unknown legacy headers and stops when they are unavailable", async () => {
    vi.mocked(call).mockResolvedValueOnce(original).mockRejectedValueOnce(new Error("offline"));
    const old = { ...original, replyTo: null };
    expect(await prepareComposeSource(old, false)).toBe(original);
    expect(call).toHaveBeenCalledWith("prepare_compose_source", { messageId: 4, forward: false });
    await expect(prepareComposeSource(old, false)).rejects.toThrow("offline");
    expect(await prepareComposeSource(original, false)).toBe(original);
    expect(call).toHaveBeenCalledTimes(2);
  });

  it("waits for complete content and embedded images, keeping the full HTML-only original", async () => {
    vi.mocked(call).mockResolvedValue(original);
    for (const source of [
      { ...original, bodyState: "fetching" as const },
      { ...original, htmlBody: '<img src="cid:logo">' },
    ]) {
      expect(await prepareComposeSource(source, true)).toBe(original);
    }
    expect(call).toHaveBeenCalledWith("prepare_compose_source", { messageId: 4, forward: true });
    expect(forwardBlock(original)).toContain("Full original with final line");
    expect(forwardBlock(original)).not.toContain("short preview");
    expect(forwardHtml(original)).toContain('src="data:image/png;base64,AAAA"');
    expect(forwardHtml({ ...original, htmlBody: '<img src="https://example.test/beacon" alt="logo">' })).not.toContain("beacon");
    expect(forwardHtml({ ...original, htmlBody: '<td style="color:blue;background:url(https://example.test/beacon)" background="https://example.test/beacon">Text</td>' })).toContain('<td style="color:blue">Text</td>');
  });
});
