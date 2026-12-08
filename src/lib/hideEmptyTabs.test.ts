import { describe, expect, it } from "vitest";
import type { TabTotals } from "../ipc/types";
import { visibleInboxTabs } from "./hideEmptyTabs";

const tabs = [
  { key: "important", splitId: -1 },
  { key: "s3", splitId: 3 },
  { key: "l7", labelId: 7 },
  { key: "other", splitId: -2 },
];
const totals = { important: 4, other: 0, splits: { "3": 0 }, labels: { "7": 2 } } as unknown as TabTotals;

describe("visibleInboxTabs", () => {
  it("hides marked tabs only while they're empty", () => {
    expect(visibleInboxTabs(tabs, ["s3", "l7", "other"], totals, "important").map((t) => t.key)).toEqual([
      "important",
      "l7",
    ]);
  });

  it("keeps the open tab and everything when nothing is marked", () => {
    expect(visibleInboxTabs(tabs, ["s3"], totals, "s3")).toHaveLength(4);
    expect(visibleInboxTabs(tabs, [], totals, null)).toHaveLength(4);
    expect(visibleInboxTabs(tabs, ["s3"], undefined, null)).toHaveLength(4);
  });
});
