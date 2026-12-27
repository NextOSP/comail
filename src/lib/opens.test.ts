import { afterAll, beforeAll, expect, it } from "vitest";
import i18n from "../i18n";
import { savedComposer } from "../stores/ui";
import type { SaveDraftArgs } from "../ipc/types";
import { opensLine } from "./opens";

const now = new Date(2026, 11, 27, 18, 0).getTime();
let language: string;
beforeAll(async () => {
  language = i18n.language;
  await i18n.changeLanguage("en");
});
afterAll(() => i18n.changeLanguage(language).then(() => {}));

it("says nothing about a message that wasn't tracked", () => {
  expect(opensLine(null, now)).toBeNull();
  expect(opensLine(undefined, now)).toBeNull();
});

it("only ever says probably", () => {
  expect(opensLine({ first: null, last: null, count: 0 }, now)?.text).toBe("Not opened yet");
  const today = new Date(2026, 11, 27, 14, 20).getTime();
  const once = opensLine({ first: today, last: today, count: 1 }, now)!;
  expect(once.text).toMatch(/^Probably opened, 0?2:20|^Probably opened, 14:20/);
  expect(once.title).not.toContain("\n");
  const earlier = opensLine({ first: today - 3 * 86_400_000, last: today, count: 3 }, now)!;
  expect(earlier.text).toMatch(/24/);
  expect(earlier.title).toContain("3 times");
});

it("keeps a draft's own choice when it is opened again", () => {
  const draft: SaveDraftArgs = {
    draftId: 1, accountId: 1, to: [], cc: [], bcc: [], subject: "", bodyText: "", mode: "new",
    inReplyToMessageId: null, attachments: [],
  };
  for (const trackOpens of [true, false, null, undefined]) {
    expect(savedComposer({ ...draft, trackOpens }).trackOpens).toBe(trackOpens);
  }
});
