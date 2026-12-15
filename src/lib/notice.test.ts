import { describe, expect, it } from "vitest";
import noticeFile from "../../NOTIFICATION.md?raw";
import { isNewNotice, parseNotice } from "./notice";

describe("parseNotice", () => {
  it("reads the front matter, title and body", () => {
    const n = parseNotice(
      "---\nid: rename-1\nuntil: 2027-01-31\nlink: https://example.com/x\n---\n\n# Big **news**\n\nWe are\nmoving. See [the post](https://example.com).\n\nMore soon.",
    );
    expect(n).toEqual({
      id: "rename-1",
      title: "Big news",
      body: "We are moving. See the post. More soon.",
      link: "https://example.com/x",
      until: "2027-01-31",
    });
  });

  it("works without front matter, and ignores unsafe links", () => {
    const a = parseNotice("# Hello\n\nWorld", "linux");
    const b = parseNotice("# Hello\n\nWorld!", "linux");
    expect(a?.title).toBe("Hello");
    expect(a?.id).not.toBe(b?.id);
    expect(parseNotice("---\nlink: javascript:alert(1)\n---\n# Hi")?.link).toBeUndefined();
    expect(parseNotice("Just a line")).toMatchObject({ title: "Just a line", body: "" });
    expect(parseNotice("   ")).toBeNull();
  });

  it("shows a platform section only on that platform", () => {
    const md = "# T\n\nFor all.\n\n## macOS\n\nMac only.\n\n## Windows\n\nWindows only.\n\n## Also\n\nEveryone again.";
    expect(parseNotice(md, "macos")?.body).toBe("For all. Mac only. Everyone again.");
    expect(parseNotice(md, "windows")?.body).toBe("For all. Windows only. Everyone again.");
    expect(parseNotice(md, "linux")?.body).toBe("For all. Everyone again.");
  });

  it("parses the published NOTIFICATION.md", () => {
    expect(parseNotice(noticeFile, "macos")?.body).toContain("Always Allow");
    expect(parseNotice(noticeFile, "windows")?.body).not.toContain("Always Allow");
    const n = parseNotice(noticeFile, "windows");
    expect(n?.title).toBe("Comail is becoming Slim Email");
    expect(n?.body).toContain("replaces Comail with Slim Email");
    expect(parseNotice(noticeFile, "macos")?.body).not.toContain("Apps list");
    expect(n?.id).toBe("slim-email-rename-2026-12-b");
  });
});

describe("isNewNotice", () => {
  const notice = { id: "a", title: "T", body: "", until: "2027-01-31" };
  it("shows a notice once, and not after its last day", () => {
    expect(isNewNotice(notice, null, new Date(2026, 11, 14))).toBe(true);
    expect(isNewNotice(notice, "a", new Date(2026, 11, 14))).toBe(false);
    expect(isNewNotice(notice, "older", new Date(2027, 0, 31, 23))).toBe(true);
    expect(isNewNotice(notice, null, new Date(2027, 1, 1))).toBe(false);
  });
});
