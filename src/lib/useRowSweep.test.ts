import { describe, expect, it } from "vitest";
import type { ThreadSummary } from "../ipc/types";
import type { ListItem } from "./listItems";
import { indexAtOffset, sweptThreadIds } from "./useRowSweep";

const thread = (id: number): ListItem => ({ kind: "thread", thread: { id } as ThreadSummary });
const header = (key: string): ListItem => ({ kind: "header", key, label: key });

// Focus list: 36px date headers between 48px rows.
const items = [header("today"), thread(1), thread(2), header("yesterday"), thread(3)];
const size = (it: ListItem) => (it.kind === "header" ? 36 : 48);

describe("row sweep", () => {
  it("finds the item under a pointer offset across mixed heights", () => {
    expect(indexAtOffset(0, items, size)).toBe(0);
    expect(indexAtOffset(35, items, size)).toBe(0);
    expect(indexAtOffset(36, items, size)).toBe(1);
    expect(indexAtOffset(84, items, size)).toBe(2);
    expect(indexAtOffset(132, items, size)).toBe(3);
    expect(indexAtOffset(170, items, size)).toBe(4);
    expect(indexAtOffset(5000, items, size)).toBe(4);
  });

  it("selects only threads between the two ends, in either direction", () => {
    expect(sweptThreadIds(items, 1, 4)).toEqual([1, 2, 3]);
    expect(sweptThreadIds(items, 4, 2)).toEqual([2, 3]);
    expect(sweptThreadIds(items, 0, 0)).toEqual([]);
  });
});
