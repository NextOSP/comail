import { getCurrentWebview } from "@tauri-apps/api/webview";
import { useEffect, useLayoutEffect, useMemo, useRef } from "react";
import { useTranslation } from "react-i18next";
import { CalendarDrawer } from "./components/calendar/CalendarDrawer";
import { CalendarScreen } from "./components/calendar/CalendarScreen";
import { EventCreate } from "./components/calendar/EventCreate";
import { EventDetailPopover } from "./components/calendar/EventDetailPopover";
import { CommandPalette } from "./components/palette/CommandPalette";
import { Composer } from "./components/compose/Composer";
import { useComposeWindows } from "./components/compose/composeBridge";
import { AttachmentPreviewModal } from "./components/thread/AttachmentPreviewModal";
import { ConversationScreen } from "./components/thread/ConversationScreen";
import { FpsMeter } from "./components/common/FpsMeter";
import { InboxScreen } from "./components/inbox/InboxScreen";
import { SidePane } from "./components/inbox/ContactPane";
import { MovePopover } from "./components/common/MovePopover";
import { ArchiveFolderDialog } from "./components/common/ArchiveFolderDialog";
import { PermanentDeleteDialog } from "./components/common/PermanentDeleteDialog";
import { LabelPopover } from "./components/common/LabelPopover";
import { ThreadContextMenu } from "./components/inbox/ThreadContextMenu";
import { AddAccountModal } from "./components/onboarding/Onboarding";
import { OnboardingFlow } from "./components/onboarding/OnboardingFlow";
import { SearchScreen } from "./components/search/SearchScreen";
import { SubscriptionsScreen } from "./components/subscriptions/SubscriptionsScreen";
import { useSidebarDocked } from "./lib/sidebar";
import { useBetaUi } from "./lib/betaUi";
import { checkNotice } from "./lib/notice";
import { useReadingPane } from "./lib/layout";
import { ReadingPane } from "./components/inbox/ReadingPane";
import { FocusShell } from "./components/focus/FocusShell";
import { installHoverTarget } from "./keyboard/hoverTarget";
import { BetaInvite } from "./components/common/BetaInvite";
import { Sidebar } from "./components/common/Sidebar";
import { SettingsPanel } from "./components/settings/SettingsPanel";
import { dataNoticeText } from "./components/settings/DataLocationSettings";
import { ShortcutHelp } from "./components/common/ShortcutHelp";
import { SnippetsPanel } from "./components/settings/SnippetsPanel";
import { SplitsPanel } from "./components/settings/SplitsPanel";
import { LabelsPanel } from "./components/settings/LabelsPanel";
import { SnoozePopover } from "./components/common/SnoozePopover";
import { SplitPopover } from "./components/common/SplitPopover";
import { Toasts } from "./components/common/Toasts";
import { ErrorBoundary } from "./components/common/ErrorBoundary";
import { TopBar } from "./components/common/TopBar";
import { UpdateAvailableButton } from "./components/common/UpdateAvailableButton";
import i18n, { setLanguage } from "./i18n";
import { ALL_COMMANDS } from "./keyboard/commands";
import {
  installIframeFocusGuard,
  installKeyboard,
  installMouseNav,
  registerCommands,
  setKeyOverrides,
} from "./keyboard/registry";
import { call } from "./ipc/commands";
import { errorMessage } from "./ipc/errors";
import { refreshAvailableUpdate, useAvailableUpdate } from "./lib/availableUpdate";
import { useAutoDownloadUpdates } from "./lib/autoDownloadUpdates";
import { discardStaleDownload, downloadAvailableUpdateAutomatically } from "./lib/useInstallUpdate";
import { applyAccent, DEFAULT_ACCENT } from "./lib/accent";
import { applyFont } from "./lib/font";
import { setDateFormat } from "./lib/dateLocale";
import { initSounds } from "./lib/sound";
import { zoomPercent } from "./lib/zoom";
import { inlineThreadOrder } from "./lib/listItems";
import { useBundles } from "./lib/useBundles";
import { useDockBadge } from "./queries/dockBadge";
import { useBackendEvents } from "./queries/events";
import { suggestOldCopies } from "./queries/server";
import { flattenThreads, useAccounts, useGmailLabelFolders, useLabels, useSearch, useSettings, useThreads } from "./queries/hooks";
import { PREVIEW_ONBOARDING, useUi, workspaceScreen } from "./stores/ui";

registerCommands(ALL_COMMANDS);

export default function App() {
  useBackendEvents();
  useDockBadge();
  useThemeSync();
  useKeyOverridesSync();
  useDateFormatSync();
  useAppUpdateChecks();
  useDataLocationNotice();
  useComposeWindows();

  useEffect(() => installKeyboard(), []);
  useEffect(() => installMouseNav(), []);
  useEffect(() => installHoverTarget(), []);
  useEffect(() => installIframeFocusGuard(), []);
  useEffect(() => initSounds(), []);

  const { data: accounts, isLoading: accountsLoading } = useAccounts();
  const openThreadId = useUi((s) => s.openThreadId);
  const composer = useUi((s) => s.composer);
  const screen = useUi(workspaceScreen);
  const settingsOpen = useUi((s) => s.panel === "settings");
  const inboxEmpty = useInboxEmpty();
  const accountId = useUi((s) => s.accountFilter);
  const labelId = useUi((s) => s.labelFilter);
  const { data: labels } = useLabels();
  const gmailFolders = useGmailLabelFolders(accountId);
  useEffect(() => {
    if (gmailFolders.length && labels?.some((label) => label.id === labelId && label.isAuto)) {
      useUi.getState().selectInboxTab({});
    }
  }, [gmailFolders, labels, labelId]);

  // Stay in setup after connecting the first account, until the final step.
  useLayoutEffect(() => {
    if (screen !== "onboarding" && !accountsLoading && accounts?.length === 0) {
      useUi.getState().set({ onboardingOpen: true });
    }
  }, [accountsLoading, accounts?.length, screen]);

  // Tell the backend the UI is up: it holds back the account sync - whose
  // OAuth token loads are the first OS keyring access - until the window has
  // something to show behind a keychain prompt. The window also launches
  // hidden (no white flash of unstyled webview) and is revealed here, unless
  // it should stay in the tray: launched minimized at sign-in, or closed to
  // the tray before this webview reloaded.
  useEffect(() => {
    void call("ui_ready", {});
    void (async () => {
      if (!("__TAURI_INTERNALS__" in window)) return;
      try {
        if (await call("main_window_stays_hidden", {})) return;
        const { getCurrentWindow } = await import("@tauri-apps/api/window");
        const win = getCurrentWindow();
        if (!(await win.isVisible())) {
          await win.show();
          await win.setFocus();
        }
      } catch {
        /* the window may already be visible */
      }
    })();
  }, []);

  // Replies/forwards render inside the conversation (thread stays visible);
  // only a brand-new message takes over the screen as its own compose view.
  const sidebarDocked = useSidebarDocked();
  const beta = useBetaUi();
  // Three panes (Settings > Appearance > Layout): the list stays beside the
  // open email, and search results take the list's place.
  const panes = useReadingPane()
    && (screen === "inbox" || screen === "conversation" || screen === "search");

  const mailWorkspace = (
    <>
      {screen === "inbox" && inboxEmpty && !beta && <AppBackdrop />}
      {/* Classic: the top bar heads the main column (below); while accounts
          load it spans the window. */}
      {accountsLoading && !PREVIEW_ONBOARDING && screen !== "onboarding" && !beta && <TopBar />}

      {accountsLoading && !PREVIEW_ONBOARDING ? (
        <div className="flex flex-1 items-center justify-center">
          <span className="co-spinner size-5 rounded-full border-2 border-hairline-strong border-t-accent" />
        </div>
      ) : screen === "onboarding" ? (
        <OnboardingFlow onDone={() => {
          useUi.getState().set({ onboardingOpen: false });
          void suggestOldCopies();
        }} />
      ) : beta ? (
        // BETA: the Focus shell (kit) replaces the top bar, sidebar, and
        // screens; the shared overlays below still serve it.
        <FocusShell screen={screen} />
      ) : (
        <div className="relative flex min-h-0 flex-1 overflow-hidden">
          <Sidebar docked={sidebarDocked} />
          {/* Main column: top bar over the list. The open conversation draws
              its own header row instead. */}
          <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
          {screen !== "conversation" || panes ? <TopBar /> : <UpdateAvailableButton reader />}
          <div className="flex min-h-0 min-w-0 flex-1 overflow-hidden">
          {panes ? (
            <ReadingPane />
          ) : (
          <ErrorBoundary resetKey={`${screen}:${openThreadId ?? ""}`}>
            {screen === "compose" ? (
              <Composer
                key={`${composer!.mode}-${composer!.replyTo?.id ?? "new"}-${composer!.draftId ?? 0}`}
                state={composer!}
              />
            ) : screen === "calendar" ? (
              <CalendarScreen />
            ) : screen === "subscriptions" ? (
              <SubscriptionsScreen />
            ) : screen === "conversation" ? (
              <ConversationScreen threadId={openThreadId!} />
            ) : screen === "search" ? (
              <SearchScreen />
            ) : (
              <InboxScreen />
            )}
          </ErrorBoundary>
          )}
          </div>
          </div>
          {/* Who the thread is with: full height beside the list, search
              results and the open conversation, on wide windows. */}
          {!panes && (screen === "conversation" || screen === "search" || (screen === "inbox" && !inboxEmpty)) && (
            <SidePane className="hidden w-[340px] shrink-0 border-l border-hairline bg-bg1 xl:flex" />
          )}
          <CalendarDrawer />
        </div>
      )}
    </>
  );

  return (
    <div className="relative isolate flex h-full flex-col bg-bg0 text-ink">
      <ThreadOrderSync />
      {/* Keep the mail workspace mounted so returning preserves drafts, selection and scroll. */}
      <div className={settingsOpen ? "hidden" : "contents"} inert={settingsOpen}>
        {mailWorkspace}
      </div>
      <SettingsPanel />
      {!beta && <CommandPalette />}
      <SnoozePopover />
      <MovePopover />
      <PermanentDeleteDialog />
      <ArchiveFolderDialog />
      <LabelPopover />
      <ThreadContextMenu />
      <SplitPopover />
      {screen !== "onboarding" && <EventCreate />}
      {screen !== "onboarding" && <EventDetailPopover />}
      <AttachmentPreviewModal />
      <ShortcutHelp />
      <SnippetsPanel />
      <SplitsPanel />
      <LabelsPanel />
      {screen !== "onboarding" && <AddAccountOverlay />}
      <Toasts />
      {/* One-time invite to the Focus layout for people on the classic UI,
          once they have an account and are past setup. */}
      <BetaInvite ready={screen !== "onboarding" && !accountsLoading && (accounts?.length ?? 0) > 0} />
      <FpsMeter />
    </div>
  );
}

const UPDATE_CHECK_INTERVAL = 60 * 60 * 1000;

function useAppUpdateChecks() {
  const version = useAvailableUpdate();
  const autoDownload = useAutoDownloadUpdates();
  const lastCheck = useRef<number | null>(null);

  useEffect(() => {
    const check = () => {
      if (document.hidden || !navigator.onLine) return;
      const now = Date.now();
      if (lastCheck.current != null && now - lastCheck.current < UPDATE_CHECK_INTERVAL) return;
      lastCheck.current = now;
      void refreshAvailableUpdate().catch(() => {});
      void checkNotice();
    };
    check();
    const timer = window.setInterval(check, UPDATE_CHECK_INTERVAL);
    window.addEventListener("focus", check);
    window.addEventListener("online", check);
    document.addEventListener("visibilitychange", check);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("focus", check);
      window.removeEventListener("online", check);
      document.removeEventListener("visibilitychange", check);
    };
  }, []);

  useEffect(() => {
    void (async () => {
      // A newer release than the one already downloaded replaces it.
      await discardStaleDownload(version);
      if (version && autoDownload) await downloadAvailableUpdateAutomatically();
    })();
  }, [version, autoDownload]);
}

let dataNoticeShown = false;

/**
 * Tell the user once per launch what happened to the data folder at startup:
 * a move scheduled in Settings finished or failed, or the custom folder was
 * unavailable and comail fell back to the default one.
 */
function useDataLocationNotice() {
  const { t } = useTranslation();
  const pushToast = useUi((s) => s.pushToast);
  useEffect(() => {
    if (dataNoticeShown) return;
    let cancelled = false;
    void call("data_location_status", {})
      .then((report) => {
        const notice = report.notice;
        if (cancelled || !notice || dataNoticeShown) return;
        dataNoticeShown = true;
        const ok = notice.kind === "moved" || notice.kind === "switched_to_existing";
        pushToast({
          kind: ok ? "info" : "error",
          message: dataNoticeText(t, notice, report.dataDir),
          actionLabel: t("settings:storage.openSettings"),
          onAction: () => useUi.getState().set({ panel: "settings", settingsTab: "storage" }),
          durationMs: ok ? 12000 : 60000,
        });
      })
      .catch(() => {
        // best effort; Settings > Storage shows the same notice
      });
    return () => {
      cancelled = true;
    };
  }, [t, pushToast]);
}

/**
 * Whether the currently visible inbox list is empty (inbox-zero). Mirrors the
 * `empty` computation in InboxScreen; the query is shared via react-query so
 * this costs no extra fetch.
 */
function useInboxEmpty(): boolean {
  const view = useUi((s) => s.view);
  const splitId = useUi((s) => s.splitId);
  const labelFilter = useUi((s) => s.labelFilter);
  const folderFilter = useUi((s) => s.folderFilter);
  const accountFilter = useUi((s) => s.accountFilter);
  const query = useThreads(
    view,
    view === "inbox" ? splitId : null,
    accountFilter,
    labelFilter,
    folderFilter,
  );
  return !query.isLoading && flattenThreads(query.data).length === 0;
}

/**
 * Ambient animated backdrop behind the inbox. Three slow-drifting colour blobs
 * (theme accent/info/star) whose softness is baked into their radial-gradient
 * alpha - motion is pure GPU transform, so unlike a blurred layer it doesn't
 * pin WebKitGTK's compositor. Sits at z-0 under the z-10 content and shows
 * through the translucent glass chrome and inbox-zero screen. Only mounted on
 * inbox-zero - with mail still in the list the chrome sits on
 * plain opaque bg0.
 */
function AppBackdrop() {
  return (
    <div className="co-backdrop" aria-hidden>
      <div className="co-blob co-blob--1" />
      <div className="co-blob co-blob--2" />
      <div className="co-blob co-blob--3" />
    </div>
  );
}

/** Add-account (onboarding form) shown as a modal on demand from Settings. */
function AddAccountOverlay() {
  const open = useUi((s) => s.addAccountOpen);
  const set = useUi((s) => s.set);
  if (!open) return null;
  return <AddAccountModal onClose={() => set({ addAccountOpen: false })} />;
}

/**
 * Keeps ui.visibleThreadIds in sync with the current list order so
 * J/K + auto-advance work identically from the list, a conversation,
 * or search results.
 */
function ThreadOrderSync() {
  const view = useUi((s) => s.view);
  const splitId = useUi((s) => s.splitId);
  const labelFilter = useUi((s) => s.labelFilter);
  const folderFilter = useUi((s) => s.folderFilter);
  const accountFilter = useUi((s) => s.accountFilter);
  const searchOpen = useUi((s) => s.searchOpen);
  const searchQuery = useUi((s) => s.searchQuery);
  const set = useUi((s) => s.set);

  const threadsQuery = useThreads(
    view,
    view === "inbox" ? splitId : null,
    accountFilter,
    labelFilter,
    folderFilter,
  );
  const searchResults = useSearch(searchOpen ? searchQuery : "", accountFilter);
  const { bundles, inline } = useBundles();
  const expandedBundles = useUi((s) => s.expandedBundles);

  const ids = useMemo(() => {
    if (searchOpen) {
      return searchQuery.trim() ? (searchResults.data?.threads ?? []).map((t) => t.id) : [];
    }
    const threads = flattenThreads(threadsQuery.data);
    return (inline ? inlineThreadOrder(threads, bundles, expandedBundles) : threads).map((t) => t.id);
  }, [searchOpen, searchQuery, searchResults.data, threadsQuery.data, inline, bundles, expandedBundles]);

  useEffect(() => {
    const { visibleThreadIds: cur, selection, selectAnchorId } = useUi.getState();
    if (cur.length === ids.length && cur.every((v, i) => v === ids[i])) return;
    if (selection.length > 0 || selectAnchorId != null) {
      const visible = new Set(ids);
      set({
        visibleThreadIds: ids,
        selection: selection.filter((id) => visible.has(id)),
        selectAnchorId: selectAnchorId != null && visible.has(selectAnchorId) ? selectAnchorId : null,
      });
    } else {
      set({ visibleThreadIds: ids });
    }
  }, [ids, set]);

  return null;
}

/** Applies the date and time format (#217). Formatting reads it at render
 *  time, so a change re-renders every translated screen to pick it up. */
export function useDateFormatSync() {
  const { data: settings } = useSettings();
  const region = settings?.dateRegion;
  const cycle = settings?.hourCycle;
  useEffect(() => {
    if (setDateFormat({ region, hourCycle: cycle })) i18n.emit("languageChanged", i18n.language);
  }, [region, cycle]);
}

/** Feeds the user's rebound shortcuts (Settings > Shortcuts) to the keymap. */
export function useKeyOverridesSync() {
  const { data: settings } = useSettings();
  const overrides = settings?.keyboardShortcuts;
  useEffect(() => setKeyOverrides(overrides), [overrides]);
}

/** Applies appearance settings and follows the OS in system theme mode. */
export function useThemeSync() {
  const { data: settings } = useSettings();
  const theme = useUi((s) => s.theme);
  const accountFilter = useUi((s) => s.accountFilter);
  const set = useUi((s) => s.set);
  const accountThemes = settings?.accountThemes;
  const accentColor = settings?.accentColor ?? DEFAULT_ACCENT;
  // A per-account theme override only applies while the inbox is filtered to
  // that one account. The "All accounts" view (no filter) always uses the
  // global theme - even with a single account connected - so the Preferences
  // theme control never looks dead.
  const effectiveAccountId = accountFilter;

  useEffect(() => {
    if (settings?.theme && settings.theme !== useUi.getState().theme) {
      set({ theme: settings.theme });
    }
  }, [settings?.theme, set]);

  // Follow the persisted interface font.
  const fontFamily = settings?.fontFamily;
  useEffect(() => {
    if (fontFamily === undefined) return;
    applyFont(fontFamily, () =>
      useUi.getState().pushToast({
        kind: "error",
        message: i18n.t("settings:font.loadFailed", { name: fontFamily }),
      }),
    );
  }, [fontFamily]);

  const higherDarkContrast = settings?.higherDarkContrast === true;
  useLayoutEffect(() => {
    document.documentElement.toggleAttribute("data-higher-dark-contrast", higherDarkContrast);
  }, [higherDarkContrast]);

  const zoom = zoomPercent(settings?.zoomPercent) / 100;
  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) {
      // Browser preview: no CSS zoom. floating-ui (every Radix menu and
      // popover) doesn't account for zoom on <html> and placed menus off by
      // the zoom factor, pushing right-aligned ones off the window's edge.
      // The browser's own zoom (Cmd +/-) scales everything correctly.
      document.documentElement.style.zoom = "";
      return;
    }
    void getCurrentWebview().setZoom(zoom).catch((err) =>
      useUi.getState().pushToast({
        kind: "error",
        message: i18n.t("settings:zoom.failed", { detail: errorMessage(err) }),
      }),
    );
  }, [zoom]);

  // Follow the persisted language setting.
  useEffect(() => {
    if (settings?.language) setLanguage(settings.language);
  }, [settings?.language]);

  useEffect(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    // The active account may override the global theme; "All accounts" and
    // accounts with no override fall back to the global setting. A per-account
    // value of "system" (the default the account picker shows) means "inherit
    // the global theme", not a hard OS-follow override - otherwise the global
    // theme control looks dead while an account silently pins the theme.
    const override =
      effectiveAccountId != null ? accountThemes?.[String(effectiveAccountId)] : undefined;
    const chosen = override && override !== "system" ? override : theme;
    const apply = () => {
      const resolved = chosen === "system" ? (mq.matches ? "carbon" : "snow") : chosen;
      document.documentElement.dataset.theme = resolved;
      applyAccent(accentColor, resolved);
      try {
        localStorage.setItem("comail:theme", resolved);
      } catch {
        /* ignore */
      }
    };
    apply();
    if (chosen === "system") {
      mq.addEventListener("change", apply);
      return () => mq.removeEventListener("change", apply);
    }
  }, [theme, effectiveAccountId, accountThemes, accentColor]);
}
