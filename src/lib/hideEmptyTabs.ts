import { useMemo } from "react";
import type { TabTotals } from "../ipc/types";
import { tabCount, useSettings, useTabTotals } from "../queries/hooks";

type NavTab = { key: string; splitId?: number; labelId?: number; folderId?: number };

/** The tabs to show: one the user marked "Hide when empty" (#211) leaves
 *  while it holds no mail, unless it's the tab being viewed. */
export function visibleInboxTabs<T extends NavTab>(
  tabs: T[],
  hide: readonly string[],
  totals: TabTotals | undefined,
  activeKey: string | null,
): T[] {
  if (hide.length === 0 || !totals) return tabs;
  return tabs.filter((tab) => {
    if (tab.key === activeKey || !hide.includes(tab.key)) return true;
    const n = tabCount("all", tab, undefined, totals);
    return n == null || n > 0;
  });
}

export function useVisibleInboxTabs<T extends NavTab>(
  tabs: T[],
  accountFilter: number | null,
  activeKey: string | null,
): T[] {
  const { data: settings } = useSettings();
  const hide = settings?.hideEmptyTabs;
  const { data: totals } = useTabTotals(accountFilter, (hide?.length ?? 0) > 0);
  return useMemo(() => visibleInboxTabs(tabs, hide ?? [], totals, activeKey), [tabs, hide, totals, activeKey]);
}
