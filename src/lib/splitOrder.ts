import type { FolderInfo, Label, SplitRule } from "../ipc/types";

/** One reorderable inbox tab: a custom split or an auto-label tab. */
export type OrderedTab =
  | { kind: "split"; id: number; name: string; position: number; rule: SplitRule }
  | { kind: "label"; id: number; name: string; position: number; label: Label };

export type InboxTabOrderItem =
  | { kind: "important" }
  | OrderedTab
  | { kind: "folder"; id: number; name: string }
  | { kind: "other" };

/**
 * Merge custom splits and auto-label tabs into the single shared order the tab
 * bar and Settings both render.
 *
 * Positions were historically two independent 0-based spaces (splits and
 * auto-labels each starting at 0), which the tab bar showed as "all splits, then
 * all labels". A user reorder now writes ONE dup-free 0..N-1 sequence across
 * both sets (see `reorder_tabs`). So we distinguish the two states by looking
 * for a position shared between the sets: if one exists we are still in the
 * legacy state and keep the grouped default; otherwise we honor the global
 * position, which preserves any interleaving the user set up.
 */
export function mergeTabOrder(
  splits: SplitRule[] | undefined,
  labels: Label[] | undefined,
): OrderedTab[] {
  const splitItems: OrderedTab[] = (splits ?? [])
    .slice()
    .sort((a, b) => a.position - b.position)
    .map((r) => ({ kind: "split", id: r.id, name: r.name, position: r.position, rule: r }));
  const labelItems: OrderedTab[] = (labels ?? [])
    .filter((l) => l.isAuto)
    .sort((a, b) => a.position - b.position)
    .map((l) => ({ kind: "label", id: l.id, name: l.name, position: l.position, label: l }));

  const collides = splitItems.some((s) => labelItems.some((l) => l.position === s.position));
  if (collides) return [...splitItems, ...labelItems];
  return [...splitItems, ...labelItems].sort((a, b) => a.position - b.position);
}

/**
 * Position for a newly created split: one past the highest position across
 * custom splits and auto-label tabs. Using a plain count (`splits.length`)
 * could land on a position an auto label already holds once positions have
 * gaps, and a single collision flips `mergeTabOrder` back to the legacy
 * grouped order, scrambling the user's arrangement.
 */
export function nextTabPosition(
  splits: SplitRule[] | undefined,
  labels: Label[] | undefined,
): number {
  const positions = [
    ...(splits ?? []).map((s) => s.position),
    ...(labels ?? []).filter((l) => l.isAuto).map((l) => l.position),
  ];
  return positions.length === 0 ? 0 : Math.max(...positions) + 1;
}

/** Complete inbox tab order shared by rendering, direct hotkeys, and cycling.
 *  Rules that route their matches into an existing tab (a non-null `target`)
 *  own no tab of their own, so they are excluded here; Settings lists them via
 *  `mergeTabOrder` directly, which keeps every rule. */
export function inboxTabOrder(
  splits: SplitRule[] | undefined,
  labels: Label[] | undefined,
  autoLabelsEnabled: boolean,
  gmailFolders: FolderInfo[] = [],
): InboxTabOrderItem[] {
  return [
    { kind: "important" },
    ...mergeTabOrder(splits, autoLabelsEnabled && gmailFolders.length === 0 ? labels : []).filter(
      (item) => item.kind !== "split" || item.rule.target == null,
    ),
    ...gmailFolders.map((folder) => ({ kind: "folder" as const, id: folder.id, name: folder.displayName })),
    { kind: "other" },
  ];
}

/**
 * Tab-bar key of the inbox tab the UI is showing, or null for the whole inbox.
 *
 * `splitId: null` with no label filter is the sidebar's "Inbox" row: every
 * inbox thread, unsplit. No tab shows exactly that, so no tab is highlighted
 * (highlighting Important would claim a filter that isn't applied). Cycling
 * with Tab from there enters the bar at its first or last tab.
 */
export function activeInboxTabKey(
  splitId: number | null,
  labelFilter: number | null,
  folderFilter: number | null = null,
): string | null {
  if (folderFilter != null) return `f${folderFilter}`;
  if (labelFilter != null) return `l${labelFilter}`;
  if (splitId == null) return null;
  // SPLIT_IMPORTANT / SPLIT_OTHER (stores/ui); literals keep this module store-free.
  if (splitId === -1) return "important";
  if (splitId === -2) return "other";
  return `s${splitId}`;
}

export type InboxNavTab = {
  key: string;
  name: string;
  color?: string | null;
  splitId?: number;
  labelId?: number;
  folderId?: number;
};

/** Shared by both layouts and keyboard commands, so shortcuts follow the visible order. */
export function inboxNavTab(item: InboxTabOrderItem, names: { important: string; other: string }): InboxNavTab {
  switch (item.kind) {
    case "important": return { key: item.kind, name: names.important, splitId: -1 };
    case "other": return { key: item.kind, name: names.other, splitId: -2 };
    case "split": return { key: `s${item.id}`, name: item.name, splitId: item.id, color: item.rule.color };
    case "label": return { key: `l${item.id}`, name: item.name, labelId: item.id };
    case "folder": return { key: `f${item.id}`, name: item.name, folderId: item.id };
  }
}
