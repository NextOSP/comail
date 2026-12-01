import { CalendarDays, Inbox, Mail, PenLine } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import type { View } from "../../ipc/types";
import { buildCommandContext } from "../../keyboard/context";
import { displayShortcut, getCommands, useShortcutHint } from "../../keyboard/registry";
import { useModHeld } from "../../lib/useModHeld";
import { FOCUS_VIEW_MENU_EVENT, setBetaUi } from "../../lib/betaUi";
import { folderLeafName } from "../../lib/folders";
import { accountLabel, accountShortName } from "../../lib/format";
import { activeInboxTabKey, inboxNavTab, inboxTabOrder } from "../../lib/splitOrder";
import { aggregateSyncStatuses } from "../../lib/syncStatus";
import {
  formatTabCount,
  tabCount,
  useAccounts,
  useFolders,
  useGmailLabelFolders,
  useLabels,
  useSettings,
  useSplits,
  useTabTotals,
  useUnreadCounts,
} from "../../queries/hooks";
import { SPLIT_IMPORTANT, useUi, type Screen } from "../../stores/ui";
import { Avatar } from "../kit/avatar/avatar";
import { Button } from "../kit/button/button";
import { DropdownMenu, type DropdownItem } from "../kit/dropdown-menu/dropdown-menu";
import { Kbd } from "../kit/kbd/kbd";
import SegmentedControl from "../kit/segmented-control/segmented-control";
import { TextMorph } from "../kit/text-morph/text-morph";
import { RagIndexingIndicator } from "../common/RagIndexing";
import s from "./focus.module.css";

const VIEWS: View[] = ["inbox", "starred", "snoozed", "drafts", "sent", "done", "all", "spam", "trash"];

/**
 * Focus top bar, three quiet zones: where you are (a view menu), what you are
 * looking at (inbox tabs as one segmented control), and who you are (sync
 * state, compose, account menu). Also the window's drag region.
 */
export function FocusTopBar({ screen }: { screen: Screen }) {
  const { t } = useTranslation();
  const hint = useShortcutHint();
  // ⌘\ (the classic "toggle sidebar" key) opens this view menu in BETA.
  const [viewMenuOpen, setViewMenuOpen] = useState(false);
  useEffect(() => {
    const toggle = () => setViewMenuOpen((o) => !o);
    window.addEventListener(FOCUS_VIEW_MENU_EVENT, toggle);
    return () => window.removeEventListener(FOCUS_VIEW_MENU_EVENT, toggle);
  }, []);
  const menuKey = hint("toggle-sidebar");
  const view = useUi((st) => st.view);
  const splitId = useUi((st) => st.splitId);
  const labelFilter = useUi((st) => st.labelFilter);
  const folderFilter = useUi((st) => st.folderFilter);
  const accountFilter = useUi((st) => st.accountFilter);
  const searchOpen = useUi((st) => st.searchOpen);
  const offline = useUi((st) => st.offline);
  const syncStatuses = useUi((st) => st.syncStatuses);
  const set = useUi((st) => st.set);
  const setView = useUi((st) => st.setView);
  const setAccountFilter = useUi((st) => st.setAccountFilter);
  const selectInboxTab = useUi((st) => st.selectInboxTab);
  const openThread = useUi((st) => st.openThread);

  const { data: accounts } = useAccounts();
  const { data: settings } = useSettings();
  const { data: splits } = useSplits();
  const { data: labels } = useLabels();
  const { data: folders } = useFolders(accountFilter);

  // A new message outranks every other screen (see App), so navigating from
  // the top bar has to close it first - or the label changes while compose
  // stays put. Unsaved edits get the same save/discard prompt as Esc.
  const leaveCompose = () => {
    const st = useUi.getState();
    if (st.composer == null || st.composer.replyTo != null) return true;
    if (st.composerDirty) {
      st.set({ composerConfirmOpen: true });
      return false;
    }
    st.closeComposer();
    return true;
  };
  const showCalendar = () => {
    if (!leaveCompose()) return;
    set({ calendarScreen: true, calendarDrawer: null, calendarFocusDay: null, openThreadId: null, searchOpen: false });
  };
  const onCalendar = screen === "calendar";

  const go = (v: View) => {
    if (!leaveCompose()) return;
    openThread(null);
    set({ searchOpen: false, searchQuery: "", calendarScreen: false });
    setView(v, v === "inbox" ? SPLIT_IMPORTANT : null);
  };
  const run = (id: string) => getCommands().find((c) => c.id === id)?.run(buildCommandContext());

  const activeFolder = folders?.find((f) => f.id === folderFilter);
  const where = onCalendar
    ? t("common:focus.calendar")
    : screen === "compose"
      ? t("common:focus.compose")
      : searchOpen
      ? t("common:topbar.search")
        : activeFolder
          ? folderLeafName(activeFolder)
          : t(`common:view.${view}`);
  const viewItems: DropdownItem[] = [
    ...VIEWS.map((v) => ({ label: t(`common:view.${v}`), onSelect: () => go(v) })),
    {
      label: t("common:focus.calendar"),
      separatorBefore: true,
      onSelect: showCalendar,
    },
  ];

  // Inbox tabs: the same order as the classic tab bar.
  const autoLabels = settings?.autoLabelsEnabled !== false;
  const gmailFolders = useGmailLabelFolders(accountFilter);
  const tabs = useMemo(
    () => inboxTabOrder(splits, labels, autoLabels, gmailFolders).map((item) => inboxNavTab(item, {
      important: t("inbox:split.important"),
      other: t("inbox:split.other"),
    })),
    [splits, labels, autoLabels, gmailFolders, t],
  );
  const activeKey = activeInboxTabKey(splitId, labelFilter, folderFilter) ?? tabs[0]?.key ?? "";

  // Same counts as the classic tab bar (unread, or totals when set to "all"),
  // and holding ⌘/Ctrl swaps each count for its ⌘1–9 jump key.
  const { data: counts } = useUnreadCounts(accountFilter);
  const countMode = settings?.tabCounts ?? "unread";
  const { data: totals } = useTabTotals(accountFilter, countMode === "all");
  const modHeld = useModHeld();
  const jumpsByNumber = (n: number) => hint(`split-tab-${n}`, `mod+${n}`) === displayShortcut(`mod+${n}`);
  const tabAccessory = (tab: (typeof tabs)[number], index: number) => {
    if (modHeld && index < 9 && jumpsByNumber(index + 1)) {
      // Same pill as the count, so holding ⌘ never changes the tab widths.
      return <span className={s.tabCount}>{displayShortcut(`mod+${index + 1}`)}</span>;
    }
    const n = tabCount(countMode, tab, counts, totals);
    return n ? <span className={s.tabCount}>{formatTabCount(n)}</span> : undefined;
  };
  const showTabs = view === "inbox" && screen === "inbox" && !searchOpen && tabs.length > 1;

  // Sync state, said in words.
  const sync = aggregateSyncStatuses(syncStatuses, accountFilter);
  const syncState = offline ? "offline" : sync.foregroundSyncing ? "syncing" : "idle";
  const syncText = t(`common:focus.sync.${syncState}`);

  const current = accounts?.find((a) => a.id === accountFilter);
  const accountItems: DropdownItem[] = [
    ...((accounts ?? []).length > 1
      ? [
          { label: t("common:focus.allAccounts"), onSelect: () => setAccountFilter(null) },
          ...(accounts ?? []).map((a) => ({ label: accountLabel(a), onSelect: () => setAccountFilter(a.id) })),
        ]
      : []),
    { label: t("common:focus.settings"), separatorBefore: (accounts ?? []).length > 1, onSelect: () => set({ panel: "settings" }) },
    { label: t("common:focus.shortcuts"), onSelect: () => run("help") },
    { label: t("common:focus.classicUi"), separatorBefore: true, onSelect: () => setBetaUi(false) },
  ];
  const accountName = current
    ? accountShortName(current, settings?.accountShortNames)
    : (accounts ?? []).length > 1
      ? t("common:focus.allAccounts")
      : accounts?.[0]
        ? accountShortName(accounts[0], settings?.accountShortNames)
        : "";
  const avatarName = current?.displayName || current?.email || accounts?.[0]?.displayName || accounts?.[0]?.email || "?";

  return (
    <header className={s.topbar} data-tauri-drag-region>
      <div className={s.topLeft} data-tauri-drag-region>
        <DropdownMenu
          label={where}
          items={viewItems}
          icon={<Inbox size={16} strokeWidth={1.75} />}
          open={viewMenuOpen}
          onOpenChange={setViewMenuOpen}
          accessory={menuKey ? <Kbd size="sm">{menuKey}</Kbd> : null}
        />
      </div>

      <div className={s.topCenter}>
        {showTabs && (
          <SegmentedControl
            className={s.tabs}
            label={t("common:splitTabs.label")}
            value={activeKey}
            options={tabs.map((tab, i) => ({
              value: tab.key,
              label: tab.name,
              accessory: <>
                {tab.color && <span className="size-2 shrink-0 rounded-full" style={{ backgroundColor: tab.color }} aria-hidden />}
                {tabAccessory(tab, i)}
              </>,
            }))}
            onValueChange={(key) => {
              const tab = tabs.find((x) => x.key === key);
              if (tab) selectInboxTab(tab);
            }}
          />
        )}
      </div>

      <div className={s.topRight} data-tauri-drag-region>
        <RagIndexingIndicator />
        <span className={s.sync} data-state={syncState} aria-live="polite" title={syncText}>
          <span className={s.syncDot} aria-hidden="true" />
          <span className={s.syncText}>
            <TextMorph>{syncText}</TextMorph>
          </span>
        </span>
        {/* Calendar and mail are one press apart, like the classic top bar. */}
        <Button
          variant="secondary"
          size="sm"
          className={s.control}
          aria-label={onCalendar ? t("common:topbar.mail") : t("common:focus.calendar")}
          title={onCalendar ? t("common:topbar.mail") : t("common:focus.calendar")}
          onClick={() => (onCalendar ? set({ calendarScreen: false, calendarFocusDay: null }) : showCalendar())}
        >
          {onCalendar ? (
            <Mail size={16} strokeWidth={1.75} aria-hidden="true" />
          ) : (
            <CalendarDays size={16} strokeWidth={1.75} aria-hidden="true" />
          )}
          <span className={s.composeText}>{onCalendar ? t("common:topbar.mail") : t("common:focus.calendar")}</span>
        </Button>
        {screen !== "compose" && (
          <Button variant="secondary" size="sm" className={s.control} onClick={() => run("compose")}>
            <PenLine size={16} strokeWidth={1.75} aria-hidden="true" style={{ color: "var(--accent)" }} />
            <span className={s.composeText}>{t("common:focus.compose")}</span>
            {hint("compose") && <Kbd size="sm">{hint("compose")}</Kbd>}
          </Button>
        )}
        <div className={s.account}>
          <DropdownMenu label={accountName} items={accountItems} icon={<Avatar name={avatarName} size="sm" />} />
        </div>
      </div>
    </header>
  );
}
