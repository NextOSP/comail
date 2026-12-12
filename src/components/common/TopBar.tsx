import { toggleSidebar } from "../../lib/sidebar";
import { useTranslation } from "react-i18next";
import { folderLeafName } from "../../lib/folders";
import { errorMessage } from "../../ipc/errors";
import { accountLabel } from "../../lib/format";
import { syncNowAndRefresh, useManualSyncBusy } from "../../lib/syncNow";
import { aggregateSyncStatuses } from "../../lib/syncStatus";
import { useShortcutHint, withShortcut } from "../../keyboard/registry";
import { useAccounts, useFolders, useLabels, useSettings, useSplits } from "../../queries/hooks";
import { SPLIT_IMPORTANT, SPLIT_OTHER, useUi, workspaceScreen } from "../../stores/ui";
import { useBundles } from "../../lib/useBundles";
import { useReadingPane } from "../../lib/layout";
import { SplitTabs } from "../inbox/SplitTabs";
import { IconButton } from "../ui/Button";
import { SyncControl } from "./SyncControl";
import { RagIndexingIndicator } from "./RagIndexing";
import { UpdateAvailableButton } from "./UpdateAvailableButton";

export function TopBar() {
  const { t } = useTranslation();
  const view = useUi((s) => s.view);
  const folderFilter = useUi((s) => s.folderFilter);
  const calendarScreen = useUi((s) => s.calendarScreen);
  const subscriptionsScreen = useUi((s) => s.subscriptionsScreen);
  const searchOpen = useUi((s) => s.searchOpen);
  const offline = useUi((s) => s.offline);
  const syncStatuses = useUi((s) => s.syncStatuses);
  const keySequence = useUi((s) => s.keySequence);
  const accountFilter = useUi((s) => s.accountFilter);
  const set = useUi((s) => s.set);
  const hint = useShortcutHint();
  const { data: folders } = useFolders(accountFilter);
  const { data: settings } = useSettings();
  // Avatar inbox UI: a search icon in the bar.
  const avatarUi = settings?.inboxUi === "avatar";
  // On the inbox list the split tabs are the bar's title, as one row.
  const screen = useUi(workspaceScreen);
  const { hideTabs, inBundle } = useBundles();
  const splitId = useUi((s) => s.splitId);
  const labelFilter = useUi((s) => s.labelFilter);
  const { data: splits } = useSplits();
  const { data: labels } = useLabels();
  // Three panes keep the list, and so its tabs, beside an open email.
  const panes = useReadingPane();
  const inlineTabs = (screen === "inbox" || (panes && screen === "conversation" && !searchOpen))
    && view === "inbox" && !hideTabs;
  const sync = aggregateSyncStatuses(syncStatuses, accountFilter);
  const { data: accounts } = useAccounts();
  const manualSyncBusy = useManualSyncBusy(accountFilter);
  const syncing = manualSyncBusy || sync.foregroundSyncing;
  const syncAccount = accounts?.find((a) => a.id === accountFilter);
  const syncLabel = syncAccount
    ? t("common:topbar.syncMailAccount", { account: accountLabel(syncAccount) })
    : t("common:topbar.syncMail");
  const syncMail = () => {
    syncNowAndRefresh(accountFilter).catch((error) => {
      useUi.getState().pushToast({
        kind: "error",
        message: t("common:topbar.syncFailed", { detail: errorMessage(error) }),
      });
    });
  };

  const calendarToday = hint("calendar-today");
  const calendarWeek = hint("calendar-week");
  const composeKey = hint("compose");
  const settingsKey = hint("open-settings");

  const activeFolder = folders?.find((f) => f.id === folderFilter);
  const title = subscriptionsScreen
    ? t("inbox:subscriptions.title")
    : searchOpen
      ? t("common:topbar.search")
      : calendarScreen
        ? t("common:sidebar.calendar")
        : activeFolder
          ? folderLeafName(activeFolder)
          : inBundle
            ? (labelFilter != null
                ? labels?.find((l) => l.id === labelFilter)?.name
                : splitId === SPLIT_OTHER
                  ? t("inbox:split.other")
                  : splits?.find((sp) => sp.id === splitId)?.name) ?? t(`common:view.${view}`)
            : t(`common:view.${view}`);

  return (
    <header
      data-tauri-drag-region
      className="relative z-30 flex h-12 shrink-0 items-center gap-2 bg-bg1 px-4 select-none"
    >
      <IconButton
        icon="menu"
        label={t("common:topbar.menu")}
        title={withShortcut(t("common:topbar.menu"), hint("toggle-sidebar"))}
        className="-ml-1"
        onClick={toggleSidebar}
      />
      {inlineTabs ? (
        <SplitTabs inline />
      ) : (
        <>
          {/* Tabs hidden behind bundles (#226): a bundle's tab stands alone,
              with a way back. Esc goes back too. */}
          {inBundle && !searchOpen && !calendarScreen && !subscriptionsScreen && (
            <IconButton
              icon="chevronLeft"
              label={t("common:focus.backToImportant")}
              title={`${t("common:focus.backToImportant")} (Esc)`}
              className="-me-2"
              onClick={() => useUi.getState().selectInboxTab({ splitId: SPLIT_IMPORTANT })}
            />
          )}
          <span className="min-w-0 truncate px-2.5 text-base font-semibold text-ink">{title}</span>
        </>
      )}

      {keySequence && (
        <span className="co-fade-in co-kbd" data-keep-shortcuts title={t("common:topbar.waitingForChord")}>
          {keySequence.toUpperCase()} …
        </span>
      )}

      <div className="min-w-4 grow" />

      {offline && (
        <span className="co-chip !border-transparent !bg-bg2 !text-ink-muted text-xs">
          <span className="size-1.5 rounded-full bg-danger" /> {t("common:topbar.offline")}
        </span>
      )}

      <RagIndexingIndicator />
      <SyncControl
        syncing={syncing}
        statusLabel={t("common:topbar.checkingMail")}
        buttonLabel={syncLabel}
        onSync={syncMail}
      />

      {avatarUi && (
        <IconButton
          icon="search"
          label={t("common:topbar.search")}
          title={withShortcut(t("common:topbar.search"), hint("search"))}
          onClick={() => useUi.getState().openSearch()}
        />
      )}

      <IconButton
        icon="edit"
        label={t("common:topbar.compose")}
        title={
          composeKey
            ? t("common:topbar.composeWithShortcut", { shortcut: composeKey })
            : t("common:topbar.compose")
        }
        onClick={() => useUi.getState().openComposer({ mode: "new" })}
      />

      <IconButton
        icon={calendarScreen ? "mail" : "calendar"}
        label={
          calendarScreen
            ? t("common:topbar.mail")
            : calendarToday && calendarWeek
              ? t("common:topbar.calendar", { today: calendarToday, week: calendarWeek })
              : t("common:sidebar.calendar")
        }
        onClick={() => {
          const s = useUi.getState();
          s.set(
            s.calendarScreen
              ? { calendarScreen: false, calendarFocusDay: null }
              : { calendarScreen: true, calendarDrawer: null, calendarFocusDay: null },
          );
        }}
      />

      <UpdateAvailableButton />

      <IconButton
        icon="settings"
        label={t("common:topbar.settings")}
        title={
          settingsKey
            ? t("common:topbar.settingsWithShortcut", { shortcut: settingsKey })
            : t("common:topbar.settings")
        }
        onClick={() => set({ panel: "settings" })}
      />

    </header>
  );
}
