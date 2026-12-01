import { useEffect, useMemo } from "react";
import type { UnreadCounts } from "../ipc/types";
import { splitCount } from "../queries/hooks";
import { hasNewMail, useTabSeen } from "../stores/tabSeen";

interface CountedTab {
  key: string;
  splitId?: number;
  labelId?: number;
  folderId?: number;
}

/**
 * Which inbox tabs got mail since the user last looked at them. Remembers each
 * tab's unread count when it was last viewed (see stores/tabSeen), so mail that
 * lands in a background tab (Other, Marketing, ...) gets a "new" dot until the
 * tab is opened. Shared by the classic tab bar and the Focus top bar.
 */
export function useTabNewMail(
  tabs: CountedTab[],
  counts: UnreadCounts | undefined,
  accountFilter: number | null,
  activeKey: string | null,
): (key: string) => boolean {
  // Current unread per tab; only tabs whose count is known take part.
  const tabCounts = useMemo(() => {
    const out: Record<string, number> = {};
    for (const tab of tabs) {
      if (tab.folderId != null) continue;
      const n =
        tab.labelId != null
          ? counts?.labels[String(tab.labelId)]
          : splitCount(counts, tab.splitId ?? null);
      if (n != null) out[tab.key] = n;
    }
    return out;
  }, [tabs, counts]);

  const seenScope = accountFilter == null ? "all" : String(accountFilter);
  const seen = useTabSeen((s) => s.seen[seenScope]);
  const reconcile = useTabSeen((s) => s.reconcile);
  useEffect(() => {
    if (counts) reconcile(seenScope, tabCounts, activeKey ?? "");
  }, [counts, tabCounts, seenScope, activeKey, reconcile]);

  return (key) => key !== activeKey && hasNewMail(seen, key, tabCounts[key] ?? 0);
}
