import { useEffect, useMemo, useRef } from "react";
import { useTranslation } from "react-i18next";
import {
  tabCount,
  useGmailLabelFolders,
  useInboxBundles,
  useLabels,
  useSettings,
  useSplits,
  useTabTotals,
  useUnreadCounts,
} from "../queries/hooks";
import { SPLIT_IMPORTANT, SPLIT_OTHER, useUi } from "../stores/ui";
import type { Bundle, BundleTab } from "./listItems";
import { inboxTabOrder } from "./splitOrder";

/**
 * Avatar inbox UI: every other tab collapses into a bundle row inside the
 * Important list (Settings → Show other tabs as bundles turns it off). With
 * inline bundles on, bundles sit among the threads by their newest mail and
 * open in place. Shared by the list and ThreadOrderSync so J/K walks the
 * threads of expanded bundles in display order.
 */
export function useBundles(): {
  bundles: Bundle[];
  show: boolean;
  inline: boolean;
  hideTabs: boolean;
  /** In another tab, reached from its bundle while the tab bar is hidden
   *  (#226): the list shows that tab alone, with a way back to Important. */
  inBundle: boolean;
} {
  const { t } = useTranslation();
  const view = useUi((s) => s.view);
  const splitId = useUi((s) => s.splitId);
  const accountFilter = useUi((s) => s.accountFilter);
  const labelFilter = useUi((s) => s.labelFilter);
  const folderFilter = useUi((s) => s.folderFilter);
  const { data: settings } = useSettings();
  const { data: splits } = useSplits();
  const { data: labels } = useLabels();

  const gmailFolders = useGmailLabelFolders(accountFilter);
  // Both layouts: the classic list and the BETA Focus list render bundles.
  const show =
    gmailFolders.length === 0 &&
    settings?.inboxUi === "avatar" &&
    settings?.showBundles !== false &&
    view === "inbox" &&
    splitId === SPLIT_IMPORTANT &&
    labelFilter == null &&
    folderFilter == null;
  const autoLabelsEnabled = settings?.autoLabelsEnabled !== false;
  const tabs = useMemo<BundleTab[]>(() => {
    if (!show) return [];
    const labelColor = (id: number) => labels?.find((l) => l.id === id)?.color;
    return inboxTabOrder(splits, labels, autoLabelsEnabled).flatMap((item): BundleTab[] => {
      if (item.kind === "important" || item.kind === "folder") return [];
      if (item.kind === "other") return [{ key: "other", name: t("inbox:split.other"), splitId: SPLIT_OTHER }];
      if (item.kind === "split") {
        // A split filed by one label (e.g. an AI-applied topic) takes that label's color.
        const cond = item.rule.condition;
        const color = cond?.kind === "label" ? labelColor(cond.id) : undefined;
        return [{ key: `s${item.id}`, name: item.name, splitId: item.id, color }];
      }
      return [{ key: `l${item.id}`, name: item.name, labelId: item.id, color: item.label.color }];
    });
  }, [show, splits, labels, autoLabelsEnabled, t]);
  const pages = useInboxBundles(tabs, accountFilter, show);
  const { data: counts } = useUnreadCounts(accountFilter, show);
  // Bundle rows show the same number as their tab (Settings → Tab counts).
  const countMode = settings?.tabCounts ?? "unread";
  const { data: totals } = useTabTotals(accountFilter, show && countMode === "all");
  const bundles = useMemo<Bundle[]>(
    () =>
      tabs.flatMap((tab, i) => {
        const page = pages[i];
        if (!page || page.threads.length === 0) return [];
        const unreadBadge = tabCount("unread", tab, counts, totals);
        // A count-all split's badge includes read mail, so it can't say whether
        // anything is unread; the loaded threads can.
        const countAll = splits?.find((s) => s.id === tab.splitId)?.countAll === true;
        const unread = countAll ? page.threads.some((th) => th.unreadCount > 0) : (unreadBadge ?? 0) > 0;
        const count = tabCount(countMode, tab, counts, totals);
        return [{ ...tab, count, unread, threads: page.threads, hasMore: page.nextCursor != null }];
      }),
    [tabs, pages, counts, totals, countMode, splits],
  );
  const inline = show && settings?.inlineBundles === true;
  // Inline bundles always replace the tab bar on Important; bundles on top
  // do when the user asks (#209). Other tabs keep it, to get back.
  const inBundle =
    gmailFolders.length === 0 &&
    settings?.inboxUi === "avatar" &&
    settings?.showBundles !== false &&
    settings?.hideTabsWithBundles === true &&
    view === "inbox" &&
    folderFilter == null &&
    (labelFilter != null || (splitId != null && splitId !== SPLIT_IMPORTANT));
  const hideTabs = inline || (show && settings?.hideTabsWithBundles === true) || inBundle;
  return { bundles, show, inline, hideTabs, inBundle };
}

/**
 * With other tabs shown as bundles, a tab only matters while it has mail.
 * When the last email in the tab you're looking at goes (done, deleted,
 * moved), return to Important instead of leaving an empty tab (#234).
 */
export function useLeaveEmptiedTab(count: number, loading: boolean) {
  const view = useUi((s) => s.view);
  const splitId = useUi((s) => s.splitId);
  const labelFilter = useUi((s) => s.labelFilter);
  const folderFilter = useUi((s) => s.folderFilter);
  const accountFilter = useUi((s) => s.accountFilter);
  const { data: settings } = useSettings();
  const gmailFolders = useGmailLabelFolders(accountFilter);
  const bundled =
    gmailFolders.length === 0 &&
    settings?.inboxUi === "avatar" &&
    settings?.showBundles !== false &&
    view === "inbox" &&
    folderFilter == null &&
    (labelFilter != null || (splitId != null && splitId !== SPLIT_IMPORTANT));
  const tab = `${splitId}:${labelFilter}`;
  const seen = useRef<{ tab: string; count: number } | null>(null);
  useEffect(() => {
    if (!bundled || loading) {
      seen.current = null;
      return;
    }
    const before = seen.current;
    seen.current = { tab, count };
    if (before?.tab === tab && before.count > 0 && count === 0) {
      useUi.getState().selectInboxTab({ splitId: SPLIT_IMPORTANT });
    }
  }, [bundled, loading, tab, count]);
}
