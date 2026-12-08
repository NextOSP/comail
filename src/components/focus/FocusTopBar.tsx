import {
  Archive, CalendarClock, CalendarDays, Check, Clock3, Download, FileText, Folder, Inbox, Keyboard, Layers3, Mail, MailMinus, Mails, PanelTop, PenLine, Search, Send, Settings, ShieldAlert, Star, Trash2, TriangleAlert, WifiOff, Pin,
} from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import type { View } from "../../ipc/types";
import { buildCommandContext } from "../../keyboard/context";
import { displayShortcut, getCommands, useShortcutHint } from "../../keyboard/registry";
import { useAvailableUpdate } from "../../lib/availableUpdate";
import { useInstallUpdate, useUpdateInstallStatus } from "../../lib/useInstallUpdate";
import { useMediaQuery } from "../../lib/useMediaQuery";
import { useModHeld } from "../../lib/useModHeld";
import { useTabNewMail } from "../../lib/useTabNewMail";
import {
  FOCUS_VIEW_MENU_EVENT,
  setBetaUi,
  setFocusFolderOpen,
  setFocusMenuSection,
  toggleFocusFolderOpen,
  useFocusFolderOpen,
  useFocusFolderTree,
  useFocusMenuSections,
  useFocusMailboxBar,
  useFocusToolbarIcons,
} from "../../lib/betaUi";
import { buildFolderTree, folderLeafName, isUserFolder, type FolderNode } from "../../lib/folders";
import { accountColor, accountLabel, accountShortName } from "../../lib/format";
import { activeInboxTabKey, inboxNavTab, inboxTabOrder } from "../../lib/splitOrder";
import { aggregateSyncStatuses } from "../../lib/syncStatus";
import { useBundles } from "../../lib/useBundles";
import {
  formatTabCount,
  tabCount,
  useAccounts,
  useFolders,
  useGmailLabelFolders,
  useLabels,
  useSenderAvatar,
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
import { Tooltip } from "../kit/tooltip/tooltip";
import { openRagSettings, useRagIndexing } from "../common/RagIndexing";
import s from "./focus.module.css";
import { useVisibleInboxTabs } from "../../lib/hideEmptyTabs";

const VIEWS: View[] = ["inbox", "starred", "snoozed", "drafts", "outbox", "aside", "sent", "done", "all", "spam", "trash"];
const VIEW_ICONS = {
  inbox: Inbox,
  starred: Star,
  snoozed: Clock3,
  drafts: FileText,
  outbox: CalendarClock,
  aside: Pin,
  sent: Send,
  done: Archive,
  all: Mails,
  spam: ShieldAlert,
  trash: Trash2,
} satisfies Record<View, typeof Inbox>;

function menuIcon(Icon: typeof Inbox) {
  return <Icon size={16} strokeWidth={1.75} aria-hidden="true" />;
}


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
  const iconOnly = useFocusToolbarIcons();
  const mailboxBar = useFocusMailboxBar();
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
  const selectLabel = useUi((st) => st.selectLabel);
  const selectFolder = useUi((st) => st.selectFolder);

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
    set({ calendarScreen: true, calendarDrawer: null, calendarFocusDay: null });
  };
  const onCalendar = screen === "calendar";
  const onSubscriptions = screen === "subscriptions";
  const showSubscriptions = () => {
    if (!leaveCompose()) return;
    useUi.getState().openSubscriptions();
  };

  const go = (v: View) => {
    if (!leaveCompose()) return;
    openThread(null);
    set({ searchOpen: false, searchQuery: "", calendarScreen: false });
    setView(v, v === "inbox" ? SPLIT_IMPORTANT : null);
  };
  const run = (id: string) => getCommands().find((c) => c.id === id)?.run(buildCommandContext());

  const activeFolder = folders?.find((f) => f.id === folderFilter);
  // A label picked from the menu (not an inbox tab, which keeps view "inbox").
  const activeLabel = view !== "inbox" && labelFilter != null ? labels?.find((l) => l.id === labelFilter) : undefined;
  const pickLabel = (id: number) => {
    if (!leaveCompose()) return;
    set({ searchOpen: false, searchQuery: "" });
    selectLabel(id);
  };
  const pickFolder = (id: number) => {
    if (!leaveCompose()) return;
    set({ searchOpen: false, searchQuery: "" });
    selectFolder(id);
  };
  const userFolders = (folders ?? []).filter(isUserFolder);
  const folderItemCurrent = (id: number) => !onCalendar && !searchOpen && screen === "inbox" && folderFilter === id;
  // Folders as a tree: subfolders sit under their parent and a chevron opens
  // or closes the branch. Off, it's the flat list with the path under each.
  const folderTreeOn = useFocusFolderTree();
  const folderOpen = useFocusFolderOpen();
  const folderTree = useMemo(() => (folderTreeOn ? buildFolderTree(folders ?? []) : []), [folderTreeOn, folders]);
  // Opening a nested folder (from ⌘K, a link...) opens the branches above it.
  useEffect(() => {
    if (!folderTreeOn || folderFilter == null) return;
    const path: string[] = [];
    const find = (nodes: FolderNode[]): boolean =>
      nodes.some((n) => {
        if (n.folder?.id === folderFilter) return true;
        path.push(n.key);
        if (find(n.children)) return true;
        path.pop();
        return false;
      });
    if (find(folderTree) && path.length) setFocusFolderOpen(path, true);
  }, [folderTreeOn, folderFilter, folderTree]);
  // Every folder is in the list, folded ones hidden, so opening a branch can
  // animate and the menu filter finds subfolders inside closed branches.
  const folderItems: DropdownItem[] = folderTreeOn
    ? (() => {
        const out: DropdownItem[] = [];
        const walk = (nodes: FolderNode[], depth: number, folded: boolean) => {
          for (const n of nodes) {
            const branch = n.children.length > 0;
            const open = branch && folderOpen.has(n.key);
            const f = n.folder;
            out.push({
              id: `folder-node-${n.key}`,
              label: n.name,
              path: f?.displayName,
              icon: menuIcon(Folder),
              depth,
              hidden: folded,
              expanded: branch ? open : undefined,
              onToggle: branch ? () => toggleFocusFolderOpen(n.key) : undefined,
              current: f ? folderItemCurrent(f.id) : false,
              // A path-only parent (no folder of its own) just opens or closes.
              onSelect: f
                ? () => pickFolder(f.id)
                : (e) => {
                    e.preventDefault();
                    toggleFocusFolderOpen(n.key);
                  },
            });
            walk(n.children, depth + 1, folded || !open);
          }
        };
        walk(folderTree, 0, false);
        return out;
      })()
    : userFolders.map((f) => ({
        id: `folder-${f.id}`,
        label: folderLeafName(f),
        detail: f.displayName !== folderLeafName(f) ? f.displayName : undefined,
        path: f.displayName,
        icon: menuIcon(Folder),
        current: folderItemCurrent(f.id),
        onSelect: () => pickFolder(f.id),
      }));
  const where = onCalendar
    ? t("common:focus.calendar")
    : onSubscriptions
      ? t("inbox:subscriptions.title")
    : screen === "compose"
      ? t("common:focus.compose")
      : searchOpen
      ? t("common:topbar.search")
        : activeFolder
          ? folderLeafName(activeFolder)
          : activeLabel
            ? activeLabel.name
            : t(`common:view.${view}`);
  // Outbox and Set aside say how much they hold, so waiting mail is seen.
  const { data: viewCounts } = useUnreadCounts(accountFilter);
  const viewCount = (v: View) => {
    const n = v === "outbox" || v === "aside" ? (viewCounts?.views[v] ?? 0) : 0;
    return n > 0 ? String(n) : undefined;
  };
  const viewItem = (v: View): DropdownItem => ({
    label: t(`common:view.${v}`),
    detail: viewCount(v),
    icon: menuIcon(VIEW_ICONS[v]),
    current: !onCalendar && !searchOpen && screen === "inbox" && folderFilter == null && !activeLabel && view === v,
    onSelect: () => go(v),
  });
  // The menu in folding sections. Mailboxes start closed while the mailbox
  // buttons are on screen (they'd be listed twice); Labels and Folders open.
  // Whatever the user opens or closes is remembered.
  const sections = useFocusMenuSections();
  const wideBar = useMediaQuery("(min-width: 1281px)");
  const sectionOpen = (key: string, byDefault: boolean) => sections[key] ?? byDefault;
  const section = (key: string, label: string, rows: DropdownItem[], byDefault: boolean, separatorBefore: boolean): DropdownItem[] => {
    if (rows.length === 0) return [];
    const open = sectionOpen(key, byDefault);
    // A closed section still shows where you are: the current row stays out.
    return [
      { id: `section-${key}`, label, section: true, expanded: open, count: rows.filter((r) => r.depth === undefined || r.depth === 0).length, separatorBefore, onToggle: () => setFocusMenuSection(key, !open) },
      ...rows.map((r) => ({ ...r, hidden: r.hidden || (!open && !r.current) })),
    ];
  };
  // Subscriptions sits above Spam and Trash so Trash stays last, as in Gmail.
  const binStart = VIEWS.indexOf("spam");
  const mailboxRows: DropdownItem[] = [
    ...VIEWS.slice(0, binStart).map(viewItem),
    {
      label: t("inbox:subscriptions.title"),
      icon: menuIcon(MailMinus),
      current: onSubscriptions,
      onSelect: showSubscriptions,
    },
    ...VIEWS.slice(binStart).map(viewItem),
  ];
  const labelRows: DropdownItem[] = (labels ?? []).map((l) => ({
    id: `label-${l.id}`,
    label: l.name,
    icon: <span className={s.labelDot} style={{ background: l.color }} aria-hidden="true" />,
    current: !onCalendar && !searchOpen && screen === "inbox" && activeLabel?.id === l.id,
    onSelect: () => pickLabel(l.id),
  }));
  const viewItems: DropdownItem[] = [
    ...section("mailboxes", t("common:focus.mailboxes"), mailboxRows, !(mailboxBar && wideBar), false),
    ...section("labels", t("common:focus.labels"), labelRows, true, true),
    ...section("folders", t("common:focus.folders"), folderItems, true, true),
    {
      label: t("common:focus.calendar"),
      icon: menuIcon(CalendarDays),
      current: onCalendar,
      separatorBefore: true,
      onSelect: showCalendar,
    },
  ];

  // Inbox tabs: the same order as the classic tab bar.
  const autoLabels = settings?.autoLabelsEnabled !== false;
  const gmailFolders = useGmailLabelFolders(accountFilter);
  const allTabs = useMemo(
    () => inboxTabOrder(splits, labels, autoLabels, gmailFolders).map((item) => inboxNavTab(item, {
      important: t("inbox:split.important"),
      other: t("inbox:split.other"),
    })),
    [splits, labels, autoLabels, gmailFolders, t],
  );
  const openTabKey = activeInboxTabKey(splitId, labelFilter, folderFilter);
  // Tabs marked "Hide when empty" leave while they hold no mail (#211).
  const tabs = useVisibleInboxTabs(allTabs, accountFilter, openTabKey);
  const activeKey = openTabKey ?? tabs[0]?.key ?? "";

  // Same counts as the classic tab bar (unread, or totals when set to "all"),
  // and holding ⌘/Ctrl swaps each count for its ⌘1–9 jump key.
  const { data: counts } = useUnreadCounts(accountFilter);
  const countMode = settings?.tabCounts ?? "unread";
  const { data: totals } = useTabTotals(accountFilter, countMode === "all");
  const modHeld = useModHeld();
  const jumpsByNumber = (n: number) => hint(`split-tab-${n}`, `mod+${n}`) === displayShortcut(`mod+${n}`);
  // A dot on tabs that got mail since they were last opened, like the
  // classic tab bar; it stays put while ⌘ swaps the count for the jump key.
  const isNew = useTabNewMail(tabs, counts, accountFilter, activeKey);
  const tabAccessory = (tab: (typeof tabs)[number], index: number) => {
    if (modHeld && index < 9 && jumpsByNumber(index + 1)) {
      // Same pill as the count, so holding ⌘ never changes the tab widths.
      return <span className={s.tabCount}>{displayShortcut(`mod+${index + 1}`)}</span>;
    }
    const n = tabCount(countMode, tab, counts, totals);
    return n ? <span className={s.tabCount}>{formatTabCount(n)}</span> : undefined;
  };
  // "Mix bundles into the list" puts every other tab inside Important, so the
  // tab bar steps aside there, as in the classic layout.
  const { hideTabs } = useBundles();
  const showTabs = view === "inbox" && screen === "inbox" && !searchOpen && tabs.length > 1 && !hideTabs;

  const sync = aggregateSyncStatuses(syncStatuses, accountFilter);
  const selectedStatuses = Object.values(syncStatuses).filter((status) => accountFilter == null || status.accountId === accountFilter);
  const issue = selectedStatuses.some((status) => status.state === "error" || status.state === "needs_reauth");
  const syncState = offline || selectedStatuses.some((status) => status.state === "offline")
    ? "offline" : issue ? "issue" : sync.foregroundSyncing || sync.background?.phase === "indexing" ? "syncing" : "idle";
  const syncText = t(`common:focus.sync.${syncState}`);
  const indexing = useRagIndexing();
  const statusTitle = indexing ? `${syncText}\n${indexing.label}: ${indexing.detail}\n${indexing.cpu}` : syncText;
  const progress = indexing?.percent ?? (
    !indexing && syncState === "syncing" && !sync.foregroundSyncing
      && sync.background?.phase === "indexing" && sync.background.total > 0
      ? Math.min(99, Math.floor(100 * sync.background.done / sync.background.total)) : null
  );
  const progressLabel = !indexing && progress != null
    ? t("common:ragIndexing.label", { pct: progress }) : statusTitle;
  // Measured work draws its share as a solid arc over the dotted track (#213).
  const ring = progress != null ? (
    <span className={s.syncRing} data-measured aria-hidden="true">
      <svg className={s.syncRingArc} viewBox="0 0 36 36">
        <circle className={s.syncRingTrack} cx="18" cy="18" r="16" pathLength={100} />
        <circle
          className={s.syncRingDone}
          cx="18"
          cy="18"
          r="16"
          pathLength={100}
          strokeDasharray={`${progress} 100`}
        />
      </svg>
      {progress}%
    </span>
  ) : (
    <span className={s.syncRing} aria-hidden="true" />
  );

  const current = accounts?.find((a) => a.id === accountFilter);
  const showAccountChoice = (accounts ?? []).length > 1;
  const accountAvatar = (account: NonNullable<typeof current>) => (
    <AccountPhotoAvatar
      account={account}
      color={accountColor(account, settings?.accountColors)}
      photos={settings?.showSenderPhotos ?? true}
    />
  );
  const availableVersion = useAvailableUpdate();
  const installUpdate = useInstallUpdate();
  const installation = useUpdateInstallStatus();
  const installing = installation?.kind === "installing";
  const updateDescription = availableVersion
    ? t("settings:about.updateAvailable", { version: availableVersion })
    : undefined;
  const accountItems: DropdownItem[] = [
    ...(showAccountChoice ? [{
      id: "all-accounts",
      label: t("common:focus.allAccounts"),
      icon: menuIcon(Layers3),
      current: accountFilter == null,
      onSelect: () => setAccountFilter(null),
    }] : []),
    ...(accounts ?? []).map((a) => {
      const label = accountShortName(a, settings?.accountShortNames);
      return {
        id: `account-${a.id}`,
        label,
        detail: label !== a.email ? a.email : undefined,
        icon: accountAvatar(a),
        current: accountFilter === a.id || !showAccountChoice,
        onSelect: () => showAccountChoice && setAccountFilter(a.id),
      };
    }),
    { label: t("common:focus.settings"), icon: menuIcon(Settings), separatorBefore: !!accounts?.length, onSelect: () => set({ panel: "settings" }) },
    { label: t("common:focus.shortcuts"), icon: menuIcon(Keyboard), onSelect: () => run("help") },
    { label: t("common:focus.classicUi"), icon: menuIcon(PanelTop), separatorBefore: true, onSelect: () => setBetaUi(false) },
  ];
  const triggerAccount = current ?? (showAccountChoice ? undefined : accounts?.[0]);
  const accountName = triggerAccount
    ? accountShortName(triggerAccount, settings?.accountShortNames)
    : t("common:focus.allAccounts");
  const viewIcon = onCalendar ? CalendarDays : onSubscriptions ? MailMinus : screen === "compose" ? PenLine : searchOpen ? Search : activeFolder ? Folder : VIEW_ICONS[view];

  return (
    <header className={s.topbar} data-tauri-drag-region>
      <div className={s.topLeft} data-tauri-drag-region>
        <DropdownMenu
          label={where}
          items={viewItems}
          icon={menuIcon(viewIcon)}
          align="start"
          open={viewMenuOpen}
          onOpenChange={setViewMenuOpen}
          dense
          filter={{ placeholder: t("common:focus.menuFilter"), empty: t("common:focus.menuFilterEmpty") }}
          // Like the tab jump keys: the keycap shows while ⌘ is held (or the
          // menu is open), not all the time.
          accessory={menuKey && (modHeld || viewMenuOpen) ? <Kbd size="sm">{menuKey}</Kbd> : null}
        />
        {/* The unified mailboxes, one click away (no sidebar in Focus): the
            same jumps as G then I, G then D... Labels and folders stay in
            the menu above. */}
        {mailboxBar && <nav className={s.mailboxes} aria-label={t("common:focus.mailboxes")}>
          {VIEWS.map((v) => {
            const Icon = VIEW_ICONS[v];
            const label = t(`common:view.${v}`);
            const key = hint(`go-${v}`);
            const here = !onCalendar && !searchOpen && screen !== "compose" && folderFilter == null && !activeLabel && view === v;
            return (
              <Tooltip
                key={v}
                side="bottom"
                content={
                  <span className={s.mailboxTip}>
                    {label}
                    {key && <span className={s.mailboxTipKey}>{key}</span>}
                  </span>
                }
              >
                <button
                  type="button"
                  className={s.mailbox}
                  aria-label={label}
                  aria-current={here ? "page" : undefined}
                  // A click must not leave focus here: the next keyboard
                  // shortcut would turn on this button's focus ring after
                  // the view moved elsewhere (#171). Tab focus still works.
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => go(v)}
                >
                  <Icon size={16} strokeWidth={1.75} aria-hidden="true" />
                </button>
              </Tooltip>
            );
          })}
        </nav>}
      </div>

      <div className={s.topCenter}>
        {showTabs && (
          <SegmentedControl
            className={s.tabs}
            label={t("common:splitTabs.label")}
            // Up/Down belong to the mail list below, even right after a tab
            // was clicked and still holds focus.
            arrowKeys="horizontal"
            scrollLabels={{ left: t("common:splitTabs.scrollLeft"), right: t("common:splitTabs.scrollRight") }}
            value={activeKey}
            options={tabs.map((tab, i) => ({
              value: tab.key,
              label: tab.name,
              accessory: <>
                {tab.color && <span className="size-2 shrink-0 rounded-full" style={{ backgroundColor: tab.color }} aria-hidden />}
                {isNew(tab.key) && (
                  <>
                    <span className={s.tabNew} aria-hidden />
                    <span className="sr-only">{t("common:splitTabs.newMail")}</span>
                  </>
                )}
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
        {indexing ? (
          <button
            type="button"
            className={s.sync}
            data-state="indexing"
            title={statusTitle}
            aria-label={statusTitle.replace(/\n/g, ". ")}
            onClick={openRagSettings}
          >
            {ring}
          </button>
        ) : (
          <span className={s.sync} data-state={syncState} role="status" aria-label={progressLabel} title={progressLabel}>
            {syncState === "syncing" ? ring
              : syncState === "offline" ? <WifiOff size={16} aria-hidden="true" />
              : syncState === "issue" ? <TriangleAlert size={16} aria-hidden="true" />
              : <Check size={16} strokeWidth={2.25} aria-hidden="true" />}
          </span>
        )}
        {/* Calendar and mail are one press apart, like the classic top bar. */}
        <Button
          variant="secondary"
          size="sm"
          className={s.control}
          data-icon-only={iconOnly || undefined}
          aria-label={onCalendar ? t("common:topbar.mail") : t("common:focus.calendar")}
          title={onCalendar ? t("common:topbar.mail") : t("common:focus.calendar")}
          onClick={() => (onCalendar ? set({ calendarScreen: false, calendarFocusDay: null }) : showCalendar())}
        >
          {onCalendar ? (
            <Mail size={16} strokeWidth={1.75} aria-hidden="true" />
          ) : (
            <CalendarDays size={16} strokeWidth={1.75} aria-hidden="true" />
          )}
          {!iconOnly && <span className={s.composeText}>{onCalendar ? t("common:topbar.mail") : t("common:focus.calendar")}</span>}
        </Button>
        {screen !== "compose" && (
          <Button variant="secondary" size="sm" className={s.control} data-icon-only={iconOnly || undefined}
            aria-label={t("common:focus.compose")} title={t("common:focus.compose")} onClick={() => run("compose")}>
            <PenLine size={16} strokeWidth={1.75} aria-hidden="true" style={{ color: "var(--accent)" }} />
            {!iconOnly && <span className={s.composeText}>{t("common:focus.compose")}</span>}
            {!iconOnly && hint("compose") && <Kbd size="sm">{hint("compose")}</Kbd>}
          </Button>
        )}
        {updateDescription && (
          <Button
            variant="secondary"
            size="sm"
            className={`${s.control} ${s.updateButton}`}
            aria-label={t("settings:about.downloadUpdateLabel")}
            title={installing ? installation.message : `${updateDescription} ${t("settings:about.downloadRestart")}`}
            loading={installing}
            onClick={installUpdate}
          >
            <Download size={16} strokeWidth={1.75} aria-hidden="true" />
            <span className={s.updateButtonLabel}>{t("settings:about.updateReady")}</span>
          </Button>
        )}
        <div className={s.account} data-avatar={triggerAccount ? "" : undefined}>
          <DropdownMenu label={accountName} items={accountItems} iconOnly={iconOnly} icon={triggerAccount ? accountAvatar(triggerAccount) : menuIcon(Layers3)} />
        </div>
      </div>
    </header>
  );
}

/** An account's avatar: its own photo (Gravatar etc., the same lookup as a
 *  sender's) over its colour, else its initials on that colour (#173). */
function AccountPhotoAvatar({
  account,
  color,
  photos,
}: {
  account: { id: number; email: string; displayName: string | null };
  color: string;
  photos: boolean;
}) {
  const { data: src } = useSenderAvatar(account.email, photos);
  return (
    <Avatar
      size="sm"
      name={accountLabel(account)}
      src={src ?? undefined}
      data-account-avatar
      style={{
        background: `color-mix(in oklab, ${color} 18%, var(--surface-muted))`,
        borderColor: `color-mix(in oklab, ${color} 32%, var(--border))`,
      }}
    />
  );
}
