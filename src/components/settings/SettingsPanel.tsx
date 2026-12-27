import { openUrl } from "@tauri-apps/plugin-opener";
import { useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import i18n, {
  setLanguage,
  SUPPORTED_LANGUAGES,
  SYSTEM_LANGUAGE,
} from "../../i18n";
import { TRANSLATE_LANGUAGES, baseLanguage, languageName } from "../../lib/translate";
import { call } from "../../ipc/commands";
import { errorMessage } from "../../ipc/errors";
import { appVersion } from "../../ipc/updater";
import { refreshAvailableUpdate, useAvailableUpdate } from "../../lib/availableUpdate";
import { setAutoDownloadUpdates, useAutoDownloadUpdates } from "../../lib/autoDownloadUpdates";
import { HEATMAP_OPACITY, heatmapLevel } from "../../lib/heatmap";
import { advanceUpdate, updateStatusText, useUpdateInstallStatus } from "../../lib/useInstallUpdate";
import type {
  AiAutomationRule,
  AiTier,
  TranslateEngine,
  Settings,
  SyncBackgroundPhase,
  SyncState,
  SyncStatus,
} from "../../ipc/types";
import { automationRisk, automationRiskMessage } from "../../lib/automationRisk";
import { syncNowAndRefresh, useManualSyncBusy } from "../../lib/syncNow";
import { normalizeSyncStatus } from "../../lib/syncStatus";
import { inboxTabOrder } from "../../lib/splitOrder";
import { EMBEDDING_MODELS, modelDownloadNeeded, modelPhase } from "../../lib/embeddingModels";
import { queryClient } from "../../queries/client";
import { updateSettings } from "../../queries/settings";
import { clearRecentSearches } from "../../lib/recentSearches";
import {
  useAccounts,
  useAiModels,
  useAiStatus,
  useEmailStats,
  useEmbeddingStatus,
  useLabels,
  useLearnVoice,
  useSettings,
  useSplits,
  useTabTotals,
} from "../../queries/hooks";
import { commandScore } from "../../keyboard/commandScore";
import { useUi, type SettingsTab } from "../../stores/ui";
import { AccountsSection } from "./AccountsSettings";
import { CalendarSettings } from "./CalendarSettings";
import { ContactsSettings } from "./ContactsSettings";
import { SignaturesSection } from "./SignaturesSettings";
import { TranslateNeverSetting } from "./TranslateNeverSetting";
import { InboxUiPicker } from "./InboxUiPicker";
import { StartupSection } from "./StartupSettings";
import { ThemeColorEditor } from "./ThemeColorEditor";
import { ThemeModePicker, ZoomSteps } from "./ThemeControls";
import { TransferSettings } from "./TransferSettings";
import { CLIENT_LOGOS } from "./mcpLogos";
import { OpenTracking } from "./server/OpenTracking";
import { ServerSettings } from "./server/ServerSettings";
import { DataLocationSettings } from "./DataLocationSettings";
import {
  setBetaFullWidth,
  setFocusThreadStyle,
  useFocusThreadStyle,
  type FocusThreadStyle,
  setBetaReaderFullWidth,
  setFocusOpenMotion,
  FOCUS_OPEN_DELAYS,
  FOCUS_OPEN_DURATIONS,
  setFocusCommandBar,
  setFocusFolderTree,
  setFocusMailboxBar,
  setFocusToolbarIcons,
  useBetaFullWidth,
  useBetaReaderFullWidth,
  useFocusOpenMotion,
  useBetaUi,
  useFocusCommandBar,
  useFocusFolderTree,
  useFocusMailboxBar,
  useFocusToolbarIcons,
  type FocusCommandBar,
} from "../../lib/betaUi";
import { LabelsSection } from "./LabelsPanel";
import { McpSection } from "./McpSettings";
import a from "./aiSettings.module.css";
import { fx, FxButton, FxInput, FxSearch, FxTextarea } from "./betaKit";
import { LayoutPicker } from "./LayoutPicker";
import {
  ACCENT_PRESETS,
  accentHex,
  DEFAULT_ACCENT,
  isCustomAccent,
} from "../../lib/accent";
import { FONT_PRESETS, normalizeFontFamily } from "../../lib/font";
import { DEFAULT_ZOOM_PERCENT, ZOOM_LEVELS, zoomPercent } from "../../lib/zoom";
import { setShowShortcutHints, useShowShortcutHints } from "../../lib/shortcutHints";
import { clearRoutingTag, isRoutingTag, splitModelTags, tagsFor, toggleModelTag } from "../../lib/modelTags";
import { usesOpenRouter } from "../../lib/openrouter";
import { formatSize, IS_MAC } from "../../lib/format";
import { ShortcutsSection } from "./ShortcutsSettings";
import { SnippetsSection } from "./SnippetsPanel";
import { SplitInboxSection } from "./SplitsPanel";
import { CategoriesEditor } from "./CategoriesEditor";
import { AiUsageDashboard } from "./AiUsageDashboard";
import { DecisionSettings } from "./DecisionSettings";
import { RulesEditor } from "./RulesEditor";
import { AiBadge } from "../ui/Ai";
import { Icon } from "../ui/Icon";
import {
  Button,
  Checkbox,
  EmptyState,
  IconButton,
  inputCls,
  PageHeader,
  Segmented,
  Select,
  SettingRow,
  SettingsGroup,
  Toggle,
} from "./panelKit";
import { dateLocale, REGION_FORMATS } from "../../lib/dateLocale";

/** Endonyms for the language picker - a language is named in its own language. */
const LANGUAGE_NAMES: Record<string, string> = {
  en: "English",
  es: "Español",
  fr: "Français",
  zh: "中文",
  vi: "Tiếng Việt",
};

const DEFAULT_SETTINGS: Settings = {
  theme: "system",
  accentColor: DEFAULT_ACCENT,
  fontFamily: "",
  zoomPercent: DEFAULT_ZOOM_PERCENT,
  higherDarkContrast: false,
  language: "system",
  calendarWeekStart: "monday",
  inboxUi: "classic",
  showSenderPhotos: true,
  showBundles: true,
  tabCounts: "unread",
  inlineBundles: false,
  hideTabsWithBundles: false,
  hideEmptyTabs: [],
  undoSendSeconds: 10,
  openTracking: false,
  loadRemoteImages: false,
  aiBaseUrl: "",
  aiZeroRetention: true,
  aiModel: "",
  aiModelInstant: "",
  aiModelCheap: "",
  aiModelIntelligent: "",
  aiTierAsk: "intelligent",
  aiTierDraft: "intelligent",
  aiTierSummarize: "instant",
  aiTierVoice: "cheap",
  googleClientId: "",
  googleClientSecret: "",
  zoomClientId: "",
  msClientId: "",
  msClientSecret: "",
  embeddingBackend: "local",
  embeddingModel: "bge-small-en-v1.5",
  aiQuickReplies: true,
  voiceDrafting: false,
  voiceProfile: "",
  voiceLearnedAt: 0,
  meetingNotifyLeadMinutes: 10,
  notificationsEnabled: true,
  notificationScope: "important",
  notificationTabs: [],
  soundEnabled: true,
  sendSoundEnabled: true,
  notificationBodyExcerpt: false,
  copyVerificationCodes: true,
  autoAdvance: true,
  archiveMarksRead: false,
  leaveAfterReply: false,
  selectAdvance: true,
  expandAllMessages: false,
  composeInWindow: false,
  hoverActions: true,
  escToPrimaryTab: true,
  dragSelect: true,
  unsubscribeArchiveOffer: true,
  autoLabelsEnabled: true,
  showGmailLabelTabs: false,
  aiCategorize: false,
  aiCategoryPrompt: "",
  aiAutomationRules: [],
  decisionProvider: "off",
  decisionBaseUrl: "",
  decisionFormat: "openrouter",
  decisionModel: "",
  decisionMinConfidence: 0.6,
  decisionBackups: [],
  decisionUseCategories: true,
  decisionUseRules: true,
  decisionUseSplits: true,
  decisionChatFallback: true,
  aiCategoryDescriptions: {},
  mcpEnabled: false,
  mcpPort: 47823,
  mcpAllowDrafts: true,
  mcpAllowSend: false,
  mcpAllowActions: false,
  mcpAllowPermanentDelete: false,
  mcpAllowSettings: false,
  mcpAllowCalendar: false,
  mcpInstructions: "",
  aiTierCategorize: "instant",
  translateEngine: "llm",
  aiTierTranslate: "intelligent",
  translateTarget: "",
  translateOffer: true,
  translateNever: [],
  groupByDate: true,
  contactSuggestAllAccounts: false,
  dockBadgeEnabled: true,
  dockBadgeSource: "inbox",
  trayBadgeEnabled: true,
  signatures: {},
  signatureList: [],
  signatureDefaults: {},
  accountThemes: {},
  showAccountBadges: true,
  accountMarker: "label",
  dateRegion: "",
  hourCycle: "auto",
  startMinimized: false,
  showMessagePreviews: true,
  accountColors: {},
  accountShortNames: {},
  keyboardShortcuts: {},
};

function SettingsNavIcon({ tab }: { tab: SettingsTab }) {
  if (tab === "ai") return <Icon name="sparkle" size={18} />;
  const paths: Record<Exclude<SettingsTab, "ai" | "theme">, React.ReactNode> = {
    appearance: (
      <>
        <circle cx="12" cy="12" r="9" />
        <path d="M12 3a9 9 0 0 0 0 18z" fill="currentColor" stroke="none" />
      </>
    ),
    notifications: (
      <>
        <path d="M6 9a6 6 0 0 1 12 0c0 5 2 6.5 2 6.5H4S6 14 6 9" />
        <path d="M10 19a2 2 0 0 0 4 0" />
      </>
    ),
    reading: (
      <>
        <rect x="3" y="5" width="18" height="14" rx="2" />
        <path d="M3 7l9 6 9-6" />
      </>
    ),
    compose: (
      <>
        <path d="M4 20h4L19 9l-4-4L4 16z" />
        <path d="M13 7l4 4" />
      </>
    ),
    calendar: (
      <>
        <rect x="3" y="5" width="18" height="16" rx="2" />
        <path d="M3 10h18M8 3v4M16 3v4" />
      </>
    ),
    shortcuts: (
      <>
        <rect x="2" y="6" width="20" height="12" rx="2" />
        <path d="M6 10h.01M10 10h.01M14 10h.01M18 10h.01M8 14h8" />
      </>
    ),
    about: (
      <>
        <circle cx="12" cy="12" r="9" />
        <path d="M12 11v5M12 8h.01" />
      </>
    ),
    storage: (
      <>
        <ellipse cx="12" cy="6" rx="8" ry="3" />
        <path d="M4 6v12c0 1.7 3.6 3 8 3s8-1.3 8-3V6" />
        <path d="M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3" />
      </>
    ),
    stats: (
      <>
        <path d="M4 20V10M10 20V4M16 20v-7M22 20V7" />
        <path d="M2 20h22" />
      </>
    ),
    splits: (
      <>
        <rect x="3" y="4" width="7" height="16" rx="2" />
        <rect x="14" y="4" width="7" height="7" rx="2" />
        <rect x="14" y="15" width="7" height="5" rx="2" />
      </>
    ),
    snippets: (
      <>
        <path d="M6 3h9l4 4v14H6z" />
        <path d="M14 3v5h5M9 12h6M9 16h6" />
      </>
    ),
    labels: (
      <>
        <path d="M3 12V5a2 2 0 0 1 2-2h7l9 9-9 9z" />
        <circle cx="8" cy="8" r="1.5" />
      </>
    ),
    ai_automation: (
      <>
        <path d="M5 4v5M5 15v5M19 4v5M19 15v5M5 12h14" />
        <circle cx="5" cy="12" r="3" />
        <circle cx="19" cy="12" r="3" />
      </>
    ),
    mcp: (
      <>
        <rect x="3" y="4" width="18" height="12" rx="2" />
        <path d="M7 9l2 1.5L7 12M11 12h4M9 20h6M12 16v4" />
      </>
    ),
    rag: (
      <>
        <ellipse cx="10" cy="6" rx="6" ry="3" />
        <path d="M4 6v7c0 1.7 2.7 3 6 3 1 0 2-.1 2.8-.4M16 6v4" />
        <circle cx="17" cy="16" r="4" />
        <path d="M20 19l2 2" />
      </>
    ),
    accounts: (
      <>
        <circle cx="9" cy="8" r="3" />
        <path d="M3.5 20a5.5 5.5 0 0 1 11 0" />
        <circle cx="17" cy="9" r="2.5" />
        <path d="M15.5 15.5A5 5 0 0 1 21 20" />
      </>
    ),
    sync: (
      <>
        <path d="M20 7h-5V2" />
        <path d="M19 7a8 8 0 0 0-13.5-2L4 7" />
        <path d="M4 17h5v5" />
        <path d="M5 17a8 8 0 0 0 13.5 2L20 17" />
      </>
    ),
  };
  return (
    <svg
      width="18"
      height="18"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {paths[tab === "theme" ? "appearance" : tab]}
    </svg>
  );
}

export function SettingsPanel() {
  const { t } = useTranslation();
  const open = useUi((s) => s.panel === "settings");
  const requestedTab = useUi((s) => s.settingsTab);
  const set = useUi((s) => s.set);
  const sidebarPinned = useUi((s) => s.sidebarPinned);
  const { data: settings } = useSettings();
  const { data: splits } = useSplits();
  const { data: labels } = useLabels();
  const [tab, setTab] = useState<SettingsTab>("appearance");
  const [query, setQuery] = useState("");
  const focusPageHeading = useRef(false);
  const pageTitle = useRef<HTMLHeadingElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const beta = useBetaUi();

  const TAB_KEYS: SettingsTab[] = [
    "appearance",
    "theme",
    "notifications",
    "reading",
    "compose",
    "calendar",
    "shortcuts",
    "splits",
    "snippets",
    "labels",
    "ai",
    "ai_automation",
    "rag",
    "mcp",
    "accounts",
    "sync",
    "stats",
    "storage",
    "about",
  ];

  // Adopt a requested tab (sidebar chevron, "Split inbox rules" row, palette).
  useEffect(() => {
    if (open && requestedTab) {
      if ((TAB_KEYS as string[]).includes(requestedTab)) {
        setTab(requestedTab as SettingsTab);
        setQuery("");
      }
      set({ settingsTab: null });
    }
    // TAB_KEYS is a stable literal; excluded intentionally.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, requestedTab, set]);
  const showHints = useShowShortcutHints();

  useEffect(() => {
    if (!open) {
      setQuery("");
      return;
    }
    const previous = document.activeElement;
    pageTitle.current?.focus({ preventScroll: true });
    return () => {
      if (previous instanceof HTMLElement && previous.isConnected) {
        previous.focus({ preventScroll: true });
      }
    };
  }, [open]);

  useEffect(() => {
    if (content.current) content.current.scrollTop = 0;
  }, [tab, query, open]);

  if (!open) return null;
  const s = settings ?? DEFAULT_SETTINGS;
  const formatZoom = new Intl.NumberFormat(i18n.language, { style: "percent" });

  // The inbox tabs a "specific tabs" notification scope can pick from, keyed by
  // the same route keys the backend stores in `threads.routed_tab`.
  const notifyTabOptions = inboxTabOrder(
    splits,
    labels,
    s.autoLabelsEnabled !== false,
  ).map((item) => {
    if (item.kind === "important")
      return { key: "important", name: t("inbox:split.important") };
    if (item.kind === "other")
      return { key: "other", name: t("inbox:split.other") };
    if (item.kind === "split")
      return { key: `split:${item.id}`, name: item.name };
    return { key: `label:${item.id}`, name: item.name };
  });
  const toggleNotifyTab = (key: string, on: boolean) => {
    const next = on
      ? [...s.notificationTabs, key]
      : s.notificationTabs.filter((k) => k !== key);
    void updateSettings({ notificationTabs: next });
  };

  // Jump to a tab and drop out of search mode.
  const goTab = (next: SettingsTab) => {
    setTab(next);
    setQuery("");
  };

  const appearanceOpen = tab === "appearance" || tab === "theme";
  const sidebarTab = appearanceOpen ? "appearance" : tab;
  const TAB_LABELS: Record<SettingsTab, string> = {
    appearance: t("settings:section.appearance"),
    theme: t("settings:section.theme"),
    notifications: t("settings:section.notifications"),
    reading: t("settings:section.reading"),
    compose: t("settings:section.compose"),
    calendar: t("settings:section.calendar"),
    shortcuts: t("settings:section.shortcuts"),
    stats: t("settings:section.stats"),
    splits: t("settings:section.splitInbox"),
    snippets: t("settings:section.snippets"),
    labels: t("settings:section.labels"),
    ai: t("settings:section.ai"),
    ai_automation: t("settings:section.aiAutomation"),
    rag: t("settings:section.ragSearch"),
    mcp: t("settings:section.mcp"),
    accounts: t("settings:section.accounts"),
    sync: t("settings:section.sync"),
    storage: t("settings:section.storage"),
    about: t("settings:section.about"),
  };

  const TAB_GROUPS: { label: string; tabs: SettingsTab[] }[] = [
    {
      label: t("settings:navigation.general"),
      tabs: ["appearance", "notifications", "reading", "compose", "calendar", "shortcuts"],
    },
    {
      label: t("settings:navigation.organization"),
      tabs: ["splits", "snippets", "labels"],
    },
    {
      label: t("settings:navigation.intelligence"),
      tabs: ["ai", "ai_automation", "rag", "mcp"],
    },
    {
      label: t("settings:navigation.system"),
      tabs: ["accounts", "sync", "stats", "storage", "about"],
    },
  ];

  // Flat index of every setting, so search can jump straight to its tab.
  // `label` is localized (matches localized queries); `keywords` add English synonyms.
  const INDEX: { tab: SettingsTab; label: string; keywords: string }[] = [
    {
      tab: "about",
      label: t("settings:about.autoDownload"),
      keywords: "automatic updates download install restart version release",
    },
    {
      tab: "mcp",
      label: t("settings:section.mcp"),
      keywords:
        "mcp model context protocol claude code desktop chatgpt cursor vscode copilot windsurf codex gemini zed lm studio agent integration connector",
    },
    {
      tab: "stats",
      label: t("settings:section.stats"),
      keywords:
        "statistics analytics activity sent received email heatmap volume",
    },
    {
      tab: "appearance",
      label: t("settings:layout.label"),
      keywords:
        "layout three panes reading pane preview pane split view outlook columns classic beta ui focus new layout redesign command bar experimental",
    },
    {
      tab: "theme",
      label: t("settings:section.theme"),
      keywords: "appearance dark light snow carbon color",
    },
    {
      tab: "theme",
      label: t("settings:zoom.label"),
      keywords: "text size font scale enlarge magnify accessibility",
    },
    {
      tab: "theme",
      label: t("settings:font.label"),
      keywords: "font text typeface typography",
    },
    {
      tab: "theme",
      label: t("settings:darkContrast.label"),
      keywords: "dark mode text brightness readability accessibility",
    },
    {
      tab: "theme",
      label: t("settings:customColors.title"),
      keywords: "colors accent background base palette variables borders",
    },
    {
      tab: "theme",
      label: t("settings:accent.label"),
      keywords: "accent color colour highlight brand tint",
    },
    {
      tab: "notifications",
      label: t("settings:sound.label"),
      keywords: "sound chime audio new mail incoming",
    },
    {
      tab: "notifications",
      label: t("settings:sendSound.label"),
      keywords: "sound audio send sent whoosh outgoing",
    },
    {
      tab: "notifications",
      label: t("settings:notificationExcerpt.label"),
      keywords: "notification preview body excerpt snippet content privacy banner",
    },
    {
      tab: "notifications",
      label: t("settings:verificationCodes.label"),
      keywords: "verification code otp 2fa copy clipboard",
    },
    {
      tab: "reading",
      label: t("settings:selectAdvance.label"),
      keywords: "select advance next selection",
    },
    {
      tab: "reading",
      label: t("settings:hoverActions.label"),
      keywords: "hover mouse pointer shortcut action target row",
    },
    {
      tab: "reading",
      label: t("settings:dragSelect.label"),
      keywords: "drag select sweep range rows multi",
    },
    {
      tab: "reading",
      label: t("settings:escToPrimaryTab.label"),
      keywords: "escape esc important tab inbox back",
    },
    {
      tab: "reading",
      label: t("settings:unsubscribeArchiveOffer.label"),
      keywords: "unsubscribe archive old mail sender newsletter",
    },
    {
      tab: "reading",
      label: t("settings:expandAllMessages.label"),
      keywords: "expand all messages collapse thread conversation open",
    },
    {
      tab: "calendar",
      label: t("settings:meetingReminder.label"),
      keywords: "meeting reminder event notify minutes before",
    },
    {
      tab: "calendar",
      label: t("settings:calendar.section"),
      keywords: "calendar google outlook connect events",
    },
    {
      tab: "calendar",
      label: t("settings:contacts.section"),
      keywords: "contacts carddav address book vcard nextcloud fastmail icloud radicale people",
    },
    {
      tab: "appearance",
      label: t("settings:language.label"),
      keywords: "locale translation",
    },
    {
      tab: "appearance",
      label: t("settings:dateFormat.label"),
      keywords: "date time format region locale 24 hour 12 hour clock am pm day month order",
    },
    {
      tab: "appearance",
      label: t("settings:startup.autostartLabel"),
      keywords: "startup start launch login sign in boot autostart open automatically",
    },
    {
      tab: "appearance",
      label: t("settings:startup.minimizedLabel"),
      keywords: "startup minimized minimised hidden background tray launch",
    },
    {
      tab: "calendar",
      label: t("settings:calendarWeekStart.label"),
      keywords: "calendar week start first day sunday monday",
    },
    {
      tab: "compose",
      label: t("settings:undoSend.label"),
      keywords: "undo send delay cancel",
    },
    {
      tab: "compose",
      label: t("settings:composeInWindow.label"),
      keywords: "compose reply new message separate window pop out popout",
    },
    {
      tab: "reading",
      label: t("settings:loadRemoteImages.label"),
      keywords: "images privacy tracking pixels remote",
    },
    {
      tab: "notifications",
      label: t("settings:notifications.label"),
      keywords:
        "notify alerts desktop scope important all tabs split inbox spam",
    },
    {
      tab: "notifications",
      label: t("settings:dockBadge.label"),
      keywords: "dock badge unread count icon red important",
    },
    {
      tab: "notifications",
      label: t("settings:trayBadge.label"),
      keywords: "tray system tray notification area taskbar badge unread count icon tooltip",
    },
    {
      tab: "shortcuts",
      label: t("settings:section.shortcuts"),
      keywords: "keyboard shortcuts hotkeys keys keymap bindings rebind custom gmail spark superhuman",
    },
    {
      tab: "reading",
      label: t("settings:autoAdvance.label"),
      keywords: "auto advance next thread cursor",
    },
    {
      tab: "reading",
      label: t("settings:leaveAfterReply.label"),
      keywords: "after sending reply send return list next leave conversation",
    },
    {
      tab: "reading",
      label: t("settings:archiveMarksRead.label"),
      keywords: "mark read archive archiving delete trash unread",
    },
    {
      tab: "appearance",
      label: t("settings:inboxUi.label"),
      keywords: "inbox ui layout style avatar classic list rows look design view",
    },
    {
      tab: "appearance",
      label: t("settings:messagePreviews.label"),
      keywords: "message email snippet subject preview hide",
    },
    {
      tab: "appearance",
      label: t("settings:shortcutHints.label"),
      keywords: "shortcut keyboard key hint badge kbd cmd command hide guide",
    },
    ...(beta ? [{
      tab: "appearance" as const,
      label: t("settings:betaUi.commandBarLabel"),
      keywords: "command bar bottom search shortcuts hints hide compact small floating",
    }] : []),
    ...(beta ? [{
      tab: "appearance" as const,
      label: t("settings:betaUi.toolbarIconsLabel"),
      keywords: "focus toolbar icons calendar compose account compact",
    }, {
      tab: "appearance" as const,
      label: t("settings:betaUi.mailboxBarLabel"),
      keywords: "focus mailboxes folders sent drafts starred top bar buttons",
    }, {
      tab: "appearance" as const,
      label: t("settings:betaUi.folderTreeLabel"),
      keywords: "focus folders subfolders tree nested expand collapse view menu",
    }] : []),
    ...(!beta ? [{
      tab: "appearance" as const,
      label: t("settings:pinSidebar.label"),
      keywords: "pin dock open keep sidebar folders navigation",
    }] : []),
    {
      tab: "appearance",
      label: t("settings:showSenderPhotos.label"),
      keywords: "sender photos avatars gravatar pictures logos brand bimi company icons",
    },
    {
      tab: "appearance",
      label: t("settings:groupByDate.label"),
      keywords: "group date today yesterday timeline headers sections",
    },
    {
      tab: "compose",
      label: t("settings:contactSuggestAllAccounts.label"),
      keywords:
        "contacts autocomplete suggestions recipients to account domain all",
    },
    {
      tab: "splits",
      label: t("settings:gmailLabelTabs.label"),
      keywords: "gmail labels google categories replace folders inbox tabs",
    },
    {
      tab: "splits",
      label: t("settings:autoLabels.label"),
      keywords: "auto labels categorize",
    },
    {
      tab: "splits",
      label: t("settings:section.splitInbox"),
      keywords: "split inbox tabs rules important other sender subject",
    },
    {
      tab: "snippets",
      label: t("settings:snippets.title"),
      keywords: "snippets templates canned responses shortcuts",
    },
    {
      tab: "labels",
      label: t("settings:labels.title"),
      keywords: "labels tags colors folders",
    },
    {
      tab: "ai",
      label: t("settings:section.ai"),
      keywords: "ai provider model api key openai anthropic openrouter trustedrouter",
    },
    {
      tab: "ai",
      label: t("settings:ai.zeroRetentionLabel"),
      keywords: "openrouter zero data retention zdr privacy logging training provider",
    },
    {
      tab: "ai",
      label: t("settings:ai.quickRepliesLabel"),
      keywords: "quick replies suggestions chips reply composer ai privacy",
    },
    {
      tab: "ai",
      label: t("settings:translate.section"),
      keywords: "translate translation language offer target on device",
    },
    {
      tab: "ai",
      label: t("settings:translate.never"),
      keywords: "do not translate never translate languages skip ignore offer",
    },
    {
      tab: "ai",
      label: t("settings:decision.section"),
      keywords: "decision model jev typesafe openai decisions confidence classify",
    },
    {
      tab: "ai_automation",
      label: t("settings:section.aiAutomation"),
      keywords: "ai automation rules condition sort actions labels trash subject decision",
    },
    {
      tab: "rag",
      label: t("settings:section.ragSearch"),
      keywords: "rag semantic search embeddings vector meaning offline reindex",
    },
    {
      tab: "ai",
      label: t("settings:voice.section"),
      keywords: "voice draft style learn tone",
    },
    {
      tab: "accounts",
      label: t("settings:section.accounts"),
      keywords:
        "accounts add remove gmail microsoft imap oauth color short name theme",
    },
    {
      tab: "compose",
      label: t("settings:signature.section"),
      keywords: "signature sign-off footer",
    },
    {
      tab: "accounts",
      label: t("settings:section.oauthApps"),
      keywords: "oauth client id secret google microsoft app credentials",
    },
    {
      tab: "sync",
      label: t("settings:section.sync"),
      keywords: "sync synchronize refresh check mail inbox status progress",
    },
    {
      tab: "sync",
      label: t("settings:sync.background"),
      keywords:
        "background cache caching history headers content indexing failed retry",
    },
    {
      tab: "sync",
      label: t("server:opens.title"),
      keywords: "open tracking opened read receipt pixel image seen track",
    },
    {
      tab: "sync",
      label: t("server:title"),
      keywords:
        "server self host connect move phone reconnect reinstall link docker pair qr device sign out always on send later raspberry nas recovery key",
    },
    {
      tab: "storage",
      label: t("settings:storage.folderLabel"),
      keywords:
        "data folder location move storage disk drive space database cache appdata path relocate",
    },
    {
      tab: "storage",
      label: t("settings:storage.reset"),
      keywords: "reset default data folder location",
    },
    {
      tab: "about",
      label: t("settings:about.section"),
      keywords: "about version update upgrade release check",
    },
    {
      tab: "about",
      label: t("settings:transfer.section"),
      keywords: "export import backup share settings json api key encrypt password transfer friend",
    },
  ];

  const q = query.trim();
  const results =
    q === ""
      ? []
      : INDEX.map((e) => ({
          e,
          score: commandScore(`${e.label} ${e.keywords}`, q),
        }))
          .filter((r) => r.score > 0)
          .sort((a, b) => b.score - a.score)
          .map((r) => r.e);

  const sideNav = (
    <nav className="flex flex-col" aria-label={t("settings:title")}>
      {TAB_GROUPS.map((group, groupIndex) => (
        <section
          key={group.label}
          className={
            beta ? fx.navGroup : groupIndex === 0 ? "pb-2" : "border-t border-hairline py-2"
          }
        >
          <h3
            className={
              beta
                ? fx.navTitle
                : "mb-1 px-3 text-xs font-medium text-ink-faint"
            }
          >
            {group.label}
          </h3>
          <div className="flex flex-col gap-0.5">
            {group.tabs.map((k) => (
              <FxButton
                key={k}
                type="button"
                onClick={() => goTab(k)}
                aria-current={sidebarTab === k && q === "" ? "page" : undefined}
                fx={fx.navItem}
                className={`group flex w-full items-center gap-2.5 rounded-control px-3 py-1.5 text-left text-base transition-colors ${
                  sidebarTab === k && q === ""
                    ? "bg-bg2 font-medium text-ink"
                    : "text-ink-muted hover:bg-bg2 hover:text-ink"
                }`}
              >
                <span
                  className={
                    beta
                      ? fx.navIcon
                      : "flex size-6 shrink-0 items-center justify-center"
                  }
                >
                  <SettingsNavIcon tab={k} />
                </span>
                <span className={beta ? fx.navLabel : "truncate"}>{TAB_LABELS[k]}</span>
              </FxButton>
            ))}
          </div>
        </section>
      ))}
    </nav>
  );

  const search = (
    <FxSearch
      className={`${inputCls} w-full !py-1.5`}
      label={t("settings:search.placeholder")}
      placeholder={t("settings:search.placeholder")}
      value={query}
      onValueChange={setQuery}
      spellCheck={false}
      aria-label={t("settings:search.placeholder")}
    />
  );

  const searchResults = results.length === 0 ? (
      <p className="py-6 text-center text-base text-ink-faint">
        {t("settings:search.noResults", { query: q })}
      </p>
    ) : (
      <div className="flex flex-col gap-1">
        {results.map((e, i) => (
          <FxButton
            key={`${e.tab}-${i}`}
            onClick={() => {
              focusPageHeading.current = true;
              goTab(e.tab);
            }}
            fx={fx.row}
            className="flex items-center justify-between gap-3 rounded-control px-3 py-2 text-left hover:bg-bg2"
          >
            <span className={beta ? undefined : "text-base text-ink"}>{e.label}</span>
            <span
              className={
                beta
                  ? fx.tag
                  : "shrink-0 rounded bg-bg2 px-1.5 py-px text-2xs font-semibold tracking-wide text-ink-faint uppercase"
              }
            >
              {e.tab === "theme" || e.tab === "appearance"
                ? `${TAB_LABELS.appearance} › ${e.tab === "theme" ? TAB_LABELS.theme : t("settings:appearanceTabs.layout")}`
                : TAB_LABELS[e.tab]}
            </span>
          </FxButton>
        ))}
      </div>
    );

  const settingsContent = (
    <>
      <PageHeader
        headingRef={(heading) => {
          if (heading && focusPageHeading.current) {
            focusPageHeading.current = false;
            heading.focus();
          }
        }}
        title={TAB_LABELS[sidebarTab]}
        description={
          tab === "stats"
            ? t("settings:stats.intro")
            : tab === "sync"
              ? t("settings:sync.intro")
              : t(`settings:page.${sidebarTab}`)
        }
        badge={tab === "ai_automation" || tab === "rag" ? <AiBadge /> : undefined}
      />
      <div>
        {appearanceOpen && (
          <>
            <details className="group mb-5 overflow-hidden rounded-card border border-hairline bg-bg1" open={tab === "theme"}>
              <summary
                className="flex cursor-pointer list-none items-center justify-between gap-3 px-4 py-3 text-base font-medium text-ink hover:bg-bg2 focus-visible:outline focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent [&::-webkit-details-marker]:hidden"
                onClick={(event) => {
                  event.preventDefault();
                  goTab(tab === "theme" ? "appearance" : "theme");
                }}
              >
                {TAB_LABELS.theme}
                <Icon name="chevronDown" size={16} className="shrink-0 text-ink-muted group-open:rotate-180" />
              </summary>
              <div className="border-t border-hairline px-3 pt-4">
              <SettingsGroup title={t("settings:groups.colors")}>
                <SettingRow
                  stacked
                  label={t("settings:theme.mode")}
                  hint={t("settings:theme.modeHint")}
                >
                  <ThemeModePicker
                    value={s.theme}
                    accent={s.accentColor ?? DEFAULT_ACCENT}
                    onChange={(theme) => void updateSettings({ theme })}
                  />
                </SettingRow>
                <SettingRow
                  stacked
                  label={t("settings:accent.label")}
                  hint={t("settings:accent.hint")}
                >
                  <AccentPicker
                    value={s.accentColor ?? DEFAULT_ACCENT}
                    onChange={(accentColor) => void updateSettings({ accentColor })}
                  />
                </SettingRow>
                <SettingRow
                  label={t("settings:darkContrast.label")}
                  hint={
                    s.theme === "snow"
                      ? t("settings:darkContrast.lightActiveHint")
                      : t("settings:darkContrast.hint")
                  }
                >
                  <Toggle
                    label={t("settings:darkContrast.label")}
                    checked={s.higherDarkContrast}
                    onChange={(higherDarkContrast) => void updateSettings({ higherDarkContrast })}
                  />
                </SettingRow>
              </SettingsGroup>
              <SettingsGroup title={t("settings:groups.font")}>
                <SettingRow
                  label={t("settings:zoom.label")}
                  hint={t("settings:zoom.hint")}
                >
                  <ZoomSteps
                    value={zoomPercent(s.zoomPercent)}
                    levels={ZOOM_LEVELS}
                    format={(level) => formatZoom.format(level / 100)}
                    onChange={(zoomPercent) => void updateSettings({ zoomPercent })}
                  />
                </SettingRow>
                <FontPicker
                  value={s.fontFamily ?? ""}
                  onChange={(fontFamily) => void updateSettings({ fontFamily })}
                />
              </SettingsGroup>
              <ThemeColorEditor />
              </div>
            </details>
            <SettingsGroup title={t("settings:groups.appLayout")}>
              <BetaUiRow />
              {!beta && (
                <SettingRow label={t("settings:pinSidebar.label")} hint={t("settings:pinSidebar.hint")}>
                  <Toggle
                    label={t("settings:pinSidebar.label")}
                    checked={sidebarPinned}
                    onChange={(sidebarPinned) => set({ sidebarPinned })}
                  />
                </SettingRow>
              )}
            </SettingsGroup>
            <SettingsGroup title={t("settings:groups.inboxLayout")}>
            <InboxUiPicker
              value={s.inboxUi}
              onChange={(inboxUi) => void updateSettings({ inboxUi })}
            />
            {s.inboxUi === "avatar" && (
              <SettingRow
                label={t("settings:showSenderPhotos.label")}
                hint={t("settings:showSenderPhotos.hint")}
              >
                <Toggle
                  label={t("settings:showSenderPhotos.label")}
                  checked={s.showSenderPhotos}
                  onChange={(showSenderPhotos) =>
                    void updateSettings({ showSenderPhotos })
                  }
                />
              </SettingRow>
            )}
            {s.inboxUi === "avatar" && (
              <SettingRow
                label={t("settings:showBundles.label")}
                hint={t("settings:showBundles.hint")}
              >
                <Toggle
                  label={t("settings:showBundles.label")}
                  checked={s.showBundles}
                  onChange={(showBundles) => void updateSettings({ showBundles })}
                />
              </SettingRow>
            )}
            {s.inboxUi === "avatar" && s.showBundles && (
              <SettingRow
                label={t("settings:inlineBundles.label")}
                hint={t("settings:inlineBundles.hint")}
              >
                <Toggle
                  label={t("settings:inlineBundles.label")}
                  checked={s.inlineBundles}
                  onChange={(inlineBundles) => void updateSettings({ inlineBundles })}
                />
              </SettingRow>
            )}
            {s.inboxUi === "avatar" && s.showBundles && !s.inlineBundles && (
              <SettingRow
                label={t("settings:hideTabsWithBundles.label")}
                hint={t("settings:hideTabsWithBundles.hint")}
              >
                <Toggle
                  label={t("settings:hideTabsWithBundles.label")}
                  checked={s.hideTabsWithBundles}
                  onChange={(hideTabsWithBundles) => void updateSettings({ hideTabsWithBundles })}
                />
              </SettingRow>
            )}
            <SettingRow label={t("settings:shortcutHints.label")} hint={t("settings:shortcutHints.hint")}>
              <Toggle label={t("settings:shortcutHints.label")} checked={showHints} onChange={setShowShortcutHints} />
            </SettingRow>
            <SettingRow label={t("settings:messagePreviews.label")} hint={t("settings:messagePreviews.hint")}>
              <Toggle
                label={t("settings:messagePreviews.label")}
                checked={s.showMessagePreviews}
                onChange={(showMessagePreviews) => void updateSettings({ showMessagePreviews })}
              />
            </SettingRow>
            <SettingRow
              label={t("settings:tabCounts.label")}
              hint={t("settings:tabCounts.hint")}
            >
              <Segmented
                value={s.tabCounts ?? "unread"}
                options={[
                  { value: "unread", label: t("settings:tabCounts.unread") },
                  { value: "all", label: t("settings:tabCounts.all") },
                  { value: "off", label: t("settings:tabCounts.off") },
                ]}
                onChange={(tabCounts) => void updateSettings({ tabCounts })}
              />
            </SettingRow>
            <SettingRow
              label={t("settings:groupByDate.label")}
              hint={t("settings:groupByDate.hint")}
            >
              <Toggle
                label={t("settings:groupByDate.label")}
                checked={s.groupByDate}
                onChange={(groupByDate) => void updateSettings({ groupByDate })}
              />
            </SettingRow>
            </SettingsGroup>
            <SettingsGroup title={t("settings:groups.language")}>
            <SettingRow
              label={t("settings:language.label")}
              hint={t("settings:language.hint")}
            >
              <Select
                value={s.language}
                onChange={(e) => {
                  setLanguage(e.target.value);
                  void updateSettings({ language: e.target.value });
                }}
                className="!w-[200px]"
              >
                <option value={SYSTEM_LANGUAGE}>
                  {t("settings:language.system")}
                </option>
                {SUPPORTED_LANGUAGES.map((code) => (
                  <option key={code} value={code}>
                    {LANGUAGE_NAMES[code] ?? code}
                  </option>
                ))}
              </Select>
            </SettingRow>
            <DateFormatRows settings={s} />
            </SettingsGroup>
            <StartupSection settings={s} />
          </>
        )}

        {tab === "notifications" && (
          <>
            <SettingsGroup title={t("settings:groups.alerts")}>
            <SettingRow
              label={t("settings:notifications.label")}
              hint={t("settings:notifications.hint")}
            >
              <Toggle
                label={t("settings:notifications.label")}
                checked={s.notificationsEnabled}
                onChange={(notificationsEnabled) =>
                  void updateSettings({ notificationsEnabled })
                }
              />
            </SettingRow>
            {s.notificationsEnabled && (
              <SettingRow
                label={t("settings:notificationScope.label")}
                hint={t("settings:notificationScope.hint")}
              >
                <div className="flex flex-col items-end gap-2">
                  <Segmented
                    value={s.notificationScope}
                    options={[
                      {
                        value: "important" as const,
                        label: t("settings:notificationScope.important"),
                      },
                      {
                        value: "all" as const,
                        label: t("settings:notificationScope.all"),
                      },
                      {
                        value: "tabs" as const,
                        label: t("settings:notificationScope.tabs"),
                      },
                    ]}
                    onChange={(notificationScope) =>
                      void updateSettings({ notificationScope })
                    }
                  />
                  {s.notificationScope === "tabs" && (
                    <div className="flex flex-col items-end gap-1.5 pt-1">
                      {notifyTabOptions.map((opt) => (
                        <Checkbox
                          key={opt.key}
                          label={opt.name}
                          checked={s.notificationTabs.includes(opt.key)}
                          onChange={(on) => toggleNotifyTab(opt.key, on)}
                        />
                      ))}
                      {notifyTabOptions.length === 0 && (
                        <span className="text-sm text-ink-muted">
                          {t("settings:notificationScope.noTabs")}
                        </span>
                      )}
                    </div>
                  )}
                </div>
              </SettingRow>
            )}
            {s.notificationsEnabled && (
              <SettingRow
                label={t("settings:notificationExcerpt.label")}
                hint={t("settings:notificationExcerpt.hint")}
              >
                <Toggle
                  label={t("settings:notificationExcerpt.label")}
                  checked={s.notificationBodyExcerpt}
                  onChange={(notificationBodyExcerpt) =>
                    void updateSettings({ notificationBodyExcerpt })
                  }
                />
              </SettingRow>
            )}
            <SettingRow
              label={t("settings:sound.label")}
              hint={t("settings:sound.hint")}
            >
              <Toggle
                label={t("settings:sound.label")}
                checked={s.soundEnabled}
                onChange={(soundEnabled) =>
                  void updateSettings({ soundEnabled })
                }
              />
            </SettingRow>
            <SettingRow
              label={t("settings:sendSound.label")}
              hint={t("settings:sendSound.hint")}
            >
              <Toggle
                label={t("settings:sendSound.label")}
                checked={s.sendSoundEnabled}
                onChange={(sendSoundEnabled) =>
                  void updateSettings({ sendSoundEnabled })
                }
              />
            </SettingRow>
            <SettingRow
              label={t("settings:verificationCodes.label")}
              hint={
                IS_MAC
                  ? `${t("settings:verificationCodes.hint")} ${t("settings:verificationCodes.hintMac")}`
                  : t("settings:verificationCodes.hint")
              }
            >
              <Toggle
                label={t("settings:verificationCodes.label")}
                checked={s.copyVerificationCodes}
                onChange={(copyVerificationCodes) =>
                  void updateSettings({ copyVerificationCodes })
                }
              />
            </SettingRow>
            </SettingsGroup>
            <SettingsGroup title={t("settings:groups.unreadBadges")}>
            <SettingRow
              label={t("settings:dockBadge.label")}
              hint={t("settings:dockBadge.hint")}
            >
              <Toggle
                label={t("settings:dockBadge.label")}
                checked={s.dockBadgeEnabled}
                onChange={(dockBadgeEnabled) =>
                  void updateSettings({ dockBadgeEnabled })
                }
              />
            </SettingRow>
            <SettingRow
              label={t("settings:trayBadge.label")}
              hint={IS_MAC ? t("settings:trayBadge.hintMac") : t("settings:trayBadge.hint")}
            >
              <Toggle
                label={t("settings:trayBadge.label")}
                checked={s.trayBadgeEnabled}
                onChange={(trayBadgeEnabled) =>
                  void updateSettings({ trayBadgeEnabled })
                }
              />
            </SettingRow>
            {(s.dockBadgeEnabled || s.trayBadgeEnabled) && (
              <SettingRow
                label={t("settings:dockBadgeSource.label")}
                hint={t("settings:dockBadgeSource.hint")}
              >
                <Segmented
                  value={s.dockBadgeSource}
                  options={[
                    {
                      value: "inbox" as const,
                      label: t("settings:dockBadgeSource.all"),
                    },
                    {
                      value: "important" as const,
                      label: t("settings:dockBadgeSource.important"),
                    },
                  ]}
                  onChange={(dockBadgeSource) =>
                    void updateSettings({ dockBadgeSource })
                  }
                />
              </SettingRow>
            )}
            </SettingsGroup>
          </>
        )}

        {tab === "reading" && (
          <SettingsGroup title={t("settings:groups.reading")}>
            <SettingRow
              label={t("settings:loadRemoteImages.label")}
              hint={t("settings:loadRemoteImages.hint")}
            >
              <Toggle
                label={t("settings:loadRemoteImages.label")}
                checked={s.loadRemoteImages}
                onChange={(loadRemoteImages) =>
                  void updateSettings({ loadRemoteImages })
                }
              />
            </SettingRow>
            <SettingRow
              label={t("settings:autoAdvance.label")}
              hint={t("settings:autoAdvance.hint")}
            >
              <Toggle
                label={t("settings:autoAdvance.label")}
                checked={s.autoAdvance}
                onChange={(autoAdvance) => void updateSettings({ autoAdvance })}
              />
            </SettingRow>
            <SettingRow
              label={t("settings:leaveAfterReply.label")}
              hint={t("settings:leaveAfterReply.hint")}
            >
              <Toggle
                label={t("settings:leaveAfterReply.label")}
                checked={s.leaveAfterReply}
                onChange={(leaveAfterReply) => void updateSettings({ leaveAfterReply })}
              />
            </SettingRow>
            <SettingRow
              label={t("settings:archiveMarksRead.label")}
              hint={t("settings:archiveMarksRead.hint")}
            >
              <Toggle
                label={t("settings:archiveMarksRead.label")}
                checked={s.archiveMarksRead}
                onChange={(archiveMarksRead) => void updateSettings({ archiveMarksRead })}
              />
            </SettingRow>
            <SettingRow
              label={t("settings:selectAdvance.label")}
              hint={t("settings:selectAdvance.hint")}
            >
              <Toggle
                label={t("settings:selectAdvance.label")}
                checked={s.selectAdvance}
                onChange={(selectAdvance) =>
                  void updateSettings({ selectAdvance })
                }
              />
            </SettingRow>
            <SettingRow
              label={t("settings:hoverActions.label")}
              hint={t("settings:hoverActions.hint")}
            >
              <Toggle
                label={t("settings:hoverActions.label")}
                checked={s.hoverActions}
                onChange={(hoverActions) => void updateSettings({ hoverActions })}
              />
            </SettingRow>
            <SettingRow
              label={t("settings:dragSelect.label")}
              hint={t("settings:dragSelect.hint")}
            >
              <Toggle
                label={t("settings:dragSelect.label")}
                checked={s.dragSelect}
                onChange={(dragSelect) => void updateSettings({ dragSelect })}
              />
            </SettingRow>
            <SettingRow
              label={t("settings:escToPrimaryTab.label")}
              hint={t("settings:escToPrimaryTab.hint")}
            >
              <Toggle
                label={t("settings:escToPrimaryTab.label")}
                checked={s.escToPrimaryTab}
                onChange={(escToPrimaryTab) => void updateSettings({ escToPrimaryTab })}
              />
            </SettingRow>
            <SettingRow
              label={t("settings:unsubscribeArchiveOffer.label")}
              hint={t("settings:unsubscribeArchiveOffer.hint")}
            >
              <Toggle
                label={t("settings:unsubscribeArchiveOffer.label")}
                checked={s.unsubscribeArchiveOffer}
                onChange={(unsubscribeArchiveOffer) => void updateSettings({ unsubscribeArchiveOffer })}
              />
            </SettingRow>
            <SettingRow
              label={t("settings:expandAllMessages.label")}
              hint={t("settings:expandAllMessages.hint")}
            >
              <Toggle
                label={t("settings:expandAllMessages.label")}
                checked={s.expandAllMessages}
                onChange={(expandAllMessages) => void updateSettings({ expandAllMessages })}
              />
            </SettingRow>
          </SettingsGroup>
        )}

        {tab === "compose" && (
          <>
            <SettingsGroup title={t("settings:groups.sending")}>
            <SettingRow
              label={t("settings:undoSend.label")}
              hint={t("settings:undoSend.hint")}
            >
              <Segmented
                value={s.undoSendSeconds}
                options={[5, 10, 20, 30].map((n) => ({
                  value: n,
                  label: t("settings:undoSend.seconds", { n }),
                }))}
                onChange={(undoSendSeconds) =>
                  void updateSettings({ undoSendSeconds })
                }
              />
            </SettingRow>
            <SettingRow
              label={t("settings:composeInWindow.label")}
              hint={t("settings:composeInWindow.hint")}
            >
              <Toggle
                label={t("settings:composeInWindow.label")}
                checked={s.composeInWindow}
                onChange={(composeInWindow) => void updateSettings({ composeInWindow })}
              />
            </SettingRow>
            <SettingRow
              label={t("settings:contactSuggestAllAccounts.label")}
              hint={t("settings:contactSuggestAllAccounts.hint")}
            >
              <Toggle
                label={t("settings:contactSuggestAllAccounts.label")}
                checked={s.contactSuggestAllAccounts}
                onChange={(contactSuggestAllAccounts) =>
                  void updateSettings({ contactSuggestAllAccounts })
                }
              />
            </SettingRow>
            </SettingsGroup>
            <SignaturesSection settings={s} />
          </>
        )}

        {tab === "calendar" && (
          <>
            <SettingsGroup title={t("settings:groups.calendarView")}>
            <SettingRow
              label={t("settings:calendarWeekStart.label")}
              hint={t("settings:calendarWeekStart.hint")}
            >
              <Segmented
                value={s.calendarWeekStart}
                options={(["sunday", "monday"] as const).map((day) => ({
                  value: day,
                  label: t(`settings:calendarWeekStart.${day}`),
                }))}
                onChange={(calendarWeekStart) =>
                  void updateSettings({ calendarWeekStart })
                }
              />
            </SettingRow>
            <SettingRow
              label={t("settings:meetingReminder.label")}
              hint={t("settings:meetingReminder.hint")}
            >
              <Select
                className="!w-[180px]"
                value={s.meetingNotifyLeadMinutes}
                onChange={(e) =>
                  void updateSettings({
                    meetingNotifyLeadMinutes: Number(e.target.value),
                  })
                }
              >
                <option value={0}>{t("settings:meetingReminder.off")}</option>
                {[5, 10, 15, 30].map((m) => (
                  <option key={m} value={m}>
                    {t("settings:meetingReminder.minutes", { count: m })}
                  </option>
                ))}
              </Select>
            </SettingRow>
            </SettingsGroup>
            <CalendarSettings />
            <ContactsSettings />
          </>
        )}

        {tab === "shortcuts" && <ShortcutsSection settings={s} />}

        {tab === "storage" && <DataLocationSettings />}

        {tab === "about" && <AboutSection />}
        {tab === "about" && <TransferSettings />}

        {tab === "stats" && <EmailStatsDashboard />}

        {tab === "splits" && (
          <>
            <SettingsGroup>
              <SettingRow
                label={t("settings:gmailLabelTabs.label")}
                hint={t("settings:gmailLabelTabs.hint")}
              >
                <Toggle
                  label={t("settings:gmailLabelTabs.label")}
                  checked={s.showGmailLabelTabs}
                  onChange={(showGmailLabelTabs) => {
                    const ui = useUi.getState();
                    if (!showGmailLabelTabs && ui.view === "inbox" && ui.folderFilter != null) ui.selectInboxTab({});
                    void updateSettings({ showGmailLabelTabs });
                  }}
                />
              </SettingRow>
              <SettingRow
                label={t("settings:autoLabels.label")}
                hint={t("settings:autoLabels.hint")}
              >
                <Toggle
                  label={t("settings:autoLabels.label")}
                  checked={s.autoLabelsEnabled}
                  onChange={(autoLabelsEnabled) =>
                    void updateSettings({ autoLabelsEnabled })
                  }
                />
              </SettingRow>
            </SettingsGroup>
            <SplitInboxSection />
          </>
        )}

        {tab === "snippets" && <SnippetsSection />}

        {tab === "labels" && (
          <LabelsSection
            settings={s}
            commitRules={(aiAutomationRules) =>
              updateSettings({ aiAutomationRules })
            }
          />
        )}

        {tab === "ai" && (
          <>
            <AiSection settings={s} page="models" />
            <AiUsageDashboard />
          </>
        )}

        {tab === "ai_automation" && (
          <AiSection settings={s} page="automation" />
        )}

        {tab === "rag" && <SemanticSearchSection settings={s} />}

        {tab === "mcp" && <McpSection settings={s} />}

        {tab === "accounts" && <AccountsSection />}

        {tab === "sync" && (
          <>
            <ServerSettings />
            <OpenTracking />
            <SyncSection />
          </>
        )}
      </div>
    </>
  );

  return (
    <main
      aria-labelledby="settings-page-title"
      className={`${beta ? fx.scope : ""} flex min-h-0 flex-1 flex-col overflow-hidden bg-bg1`}
    >
      <header
        data-tauri-drag-region
        className="flex shrink-0 items-center gap-3 border-b border-hairline px-4 py-2"
      >
        <IconButton
          icon="chevronLeft"
          label={t("common:action.back")}
          title={`${t("common:action.back")} (Esc)`}
          onClick={() => set({ panel: null })}
        />
        <h1 id="settings-page-title" ref={pageTitle} tabIndex={-1} className="text-md font-semibold text-ink outline-none">
          {t("settings:title")}
        </h1>
      </header>
      <div className="flex min-h-0 flex-1 max-[560px]:flex-col">
        <aside className="flex min-h-0 w-[min(248px,40%)] shrink-0 flex-col border-r border-hairline bg-bg0 max-[560px]:max-h-[38%] max-[560px]:w-full max-[560px]:border-r-0 max-[560px]:border-b">
          <div className="shrink-0 border-b border-hairline px-3 py-2.5">{search}</div>
          <div className="min-h-0 flex-1 overflow-y-auto p-3">{sideNav}</div>
        </aside>
        <div ref={content} className="min-h-0 min-w-0 flex-1 overflow-y-auto [scrollbar-gutter:stable]">
          <div className="mx-auto max-w-[960px] px-4 py-5 sm:px-8 sm:py-7">
            {q !== "" ? searchResults : settingsContent}
          </div>
        </div>
      </div>
    </main>
  );
}

/** Accent swatches (each previews its color under the active theme), plus a
 *  rainbow swatch that opens the system color picker for any custom color. */
/** Region format and clock for dates and times (#217), with a sample. */
function DateFormatRows({ settings: s }: { settings: Settings }) {
  const { t, i18n } = useTranslation();
  const names = useMemo(() => {
    try {
      return new Intl.DisplayNames([i18n.language], { type: "language" });
    } catch {
      return null;
    }
  }, [i18n.language]);
  const sample = new Date(new Date().getFullYear(), 11, 31, 14, 30);
  const example = sample.toLocaleString(dateLocale(), {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "numeric",
    minute: "2-digit",
  });
  return (
    <>
      <SettingRow
        label={t("settings:dateFormat.label")}
        hint={t("settings:dateFormat.hint", { example })}
      >
        <Select
          value={s.dateRegion ?? ""}
          onChange={(e) => void updateSettings({ dateRegion: e.target.value })}
          className="!w-[200px]"
        >
          <option value="">{t("settings:dateFormat.sameAsLanguage")}</option>
          {REGION_FORMATS.map((code) => (
            <option key={code} value={code}>
              {names?.of(code) ?? code}
            </option>
          ))}
        </Select>
      </SettingRow>
      <SettingRow label={t("settings:dateFormat.clock")} hint={t("settings:dateFormat.clockHint")}>
        <Segmented
          value={s.hourCycle ?? "auto"}
          options={[
            { value: "auto", label: t("settings:dateFormat.clockAuto") },
            { value: "h23", label: t("settings:dateFormat.clock24") },
            { value: "h12", label: t("settings:dateFormat.clock12") },
          ]}
          onChange={(hourCycle) => void updateSettings({ hourCycle })}
        />
      </SettingRow>
    </>
  );
}

function AccentPicker({
  value,
  onChange,
}: {
  value: string;
  onChange: (key: string) => void;
}) {
  const { t } = useTranslation();
  const resolved = document.documentElement.dataset.theme ?? "snow";
  const custom = isCustomAccent(value);
  // The native picker fires on every drag step; preview live through the
  // accent variable and persist once (on change end / blur), not per step.
  const [draft, setDraft] = useState<string | null>(null);
  useEffect(() => {
    if (draft == null) return;
    document.documentElement.style.setProperty("--accent", accentHex(draft, resolved));
    const id = setTimeout(() => {
      onChange(draft.toLowerCase());
      setDraft(null);
    }, 400);
    return () => clearTimeout(id);
  }, [draft, resolved, onChange]);
  const commit = () => {
    if (draft != null) {
      onChange(draft.toLowerCase());
      setDraft(null);
    }
  };
  const current = custom
    ? value.toUpperCase()
    : t(`settings:accent.colors.${ACCENT_PRESETS.some((p) => p.key === value) ? value : DEFAULT_ACCENT}`);
  // One tray of small swatches, hue order, with the custom picker at the end;
  // the chosen color's name sits beside it so similar hues are told apart.
  const ring = "ring-2 ring-offset-2 ring-offset-bg2";
  return (
    <div className="flex flex-wrap items-center gap-3">
      <div
        className="flex flex-wrap items-center gap-2 rounded-xl border border-hairline bg-bg2 px-2.5 py-2"
        role="radiogroup"
        aria-label={t("settings:accent.label")}
      >
        {ACCENT_PRESETS.map((p) => {
          const selected = p.key === value;
          const name = t(`settings:accent.colors.${p.key}`);
          return (
            <button
              key={p.key}
              type="button"
              role="radio"
              aria-checked={selected}
              aria-label={name}
              title={name}
              onClick={() => onChange(p.key)}
              className={`flex size-5 items-center justify-center rounded-full transition-transform hover:scale-110 ${
                selected ? ring : ""
              }`}
              style={{
                background: accentHex(p.key, resolved),
                ["--tw-ring-color" as string]: accentHex(p.key, resolved),
              }}
            >
              {selected && <Icon name="check" size={10} className="text-on-accent" />}
            </button>
          );
        })}
        <span className="mx-0.5 h-4 w-px bg-hairline-strong" aria-hidden="true" />
        <label
          title={t("settings:accent.custom")}
          className={`relative flex size-5 cursor-pointer items-center justify-center rounded-full transition-transform hover:scale-110 ${
            custom ? ring : ""
          }`}
          style={{
            background: custom
              ? accentHex(value, resolved)
              : "conic-gradient(#e5484d, #f5a524, #46a758, #12a5b0, #3e63dd, #8e4ec6, #e5484d)",
            ["--tw-ring-color" as string]: custom ? accentHex(value, resolved) : undefined,
          }}
        >
          {custom ? (
            <Icon name="check" size={10} className="text-on-accent" />
          ) : (
            <span className="size-2 rounded-full bg-bg2" />
          )}
          <input
            type="color"
            aria-label={t("settings:accent.custom")}
            className="absolute inset-0 cursor-pointer opacity-0"
            value={custom ? value : accentHex(value, "snow")}
            onChange={(e) => setDraft(e.target.value)}
            onBlur={commit}
          />
        </label>
      </div>
      <span className={`text-xs text-ink-muted ${custom ? "font-mono uppercase tabular-nums" : ""}`}>
        {current}
      </span>
    </div>
  );
}

/** Curated font cards (each previewed in its own face) plus any Google Font by name. */
function FontPicker({
  value,
  onChange,
}: {
  value: string;
  onChange: (family: string) => void;
}) {
  const { t } = useTranslation();
  const isPreset = (FONT_PRESETS as readonly string[]).includes(value);
  const [custom, setCustom] = useState(isPreset ? "" : value);
  const beta = useBetaUi();

  // Preload the preset faces so each card previews in its own font.
  useEffect(() => {
    const id = "comail-font-previews";
    if (document.getElementById(id)) return;
    const families = FONT_PRESETS.filter(Boolean)
      .map((f) => `family=${encodeURIComponent(f).replace(/%20/g, "+")}:wght@400;600`)
      .join("&");
    const link = document.createElement("link");
    link.id = id;
    link.rel = "stylesheet";
    link.href = `https://fonts.googleapis.com/css2?${families}&display=swap`;
    document.head.appendChild(link);
  }, []);

  const applyCustom = () => {
    const name = normalizeFontFamily(custom);
    setCustom(name);
    if (name && name !== value) onChange(name);
  };

  return (
    <div className="flex flex-col gap-3">
      <div>
        <div className="text-base text-ink">{t("settings:font.label")}</div>
        <div className="mt-0.5 text-xs text-ink-faint">{t("settings:font.hint")}</div>
      </div>
      <div className="grid grid-cols-3 gap-2" role="radiogroup" aria-label={t("settings:groups.font")}>
        {FONT_PRESETS.map((family) => {
          const selected = family === value;
          const name = family || t("settings:font.system");
          return (
            <FxButton
              key={family || "system"}
              type="button"
              role="radio"
              aria-checked={selected}
              onClick={() => {
                setCustom("");
                onChange(family);
              }}
              fx={fx.tile}
              className={`flex flex-col items-start gap-0.5 rounded-control border px-3 py-2 text-left transition-colors ${
                selected
                  ? "border-accent bg-accent/10"
                  : "border-hairline hover:bg-bg2"
              }`}
              style={family ? { fontFamily: `"${family}", var(--font-sans)` } : undefined}
            >
              <span className={beta ? "text-lg font-medium" : "text-lg font-semibold text-ink"}>Aa</span>
              <span className={`truncate text-sm ${selected ? "text-accent" : "text-ink-muted"}`}>
                {name}
              </span>
            </FxButton>
          );
        })}
      </div>
      {!isPreset && value && (
        <div className="flex items-center gap-2 rounded-control border border-accent bg-accent/10 px-3 py-2 text-sm">
          <Icon name="check" size={14} className="shrink-0 text-accent" />
          <span className="min-w-0 truncate text-ink" style={{ fontFamily: `"${value}", var(--font-sans)` }}>
            {t("settings:font.customActive", { name: value })}
          </span>
        </div>
      )}
      <div className="flex items-center gap-2">
        <FxInput
          fxClassName="min-w-0 flex-1"
          className={`${inputCls} h-8 min-w-0 flex-1 !py-0 ${!isPreset ? "!border-accent/60" : ""}`}
          placeholder={t("settings:font.customPlaceholder")}
          aria-label={t("settings:font.custom")}
          value={custom}
          spellCheck={false}
          onChange={(e) => setCustom(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") applyCustom();
          }}
        />
        {!isPreset && value && normalizeFontFamily(custom) === value ? (
          <Button
            size="md"
            variant="ghost"
            icon="close"
            onClick={() => {
              setCustom("");
              onChange("");
            }}
          >
            {t("settings:font.useSystem")}
          </Button>
        ) : (
          <Button
            size="md"
            disabled={!normalizeFontFamily(custom) || normalizeFontFamily(custom) === value}
            onClick={applyCustom}
          >
            {t("settings:font.apply")}
          </Button>
        )}
        <Button
          size="md"
          variant="ghost"
          onClick={() => void openUrl("https://fonts.google.com")}
        >
          {t("settings:font.browse")}
        </Button>
      </div>
    </div>
  );
}

/** Sentinel base URL the core routes to Apple's on-device model. */
const APPLE_AI_BASE_URL = "apple://intelligence";

const isAppleAi = (baseUrl: string) =>
  baseUrl.trim().toLowerCase().startsWith("apple:");

/** Brand marks for providers we have one for (bundled in mcpLogos.ts), with
    the brand tint; the rest get a letter tile, Apple and custom a sparkle. */
const PROVIDER_LOGOS: Record<string, { key: string; color?: string }> = {
  anthropic: { key: "claude-desktop", color: "#D97757" },
  openai: { key: "chatgpt" },
  lmstudio: { key: "lmstudio" },
};

/** The connection card's tile: the provider's mark, its initial, or a sparkle. */
function ProviderMark({ presetId, name }: { presetId: string; name: string }) {
  const brand = PROVIDER_LOGOS[presetId];
  const logo = brand && CLIENT_LOGOS[brand.key];
  if (logo) {
    return (
      <span
        className={a.mark}
        data-brand=""
        aria-hidden="true"
        style={brand.color ? { color: brand.color } : undefined}
        // Static markup bundled in mcpLogos.ts, never user or remote data.
        dangerouslySetInnerHTML={{ __html: logo.svg }}
      />
    );
  }
  const letter = presetId === "apple" || presetId === "custom" ? "" : name.trim().charAt(0);
  return (
    <span className={a.mark} data-brand={letter ? "" : undefined} aria-hidden="true">
      {letter ? <span className={a.markLetter}>{letter.toUpperCase()}</span> : <Icon name="sparkle" size={20} />}
    </span>
  );
}

/** Known OpenAI-compatible providers; picking one fills the base URL. */
const AI_PROVIDER_PRESETS: {
  id: string;
  label: string;
  baseUrl: string;
  defaultModel?: string;
}[] = [
  {
    id: "apple",
    label: "Apple Intelligence (on-device)",
    baseUrl: APPLE_AI_BASE_URL,
    defaultModel: "apple-intelligence",
  },
  {
    id: "openrouter",
    label: "OpenRouter",
    baseUrl: "https://openrouter.ai/api/v1",
    defaultModel: "openai/gpt-6-luna",
  },
  {
    id: "trustedrouter",
    label: "TrustedRouter",
    baseUrl: "https://api.trustedrouter.com/v1",
    defaultModel: "openai/gpt-6-luna",
  },
  {
    id: "anthropic",
    label: "Anthropic (Claude)",
    baseUrl: "https://api.anthropic.com/v1",
    defaultModel: "claude-sonnet-5-5",
  },
  {
    id: "openai",
    label: "OpenAI",
    baseUrl: "https://api.openai.com/v1",
    defaultModel: "gpt-6-luna",
  },
  {
    id: "lmstudio",
    label: "LM Studio (local)",
    baseUrl: "http://localhost:1234/v1",
  },
  {
    id: "ollama",
    label: "Ollama (local)",
    baseUrl: "http://localhost:11434/v1",
  },
  {
    id: "minimax",
    label: "MiniMax",
    baseUrl: "https://api.minimax.io/v1",
    defaultModel: "MiniMax-M3",
  },
  {
    id: "kimi",
    label: "Kimi (Moonshot)",
    baseUrl: "https://api.moonshot.ai/v1",
    defaultModel: "kimi-k3",
  },
  {
    id: "zai",
    label: "Z.ai (GLM)",
    baseUrl: "https://api.z.ai/api/paas/v4",
    defaultModel: "glm-5.3",
  },
  {
    id: "deepseek",
    label: "DeepSeek",
    baseUrl: "https://api.deepseek.com/v1",
    defaultModel: "deepseek-v4.1-flash",
  },
  {
    id: "gemini",
    label: "Google Gemini",
    baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
    defaultModel: "gemini-flash-latest",
  },
  {
    id: "mistral",
    label: "Mistral",
    baseUrl: "https://api.mistral.ai/v1",
    defaultModel: "mistral-large-latest",
  },
  {
    id: "qwen",
    label: "Alibaba Qwen (multilingual)",
    baseUrl: "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
    defaultModel: "qwen-plus",
  },
  {
    id: "groq",
    label: "Groq",
    baseUrl: "https://api.groq.com/openai/v1",
    defaultModel: "openai/gpt-oss-120b",
  },
];

/** Where About sends people: the site, its changelog, the code and the
 *  issue tracker. */
const ABOUT_LINKS = [
  { label: "settings:about.website", url: "https://slim.email" },
  { label: "settings:about.whatsNew", url: "https://slim.email/changelog/" },
  { label: "settings:about.sourceCode", url: "https://github.com/NextOSP/comail" },
  { label: "settings:about.reportProblem", url: "https://github.com/NextOSP/comail/issues/new" },
] as const;

type UpdateCheck =
  | { kind: "idle" | "checking" | "current" }
  | { kind: "error"; message: string };

/** What the app is and where to find out more, then the version readout
 *  plus a manual "check for updates" against GitHub Releases. */
function AboutSection() {
  const { t } = useTranslation();
  const pushToast = useUi((s) => s.pushToast);
  const availableVersion = useAvailableUpdate();
  const autoDownload = useAutoDownloadUpdates();
  const installation = useUpdateInstallStatus((s) => s.status);
  const [version, setVersion] = useState("");
  const [check, setCheck] = useState<UpdateCheck>({ kind: "idle" });

  useEffect(() => {
    void appVersion().then(setVersion);
  }, []);

  async function onCheck() {
    setCheck({ kind: "checking" });
    try {
      const update = await refreshAvailableUpdate();
      setCheck({ kind: update ? "idle" : "current" });
    } catch (err) {
      setCheck({ kind: "error", message: errorMessage(err) });
    }
  }

  async function onOpenLogs() {
    try {
      await call("open_logs_dir", {});
    } catch (err) {
      pushToast({ kind: "error", message: errorMessage(err) });
    }
  }

  const checking = check.kind === "checking";
  const downloading = installation?.kind === "downloading";
  const busy = downloading || installation?.kind === "preparing" || installation?.kind === "installing";
  const ready = installation?.kind === "ready" || (installation?.kind === "error" && installation.retry === "restart");
  const offer = !!availableVersion || !!installation;
  const offeredVersion = installation?.kind === "ready" ? installation.version : availableVersion;
  const checkMessage = check.kind === "error"
    ? check.message
    : offeredVersion
      ? t("settings:about.updateAvailable", { version: offeredVersion })
      : check.kind === "current" ? t("settings:about.upToDate") : "";
  const message = installation && installation.kind !== "ready" ? updateStatusText(installation, t) : checkMessage;
  const error = installation?.kind === "error" || (!installation && check.kind === "error");

  return (
    <SettingsGroup title={t("settings:about.section")}>
      <SettingRow stacked label="Slim Email" hint={t("settings:about.intro")}>
        <div className="flex flex-wrap gap-2">
          {ABOUT_LINKS.map((link) => (
            <Button key={link.url} size="sm" onClick={() => void openUrl(link.url)}>
              {t(link.label)}
            </Button>
          ))}
        </div>
      </SettingRow>
      <SettingRow
        label={t("settings:about.version")}
        hint={
          <>
            {t("settings:about.versionHint")}
            <div role="status" aria-atomic="true" className={error ? "text-danger" : "text-ink"}>
              {message}
            </div>
            {downloading && (
              <progress
                className="h-1.5 w-full accent-accent"
                aria-label={message}
                value={installation.percent ?? undefined}
                max={100}
              />
            )}
          </>
        }
      >
        <div className="flex flex-wrap items-center justify-end gap-2">
          <span className="text-base tabular-nums text-ink-muted">
            {version || "…"}
          </span>
          <Button
            size="sm"
            variant={offer ? "primary" : "secondary"}
            busy={checking || busy}
            onClick={offer ? () => void advanceUpdate() : () => void onCheck()}
          >
            {t(ready ? "settings:about.restartInstall"
              : installation?.kind === "error" ? "settings:about.retryDownload"
              : offer ? "settings:about.downloadUpdate"
              : checking ? "settings:about.checking" : "settings:about.checkUpdates")}
          </Button>
        </div>
      </SettingRow>
      <SettingRow
        label={t("settings:about.autoDownload")}
        hint={t("settings:about.autoDownloadHint")}
      >
        <Toggle
          label={t("settings:about.autoDownload")}
          checked={autoDownload}
          onChange={setAutoDownloadUpdates}
        />
      </SettingRow>
      <SettingRow
        label={t("settings:about.logs")}
        hint={t("settings:about.logsHint")}
      >
        <Button size="sm" onClick={() => void onOpenLogs()}>
          {t("settings:about.openLogs")}
        </Button>
      </SettingRow>
    </SettingsGroup>
  );
}

const AI_TIERS: AiTier[] = ["instant", "cheap", "intelligent"];

/** A model-id field for one tier. Empty means "fall back to the default model". */
/** Model-id input sharing the global `ai-model-options` datalist. Commits on
 *  blur / Enter, and right away when a listed model is picked (a datalist pick
 *  fires no blur, so closing Settings would otherwise drop it). Flashes
 *  "Saved" once the write lands. */
function ModelInput({
  value,
  baseUrl,
  placeholder,
  onCommit,
  fluid = false,
  size = "md",
}: {
  value: string;
  baseUrl: string;
  placeholder: string;
  onCommit: (v: string) => Promise<boolean>;
  /** Fill the column instead of a fixed 280px. */
  fluid?: boolean;
  size?: "sm" | "md";
}) {
  const { t } = useTranslation();
  const [v, setV] = useState(value);
  const [saved, setSaved] = useState(false);
  const savedTimer = useRef<number | undefined>(undefined);
  useEffect(() => setV(value), [value]);
  useEffect(() => () => window.clearTimeout(savedTimer.current), []);
  const commit = (next: string) => {
    void onCommit(next).then((ok) => {
      if (!ok) return;
      setSaved(true);
      window.clearTimeout(savedTimer.current);
      savedTimer.current = window.setTimeout(() => setSaved(false), 1800);
    });
  };
  const listed = (id: string) =>
    Array.from(
      document.querySelectorAll<HTMLOptionElement>("#ai-model-options option"),
    ).some((o) => o.value === id);
  const tags = (
    <ModelTagChips
      model={v}
      baseUrl={baseUrl}
      align={fluid ? "start" : "end"}
      onChange={(next) => {
        setV(next);
        commit(next);
      }}
    />
  );
  return (
    <>
      {/* In a form row the options follow the field, so the row's label lines
          up with the field instead of the chips. */}
      {!fluid && tags}
      <div className="relative">
        <FxInput
          fxClassName={fluid ? "w-full" : "w-[280px]"}
          fxSize={size}
          mono
          label={t("settings:ai.modelLabel")}
          value={v}
          onChange={(e) => {
            setV(e.target.value);
            if (listed(e.target.value)) commit(e.target.value);
          }}
          onBlur={() => commit(v.trim())}
          onKeyDown={(e) => {
            if (e.key === "Enter") commit(v.trim());
          }}
          placeholder={placeholder}
          spellCheck={false}
          list="ai-model-options"
          className={`${inputCls} ${fluid ? "!w-full" : "!w-[280px]"}`}
        />
        <span
          aria-live="polite"
          className={`pointer-events-none absolute top-full right-0 mt-0.5 flex items-center gap-1 text-2xs text-accent transition-opacity duration-300 ${
            saved ? "opacity-100" : "opacity-0"
          }`}
        >
          <Icon name="check" size={11} />
          {t("settings:saved")}
        </span>
      </div>
      {fluid && tags}
    </>
  );
}

/** Toggle chips for the `:tag` suffixes the endpoint understands (see
 *  `lib/modelTags`); hidden when there are none or no model id yet. */
function ModelTagChips({
  model,
  baseUrl,
  onChange,
  align = "end",
}: {
  model: string;
  baseUrl: string;
  onChange: (model: string) => void;
  align?: "start" | "end";
}) {
  const { t } = useTranslation();
  const offered = tagsFor(baseUrl);
  const [base, active] = splitModelTags(model.trim());
  if (offered.length === 0 || !base) return null;
  const routes = offered.filter(isRoutingTag);
  const route = active.find(isRoutingTag) ?? null;
  const thinkingOffered = offered.includes("thinking");
  const thinking = active.includes("thinking");
  return (
    <div className={`${a.tags} ${align === "end" ? a.tagsEnd : a.tagsBelow}`}>
      {routes.length > 0 && (
        <div className={a.tagGroup} role="radiogroup" aria-label={t("settings:ai.modelTagRoute")}>
          <span className={a.tagCaption}>{t("settings:ai.modelTagRoute")}</span>
          {[null, ...routes].map((tag) => (
            <button
              key={tag ?? "auto"}
              type="button"
              role="radio"
              aria-checked={route === tag}
              title={tag ? t(`settings:ai.modelTag.${tag}`) : t("settings:ai.modelTagAutoHint")}
              className={a.tagOption}
              onClick={() => {
                if (route === tag) return;
                onChange(tag ? toggleModelTag(model, tag) : clearRoutingTag(model));
              }}
            >
              {tag ? TAG_NAMES[tag] : t("settings:ai.modelTagAuto")}
            </button>
          ))}
        </div>
      )}
      {thinkingOffered && (
        <button
          type="button"
          role="switch"
          aria-checked={thinking}
          title={t("settings:ai.modelTag.thinking")}
          className={a.tagSwitch}
          onClick={() => onChange(toggleModelTag(model, "thinking"))}
        >
          <span className={a.useBox} aria-hidden="true">
            {thinking && <Icon name="check" size={11} />}
          </span>
          {t("settings:ai.modelTagThinking")}
        </button>
      )}
    </div>
  );
}

/** Routing tags go by their provider names in every language. */
const TAG_NAMES: Record<string, string> = {
  fast: "Fast",
  flex: "Flex",
  nitro: "Nitro",
  floor: "Floor",
  exacto: "Exacto",
  priority: "Priority",
};

/** The three tier model fields, cheapest first. */
const TIER_FIELDS = [
  { tier: "instant", field: "aiModelInstant" },
  { tier: "cheap", field: "aiModelCheap" },
  { tier: "intelligent", field: "aiModelIntelligent" },
] as const satisfies readonly { tier: AiTier; field: keyof Settings }[];

/** Which tier each AI feature uses (Categorize lives with the automations). */
const ROUTES = [
  { key: "ask", field: "aiTierAsk" },
  { key: "draft", field: "aiTierDraft" },
  { key: "summarize", field: "aiTierSummarize" },
  { key: "translate", field: "aiTierTranslate" },
  { key: "voice", field: "aiTierVoice" },
] as const satisfies readonly { key: string; field: keyof Settings }[];

/** Dropdown routing one AI scenario to a model tier. */
function ScenarioRouteRow({
  label,
  hint,
  value,
  onChange,
  tierLabel,
}: {
  label: string;
  hint: string;
  value: AiTier;
  onChange: (v: AiTier) => void;
  tierLabel: (t: AiTier) => string;
}) {
  return (
    <SettingRow label={label} hint={hint}>
      <Select
        value={value}
        onChange={(e) => onChange(e.target.value as AiTier)}
        className="!w-[180px]"
      >
        {AI_TIERS.map((tier) => (
          <option key={tier} value={tier}>
            {tierLabel(tier)}
          </option>
        ))}
      </Select>
    </SettingRow>
  );
}

function localDateKey(date: Date): string {
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}

function formatMetricCount(value: number): string {
  return new Intl.NumberFormat(i18n.language, {
    notation: value >= 10_000 ? "compact" : "standard",
    maximumFractionDigits: 1,
  }).format(value);
}

/** Sent/received per period, and a daily activity grid over the last year. */
function EmailStatsDashboard() {
  const { t } = useTranslation();
  const { data: stats } = useEmailStats();
  const [metric, setMetric] = useState<"all" | "sent" | "received">("all");
  const lang = i18n.language;
  const dayByDate = new Map((stats?.days ?? []).map((day) => [day.date, day]));
  const today = new Date();
  today.setHours(0, 0, 0, 0);
  const start = new Date(today);
  start.setDate(start.getDate() - start.getDay() - 51 * 7);
  const heatmapDays: Date[] = [];
  for (const cursor = new Date(start); cursor <= today; cursor.setDate(cursor.getDate() + 1)) {
    heatmapDays.push(new Date(cursor));
  }
  const weekCount = Math.ceil(heatmapDays.length / 7);
  const countFor = (sent: number, received: number) =>
    metric === "sent" ? sent : metric === "received" ? received : sent + received;
  const windowCounts = heatmapDays.map((date) => {
    const day = dayByDate.get(localDateKey(date));
    return countFor(day?.sent ?? 0, day?.received ?? 0);
  });
  const yearTotal = windowCounts.reduce((sum, n) => sum + n, 0);
  const busiestIndex = windowCounts.reduce((best, n, i) => (n > windowCounts[best] ? i : best), 0);
  const busiest = windowCounts[busiestIndex] > 0 ? heatmapDays[busiestIndex] : null;
  const average = yearTotal / heatmapDays.length;
  const heatColor = metric === "sent" ? "var(--ok)" : metric === "received" ? "var(--info)" : "var(--accent)";
  const fullDate = (date: Date) => date.toLocaleDateString(dateLocale(), { year: "numeric", month: "short", day: "numeric" });

  // A month's name over the first week column it starts in; the first column
  // only gets one when the next label is far enough away not to collide.
  const monthLabels: (string | null)[] = [];
  for (let w = 0; w < weekCount; w++) {
    const first = heatmapDays[w * 7];
    const previous = w > 0 ? heatmapDays[(w - 1) * 7] : null;
    monthLabels.push(
      previous == null
        ? first.getDate() <= 14
          ? first.toLocaleDateString(dateLocale(), { month: "short" })
          : null
        : first.getMonth() !== previous.getMonth()
          ? first.toLocaleDateString(dateLocale(), { month: "short" })
          : null,
    );
  }

  const periods = [
    { label: t("settings:stats.today"), sent: stats?.todaySent ?? 0, received: stats?.todayReceived ?? 0 },
    { label: t("settings:stats.last7"), sent: stats?.last7DaysSent ?? 0, received: stats?.last7DaysReceived ?? 0 },
    { label: t("settings:stats.last30"), sent: stats?.last30DaysSent ?? 0, received: stats?.last30DaysReceived ?? 0 },
    { label: t("settings:stats.allTime"), sent: stats?.totalSent ?? 0, received: stats?.totalReceived ?? 0 },
  ];
  const weekdays = [
    { row: 1, label: t("settings:ai.usage.monday") },
    { row: 3, label: t("settings:ai.usage.wednesday") },
    { row: 5, label: t("settings:ai.usage.friday") },
  ];

  return (
    <section className="flex flex-col gap-3 @container">
      <div className="grid grid-cols-2 gap-2 @[820px]:grid-cols-4">
        {periods.map((period) => {
          const total = period.sent + period.received;
          const sentShare = total > 0 ? (period.sent / total) * 100 : 0;
          return (
            <div key={period.label} className="rounded-card border border-hairline bg-bg1 px-3.5 py-3">
              <div className="truncate text-xs font-medium text-ink-faint">{period.label}</div>
              <div className="mt-2 flex items-end justify-between gap-2">
                {(
                  [
                    { key: "sent", value: period.sent, color: "var(--ok)", align: "" },
                    { key: "received", value: period.received, color: "var(--info)", align: "text-right" },
                  ] as const
                ).map((part) => (
                  <div key={part.key} className={`min-w-0 ${part.align}`}>
                    <div
                      className="truncate text-xl font-semibold tabular-nums tracking-tight text-ink"
                      title={part.value.toLocaleString(lang)}
                    >
                      {formatMetricCount(part.value)}
                    </div>
                    <div className={`flex items-center gap-1 text-2xs text-ink-faint ${part.align ? "justify-end" : ""}`}>
                      <span className="size-1.5 rounded-full" style={{ background: part.color }} aria-hidden />
                      {t(`settings:stats.${part.key}`)}
                    </div>
                  </div>
                ))}
              </div>
              <div className="mt-2.5 flex h-1 overflow-hidden rounded-full bg-bg2" aria-hidden>
                {total > 0 && (
                  <>
                    <span style={{ width: `${sentShare}%`, background: "var(--ok)" }} />
                    <span className="flex-1" style={{ background: "var(--info)" }} />
                  </>
                )}
              </div>
            </div>
          );
        })}
      </div>

      <div className="rounded-card border border-hairline bg-bg1 px-4 py-3.5">
        <div className="mb-3 flex flex-wrap items-start justify-between gap-3">
          <div className="min-w-0">
            <div className="text-sm font-medium text-ink">{t("settings:stats.activity")}</div>
            <div className="mt-0.5 text-xs text-ink-faint">
              {t("settings:stats.yearTotal", { total: yearTotal.toLocaleString(lang) })}
            </div>
          </div>
          <Segmented
            value={metric}
            options={[
              { value: "all", label: t("settings:stats.all") },
              { value: "sent", label: t("settings:stats.sent") },
              { value: "received", label: t("settings:stats.received") },
            ]}
            onChange={setMetric}
          />
        </div>
        <div
          className="grid gap-[3px]"
          style={{
            gridTemplateColumns: `auto repeat(${weekCount}, minmax(0, 1fr))`,
            gridTemplateRows: "auto repeat(7, auto)",
          }}
          role="img"
          aria-label={t("settings:stats.activity")}
        >
          {monthLabels.map((label, w) =>
            label ? (
              <span
                key={`m${w}`}
                className="w-0 overflow-visible whitespace-nowrap pb-1 text-2xs leading-none text-ink-faint"
                style={{ gridColumn: w + 2, gridRow: 1 }}
              >
                {label}
              </span>
            ) : null,
          )}
          {weekdays.map((day) => (
            <span
              key={day.row}
              className="self-center pr-2 text-2xs leading-none text-ink-faint"
              style={{ gridColumn: 1, gridRow: day.row + 2 }}
            >
              {day.label}
            </span>
          ))}
          {heatmapDays.map((date, index) => {
            const key = localDateKey(date);
            const day = dayByDate.get(key);
            const sent = day?.sent ?? 0;
            const received = day?.received ?? 0;
            const level = heatmapLevel(windowCounts[index], windowCounts);
            const title = t("settings:stats.dayTitle", {
              date: fullDate(date),
              sent: sent.toLocaleString(lang),
              received: received.toLocaleString(lang),
            });
            return (
              <span
                key={key}
                className="relative aspect-square w-full overflow-hidden rounded-[3px] bg-bg2"
                style={{ gridColumn: Math.floor(index / 7) + 2, gridRow: date.getDay() + 2 }}
                title={title}
              >
                {level > 0 && (
                  <span
                    className="absolute inset-0"
                    style={{ background: heatColor, opacity: HEATMAP_OPACITY[level] }}
                  />
                )}
              </span>
            );
          })}
        </div>
        <div className="mt-3 flex flex-wrap items-center justify-between gap-x-4 gap-y-2 text-2xs text-ink-faint">
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <span>
              {t("settings:stats.average", {
                average: average.toLocaleString(lang, { maximumFractionDigits: average < 10 ? 1 : 0 }),
              })}
            </span>
            {busiest && (
              <span>
                {t("settings:stats.busiest", {
                  date: fullDate(busiest),
                  total: windowCounts[busiestIndex].toLocaleString(lang),
                })}
              </span>
            )}
          </div>
          <div className="flex items-center gap-1">
            <span>{t("settings:ai.usage.less")}</span>
            {HEATMAP_OPACITY.map((opacity, index) => (
              <span key={index} className="relative size-2.5 overflow-hidden rounded-[2px] bg-bg2">
                {index > 0 && (
                  <span className="absolute inset-0" style={{ background: heatColor, opacity }} />
                )}
              </span>
            ))}
            <span>{t("settings:ai.usage.more")}</span>
          </div>
        </div>
      </div>
    </section>
  );
}

function AiSection({
  settings,
  page,
}: {
  settings: Settings;
  page: "models" | "automation";
}) {
  const { t } = useTranslation();
  const { data: status } = useAiStatus();
  const pushToast = useUi((s) => s.pushToast);
  const [apiKey, setApiKey] = useState("");
  const [savingKey, setSavingKey] = useState(false);
  const [editingKey, setEditingKey] = useState(false);
  const [baseUrl, setBaseUrl] = useState(settings.aiBaseUrl);
  const [model, setModel] = useState(settings.aiModel);
  const [forceCustom, setForceCustom] = useState(false);
  const [categoryPrompt, setCategoryPrompt] = useState(
    settings.aiCategoryPrompt,
  );
  const [resorting, setResorting] = useState(false);
  const baseUrlRef = useRef<HTMLInputElement>(null);
  const { data: models, error: modelsError } = useAiModels(settings.aiBaseUrl);
  const onDevice = isAppleAi(settings.aiBaseUrl);
  const appleState = status?.appleIntelligence ?? "unsupported";
  // Only offer Apple Intelligence on Macs that could run it (or if it's
  // already selected, so the picker never shows a blank choice).
  const presets = AI_PROVIDER_PRESETS.filter(
    (p) => p.id !== "apple" || onDevice || appleState !== "unsupported",
  );

  // Follow external settings refreshes (initial load, other writers).
  useEffect(() => setBaseUrl(settings.aiBaseUrl), [settings.aiBaseUrl]);
  useEffect(() => setModel(settings.aiModel), [settings.aiModel]);
  useEffect(
    () => setCategoryPrompt(settings.aiCategoryPrompt),
    [settings.aiCategoryPrompt],
  );

  const resort = async () => {
    if (resorting) return;
    setResorting(true);
    try {
      const n = await call("reroute_all", {});
      pushToast({
        kind: "info",
        message: t("settings:ai.resorted", { count: n }),
        durationMs: 2500,
      });
      void queryClient.invalidateQueries({ queryKey: ["threads"] });
      void queryClient.invalidateQueries({ queryKey: ["unreadCounts"] });
      void queryClient.invalidateQueries({ queryKey: ["labels"] });
    } catch (err) {
      pushToast({ kind: "error", message: errorMessage(err) });
    } finally {
      setResorting(false);
    }
  };

  const saveKey = async () => {
    if (savingKey) return;
    setSavingKey(true);
    try {
      await call("set_ai_key", { apiKey: apiKey.trim() });
      pushToast({
        kind: "info",
        message: apiKey.trim()
          ? t("settings:ai.keySaved")
          : t("settings:ai.keyCleared"),
        durationMs: 2500,
      });
      setApiKey("");
      setEditingKey(false);
      void queryClient.invalidateQueries({ queryKey: ["aiStatus"] });
      // The list fetched before the key existed was refused; load it again.
      void queryClient.invalidateQueries({ queryKey: ["aiModels"] });
    } catch (err) {
      pushToast({
        kind: "error",
        message: errorMessage(err),
      });
    } finally {
      setSavingKey(false);
    }
  };

  const commitField = (patch: Partial<Settings>): Promise<boolean> => {
    const key = Object.keys(patch)[0] as keyof Settings;
    if (patch[key] === settings[key]) return Promise.resolve(false);
    return updateSettings(patch);
  };

  const presetId = forceCustom
    ? "custom"
    : onDevice
      ? "apple"
      : (AI_PROVIDER_PRESETS.find((p) => p.baseUrl === settings.aiBaseUrl)?.id ?? "custom");
  const providerName =
    presetId === "custom"
      ? t("settings:ai.customProvider")
      : (AI_PROVIDER_PRESETS.find((p) => p.id === presetId)?.label ?? "");
  // Local servers (http://) take no key; a saved key is what "configured" means otherwise.
  const localServer = settings.aiBaseUrl.trim().startsWith("http://");
  const keySaved = !onDevice && !localServer && status?.configured === true;
  const stateTone = !status ? undefined : status.configured ? "ok" : "warn";
  const stateText = !status
    ? t("settings:ai.state.loading")
    : onDevice
      ? status.configured
        ? t("settings:ai.state.onDevice")
        : t(`settings:ai.appleState.${appleState}`)
      : status.configured
        ? localServer
          ? t("settings:ai.state.local")
          : t("settings:ai.state.connected")
        : t("settings:ai.state.needsKey");

  return (
    <section className={a.page}>
      {page === "models" ? (
        <>
          <SettingsGroup
            title={t("settings:ai.chatSection")}
            description={t("settings:ai.chatIntro")}
          >
            <div className={a.hero}>
              <ProviderMark presetId={presetId} name={providerName} />
              <div className={a.heroText}>
                <div className={a.heroName}>{providerName}</div>
                <div className={a.heroModel} data-empty={!onDevice && !settings.aiModel ? "" : undefined}>
                  {onDevice
                    ? t("settings:ai.onDeviceModel")
                    : settings.aiModel || t("settings:ai.state.noModel")}
                </div>
              </div>
              <span className={a.state} data-tone={stateTone} role="status">
                <span className={a.dot} />
                <span className={a.stateText}>{stateText}</span>
              </span>
            </div>

            <div className={a.form}>
              <div className={a.field}>
                <span className={a.fieldLabel}>{t("settings:ai.providerLabel")}</span>
                <div className={a.fieldControl}>
                  <Select
                    aria-label={t("settings:ai.providerLabel")}
                    value={presetId}
                    onChange={(e) => {
                      if (e.target.value === "custom") {
                        // Keep whatever URL is set and hand focus to the endpoint
                        // field (the on-device sentinel isn't a URL anyone wants to edit).
                        if (onDevice) void updateSettings({ aiBaseUrl: "" });
                        setForceCustom(true);
                        requestAnimationFrame(() => {
                          baseUrlRef.current?.focus();
                          baseUrlRef.current?.select();
                        });
                        return;
                      }
                      const preset = AI_PROVIDER_PRESETS.find((p) => p.id === e.target.value);
                      if (!preset) return;
                      setForceCustom(false);
                      void updateSettings({
                        aiBaseUrl: preset.baseUrl,
                        ...(preset.defaultModel ? { aiModel: preset.defaultModel } : {}),
                      });
                    }}
                    className="!w-full"
                  >
                    {presets.map((p) => (
                      <option key={p.id} value={p.id}>
                        {p.label}
                      </option>
                    ))}
                    <option value="custom">{t("settings:ai.customProvider")}</option>
                  </Select>
                  {onDevice && <span className={a.fieldHint}>{t("settings:ai.appleProviderHint")}</span>}
                </div>
              </div>

              {!onDevice && presetId === "custom" && (
                <div className={a.field}>
                  <span className={a.fieldLabel}>{t("settings:ai.baseUrlLabel")}</span>
                  <div className={a.fieldControl}>
                    <FxInput
                      fxClassName="w-full"
                      mono
                      label={t("settings:ai.baseUrlLabel")}
                      ref={baseUrlRef}
                      value={baseUrl}
                      onChange={(e) => setBaseUrl(e.target.value)}
                      onBlur={() => commitField({ aiBaseUrl: baseUrl.trim() })}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") commitField({ aiBaseUrl: baseUrl.trim() });
                      }}
                      placeholder={t("settings:ai.baseUrlPlaceholder")}
                      spellCheck={false}
                      className={`${inputCls} !w-full`}
                    />
                    <span className={a.fieldHint}>{t("settings:ai.endpointHint")}</span>
                  </div>
                </div>
              )}

              {!onDevice && (
                <div className={a.field}>
                  <span className={a.fieldLabel}>{t("settings:ai.modelLabel")}</span>
                  <div className={a.fieldControl}>
                    <ModelInput
                      fluid
                      value={model}
                      baseUrl={settings.aiBaseUrl}
                      placeholder={t("settings:ai.modelPlaceholder")}
                      onCommit={(v) => {
                        setModel(v);
                        return commitField({ aiModel: v });
                      }}
                    />
                    <datalist id="ai-model-options">
                      {(models ?? []).map((id) => (
                        <option key={id} value={id} />
                      ))}
                    </datalist>
                    <span className={a.fieldHint} data-tone={modelsError && !models?.length ? "error" : undefined}>
                      {models && models.length > 0
                        ? t("settings:ai.modelsAvailableShort", { n: models.length })
                        : modelsError
                          ? t("settings:ai.modelsFailed", { error: errorMessage(modelsError) })
                          : t("settings:ai.modelHintEmpty")}
                    </span>
                  </div>
                </div>
              )}

              {!onDevice && !localServer && (
                <div className={a.field}>
                  <span className={a.fieldLabel}>{t("settings:ai.apiKeyLabel")}</span>
                  <div className={a.fieldControl}>
                    {keySaved && !editingKey ? (
                      <div className={a.keySaved}>
                        <Icon name="lock" size={14} />
                        <span className={a.keySavedText}>
                          <span className={a.keyDots}>••••••••</span> {t("settings:ai.keyStored")}
                        </span>
                        <Button size="sm" variant="ghost" onClick={() => setEditingKey(true)}>
                          {t("settings:ai.replaceKey")}
                        </Button>
                      </div>
                    ) : (
                      <div className={a.inline}>
                        <FxInput
                          fxClassName="w-full"
                          mono
                          label={t("settings:ai.apiKeyLabel")}
                          type="password"
                          value={apiKey}
                          disabled={savingKey}
                          autoFocus={editingKey}
                          onChange={(e) => setApiKey(e.target.value)}
                          onKeyDown={(e) => {
                            if (e.key === "Enter") void saveKey();
                            if (e.key === "Escape" && editingKey) {
                              e.stopPropagation();
                              setApiKey("");
                              setEditingKey(false);
                            }
                          }}
                          placeholder={t("settings:ai.apiKeyPlaceholder")}
                          autoComplete="off"
                          className={`${inputCls} !w-full`}
                        />
                        {editingKey && (
                          <Button
                            variant="ghost"
                            onClick={() => {
                              setApiKey("");
                              setEditingKey(false);
                            }}
                          >
                            {t("settings:ai.cancel")}
                          </Button>
                        )}
                        <Button variant="primary" busy={savingKey} onClick={() => void saveKey()}>
                          {t("settings:ai.save")}
                        </Button>
                      </div>
                    )}
                    {/* The saved row already says where the key lives. */}
                    {(!keySaved || editingKey) && (
                      <span className={a.fieldHint}>
                        {editingKey ? t("settings:ai.apiKeyHintReplace") : t("settings:ai.apiKeyHintNew")}
                      </span>
                    )}
                  </div>
                </div>
              )}
            </div>

            {usesOpenRouter(settings) && (
              <SettingRow
                label={t("settings:ai.zeroRetentionLabel")}
                hint={t("settings:ai.zeroRetentionHint")}
              >
                <Toggle
                  label={t("settings:ai.zeroRetentionLabel")}
                  checked={settings.aiZeroRetention}
                  onChange={(aiZeroRetention) => void updateSettings({ aiZeroRetention })}
                />
              </SettingRow>
            )}
          </SettingsGroup>

          {!onDevice && (
            <SettingsGroup
              title={t("settings:ai.tasksSection")}
              description={t("settings:ai.tasksIntro")}
            >
              <div className={a.sub}>
                <div className={a.subHead}>
                  <span className={a.subTitle}>{t("settings:ai.tiersSection")}</span>
                  <span className={a.subHint}>
                    {t("settings:ai.tiersBlank", { model: settings.aiModel || t("settings:ai.modelLabel") })}
                  </span>
                </div>
                {TIER_FIELDS.map(({ tier, field }, i) => (
                  <div key={tier} className={a.tierRow}>
                    <div className="min-w-0">
                      <div className={a.tierName}>
                        <span className={a.tierBars} aria-hidden="true">
                          {[0, 1, 2].map((b) => (
                            <span key={b} data-on={b <= i ? "" : undefined} />
                          ))}
                        </span>
                        {t(`settings:ai.tier.${tier}`)}
                      </div>
                      <div className={a.rowHint}>{t(`settings:ai.tierHint.${tier}`)}</div>
                    </div>
                    <div className={a.tierInput}>
                      <ModelInput
                        fluid
                        size="sm"
                        value={settings[field]}
                        baseUrl={settings.aiBaseUrl}
                        placeholder={settings.aiModel || t("settings:ai.tierFallback")}
                        onCommit={(v) => commitField({ [field]: v })}
                      />
                    </div>
                  </div>
                ))}
              </div>

              <div className={a.sub}>
                <div className={a.subHead}>
                  <span className={a.subTitle}>{t("settings:ai.routingSection")}</span>
                </div>
                {ROUTES.map(({ field, key }) => (
                  <div key={field} className={a.routeRow}>
                    <div className="min-w-0">
                      <div className={a.tierName}>{t(`settings:ai.route.${key}`)}</div>
                      <div className={a.rowHint}>{t(`settings:ai.route.${key}Hint`)}</div>
                    </div>
                    <Segmented<AiTier>
                      value={settings[field]}
                      options={AI_TIERS.map((tier) => ({ value: tier, label: t(`settings:ai.tier.${tier}`) }))}
                      onChange={(v) => void commitField({ [field]: v })}
                    />
                  </div>
                ))}
              </div>
            </SettingsGroup>
          )}

          <VoiceSection settings={settings}>
            <SettingRow
              label={t("settings:ai.quickRepliesLabel")}
              hint={t("settings:ai.quickRepliesHint")}
            >
              <Toggle
                label={t("settings:ai.quickRepliesLabel")}
                checked={settings.aiQuickReplies}
                onChange={(aiQuickReplies) => void updateSettings({ aiQuickReplies })}
              />
            </SettingRow>
          </VoiceSection>

          <SettingsGroup
            title={t("settings:translate.section")}
            description={t("settings:translate.intro")}
          >
            <SettingRow
              label={t("settings:translate.engine")}
              hint={t(`settings:translate.engineHint_${settings.translateEngine}`)}
            >
              <Segmented<TranslateEngine>
                value={settings.translateEngine}
                options={[
                  { value: "llm", label: t("settings:translate.engine_llm") },
                  { value: "on_device", label: t("settings:translate.engineShort_on_device") },
                ]}
                onChange={(translateEngine) => void commitField({ translateEngine })}
              />
            </SettingRow>
            <SettingRow label={t("settings:translate.target")} hint={t("settings:translate.targetHint")}>
              <Select
                aria-label={t("settings:translate.target")}
                value={settings.translateTarget}
                onChange={(e) => commitField({ translateTarget: e.target.value })}
                className="!w-[220px]"
              >
                <option value="">
                  {t("settings:translate.targetApp", { language: languageName(baseLanguage(i18n.language || "en")) })}
                </option>
                {TRANSLATE_LANGUAGES.map((code) => (
                  <option key={code} value={code}>
                    {languageName(code)}
                  </option>
                ))}
              </Select>
            </SettingRow>
            <SettingRow label={t("settings:translate.offer")} hint={t("settings:translate.offerHint")}>
              <Toggle
                label={t("settings:translate.offer")}
                checked={settings.translateOffer}
                onChange={(translateOffer) => void updateSettings({ translateOffer })}
              />
            </SettingRow>
            <SettingRow label={t("settings:translate.never")} hint={t("settings:translate.neverHint")} stacked>
              <TranslateNeverSetting settings={settings} />
            </SettingRow>
          </SettingsGroup>

          <DecisionSettings
            settings={settings}
            update={(patch) => void updateSettings(patch)}
          />
        </>
      ) : (
        <>
          <SettingsGroup
            title={t("settings:ai.categorizeSection")}
            description={t("settings:ai.categorizeIntro")}
          >
          <SettingRow
            label={t("settings:ai.categorizeLabel")}
            hint={t("settings:ai.categorizeHint")}
          >
            <Toggle
              label={t("settings:ai.categorizeLabel")}
              checked={settings.aiCategorize}
              onChange={(aiCategorize) => void updateSettings({ aiCategorize })}
            />
          </SettingRow>
          {settings.aiCategorize && !onDevice && (
            <ScenarioRouteRow
              label={t("settings:ai.routeCategorize")}
              hint={t("settings:ai.routeCategorizeHint")}
              value={settings.aiTierCategorize}
              onChange={(v) => commitField({ aiTierCategorize: v })}
              tierLabel={(tier) => t(`settings:ai.tier.${tier}`)}
            />
          )}
          <RunAutomationsRow
            rules={settings.aiAutomationRules}
            categorize={settings.autoLabelsEnabled && settings.aiCategorize}
            busy={resorting}
            onRun={() => void resort()}
          />
          </SettingsGroup>

          <SettingsGroup
            title={t("settings:rules.section")}
            description={t("settings:rules.intro")}
          >
            <RulesEditor
              settings={settings}
              commit={(aiAutomationRules) =>
                updateSettings({ aiAutomationRules })
              }
            />
          </SettingsGroup>
          {settings.aiCategorize && (
            <div className="flex flex-col gap-3">
              <SettingsGroup
                title={t("settings:categories.section")}
                description={t("settings:categories.intro")}
                flush
              >
                <div>
                  <CategoriesEditor
                    settings={settings}
                    update={(patch) => void updateSettings(patch)}
                  />
                </div>
              </SettingsGroup>
              <details className="group rounded-card border border-hairline bg-bg1">
                <summary className="flex cursor-pointer list-none items-center justify-between px-3.5 py-3 text-sm font-medium text-ink-muted">
                  <span>{t("settings:ai.categoryPromptLabel")}</span>
                  <Icon
                    name="chevronDown"
                    size={14}
                    className="transition-transform group-open:rotate-180"
                  />
                </summary>
                <div className="flex flex-col gap-2 border-t border-hairline px-3.5 py-3">
                  <FxTextarea
                    label={t("settings:ai.categoryPromptLabel")}
                    value={categoryPrompt}
                    onChange={(e) => setCategoryPrompt(e.target.value)}
                    onBlur={() => {
                      if (categoryPrompt !== settings.aiCategoryPrompt)
                        void updateSettings({
                          aiCategoryPrompt: categoryPrompt,
                        });
                    }}
                    rows={6}
                    spellCheck={false}
                    placeholder={t("settings:ai.categoryPromptPlaceholder")}
                    className={`${inputCls} w-full resize-y !text-sm leading-relaxed`}
                  />
                  <p className="text-xs text-ink-faint">
                    {t("settings:ai.categoryPromptHint")}
                  </p>
                </div>
              </details>
            </div>
          )}
        </>
      )}
    </section>
  );
}

/** Semantic search: local embedding backend, model picker, index progress. */
/** "Run automations": runs straight away when the rules only file and tag
 *  mail, and asks first when one would archive, trash or otherwise change
 *  mail, or call the AI, saying how many inbox conversations it runs on. */
function RunAutomationsRow({
  rules,
  categorize,
  busy,
  onRun,
}: {
  rules: AiAutomationRule[];
  categorize: boolean;
  busy: boolean;
  onRun: () => void;
}) {
  const { t } = useTranslation();
  const { data: splits } = useSplits();
  const risk = automationRisk(rules, categorize, splits);
  const { data: totals } = useTabTotals(null, risk != null);
  const [confirming, setConfirming] = useState(false);
  const asking = confirming && risk != null;
  return (
    <SettingRow
      label={t("settings:ai.resortLabel")}
      hint={
        asking ? (
          <span role="alert" className="text-danger">
            {automationRiskMessage(risk, totals?.inbox, t)}
          </span>
        ) : (
          t("settings:ai.resortHint")
        )
      }
    >
      {asking ? (
        <div className="flex items-center gap-1.5">
          <Button size="sm" variant="ghost" autoFocus onClick={() => setConfirming(false)}>
            {t("common:action.cancel")}
          </Button>
          <Button
            size="sm"
            variant="danger"
            onClick={() => {
              setConfirming(false);
              onRun();
            }}
          >
            {t("settings:ai.resortConfirmRun")}
          </Button>
        </div>
      ) : (
        <Button
          size="sm"
          busy={busy}
          onClick={() => (risk ? setConfirming(true) : onRun())}
        >
          {busy ? t("settings:ai.resorting") : t("settings:ai.resort")}
        </Button>
      )}
    </SettingRow>
  );
}

function SemanticSearchSection({ settings }: { settings: Settings }) {
  const { t } = useTranslation();
  const { data: status } = useEmbeddingStatus();
  const pushToast = useUi((s) => s.pushToast);
  const [reindexing, setReindexing] = useState(false);
  const [clearingHistory, setClearingHistory] = useState(false);

  const on = settings.embeddingBackend === "local";
  const download = modelDownloadNeeded(settings.embeddingModel, status);
  const phase = status ? modelPhase(status) : null;

  // Search learns from the results you open; this forgets all of it.
  const clearHistory = async () => {
    setClearingHistory(true);
    try {
      await call("clear_search_history", {});
      clearRecentSearches();
      pushToast({ kind: "info", message: t("settings:rag.historyCleared"), durationMs: 2500 });
      void queryClient.invalidateQueries({ queryKey: ["search"] });
    } catch (err) {
      pushToast({ kind: "error", message: errorMessage(err) });
    } finally {
      setClearingHistory(false);
    }
  };
  const pct =
    status && status.total > 0
      ? Math.round((status.embedded / status.total) * 100)
      : 0;

  const reindex = async () => {
    setReindexing(true);
    try {
      const n = await call("semantic_reindex", {});
      pushToast({
        kind: "info",
        message: t("settings:rag.reindexToast", { count: n }),
        durationMs: 2500,
      });
      void queryClient.invalidateQueries({ queryKey: ["embeddingStatus"] });
    } catch (err) {
      pushToast({ kind: "error", message: errorMessage(err) });
    } finally {
      setReindexing(false);
    }
  };

  return (
    <SettingsGroup>
      <SettingRow
        label={t("settings:rag.toggleLabel")}
        hint={t("settings:rag.toggleHint")}
      >
        <Toggle
          label={t("settings:rag.toggleLabel")}
          checked={on}
          onChange={(enabled) =>
            void updateSettings({ embeddingBackend: enabled ? "local" : "off" })
          }
        />
      </SettingRow>
      {on && (
        <>
          <SettingRow
            label={t("settings:rag.modelLabel")}
            hint={t("settings:rag.modelHint")}
          >
            <Select
              value={settings.embeddingModel}
              onChange={(e) => {
                void updateSettings({ embeddingModel: e.target.value }).then(() =>
                  queryClient.invalidateQueries({ queryKey: ["embeddingStatus"] }),
                );
              }}
              className="!w-[280px]"
            >
              {EMBEDDING_MODELS.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.label}
                </option>
              ))}
            </Select>
          </SettingRow>
          {/* Only BGE Small ships with comail; any other model is fetched
              from Hugging Face on first use. */}
          {download && (
            <div
              role="note"
              className="mx-4 my-3 flex items-start gap-2 rounded-control border border-hairline bg-bg2 px-3 py-2 text-xs leading-relaxed text-ink-muted"
            >
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" className="mt-px shrink-0" aria-hidden>
                <path d="M12 3v12M7 10l5 5 5-5M5 21h14" />
              </svg>
              <span>
                {download.bytes != null
                  ? t("settings:rag.downloadNotice", {
                      // Whole megabytes, as Hugging Face lists the files.
                      size: `${new Intl.NumberFormat(i18n.language).format(Math.round(download.bytes / 1e6))} ${t("common:unit.megabytes")}`,
                    })
                  : t("settings:rag.downloadNoticeNoSize")}
              </span>
            </div>
          )}
          <SettingRow
            label={t("settings:rag.indexLabel")}
            hint={
              status
                ? phase?.kind === "downloading"
                  ? phase.total > 0
                    ? t("settings:rag.downloadingModelProgress", {
                        received: formatSize(phase.received),
                        total: formatSize(phase.total),
                      })
                    : t("settings:rag.downloadingModel")
                  : phase?.kind === "loading"
                    ? t("settings:rag.loadingModel")
                    : `${t("settings:rag.indexStatus", {
                        embedded: status.embedded.toLocaleString(i18n.language),
                        total: status.total.toLocaleString(i18n.language),
                      })}${
                        status.pending
                          ? ` · ${t("settings:rag.indexQueued", {
                              count: status.pending,
                              n: status.pending.toLocaleString(i18n.language),
                            })}`
                          : ""
                      }`
                : "…"
            }
          >
            <div className="flex items-center gap-3">
              <div className="h-1.5 w-[160px] overflow-hidden rounded-full bg-[var(--bg4)]">
                <div
                  className={`co-progress-fill h-full rounded-full bg-[var(--accent)]${
                    phase || pct < 100 || (status?.pending ?? 0) > 0 || reindexing
                      ? " is-loading"
                      : ""
                  }`}
                  // While downloading, the bar tracks the download.
                  style={{ width: `${phase?.kind === "downloading" ? (phase.percent ?? 0) : pct}%` }}
                />
              </div>
              <Button size="sm" busy={reindexing} onClick={() => void reindex()}>
                {reindexing ? t("settings:rag.rebuilding") : t("settings:rag.rebuild")}
              </Button>
            </div>
          </SettingRow>
          {/* Heads-up about CPU: amber while indexing is actually running. */}
          <div
            role="note"
            className={`mx-4 my-3 flex items-start gap-2 rounded-control border px-3 py-2 text-xs leading-relaxed ${
              (status?.pending ?? 0) > 0 || reindexing || (status && !status.ready)
                ? "border-star/40 bg-star/10 text-ink"
                : "border-hairline bg-bg2 text-ink-muted"
            }`}
          >
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" className="mt-px shrink-0 text-star" aria-hidden>
              <rect x="5" y="5" width="14" height="14" rx="2" />
              <path d="M9 9h6v6H9zM9 2v3M15 2v3M9 19v3M15 19v3M2 9h3M2 15h3M19 9h3M19 15h3" />
            </svg>
            <span>{t("settings:rag.cpuWarning")}</span>
          </div>
        </>
      )}
      <SettingRow
        label={t("settings:rag.historyLabel")}
        hint={t("settings:rag.historyHint")}
      >
        <Button size="sm" busy={clearingHistory} onClick={() => void clearHistory()}>
          {t("settings:rag.historyClear")}
        </Button>
      </SettingRow>
    </SettingsGroup>
  );
}

/** Writing voice: learn a style profile from sent mail and draft in it. */
function VoiceSection({ settings, children }: { settings: Settings; children?: ReactNode }) {
  const { t } = useTranslation();
  const pushToast = useUi((s) => s.pushToast);
  const learn = useLearnVoice();
  const [profile, setProfile] = useState(settings.voiceProfile);

  useEffect(() => setProfile(settings.voiceProfile), [settings.voiceProfile]);

  const learned = settings.voiceLearnedAt > 0;
  const runLearn = () => {
    learn.mutate(undefined, {
      onSuccess: (p) => {
        setProfile(p);
        pushToast({
          kind: "info",
          message: t("settings:voice.learnedToast"),
          durationMs: 2500,
        });
      },
      onError: (e) => pushToast({ kind: "error", message: errorMessage(e) }),
    });
  };

  return (
    <SettingsGroup title={t("settings:ai.writingSection")}>
      {children}
      <SettingRow
        label={t("settings:voice.draftLabel")}
        hint={t("settings:voice.draftHint")}
      >
        <Toggle
          label={t("settings:voice.draftLabel")}
          checked={settings.voiceDrafting}
          onChange={(voiceDrafting) => void updateSettings({ voiceDrafting })}
        />
      </SettingRow>
      <SettingRow
        label={t("settings:voice.profileLabel")}
        hint={
          learned
            ? t("settings:voice.learnedOn", {
                date: new Date(settings.voiceLearnedAt).toLocaleDateString(dateLocale()),
              })
            : t("settings:voice.notLearned")
        }
      >
        <Button variant="ai" size="sm" busy={learn.isPending} onClick={runLearn}>
          {learn.isPending
            ? t("settings:voice.learning")
            : learned
              ? t("settings:voice.relearn")
              : t("settings:voice.learn")}
        </Button>
      </SettingRow>
      {(learned || profile) && (
        <div>
          <FxTextarea
            mono
            value={profile}
            onChange={(e) => setProfile(e.target.value)}
            onBlur={() => {
              if (profile !== settings.voiceProfile)
                void updateSettings({ voiceProfile: profile });
            }}
            rows={5}
            spellCheck={false}
            placeholder={t("settings:voice.profilePlaceholder")}
            aria-label={t("settings:voice.profileLabel")}
            className={`${inputCls} w-full resize-y font-mono !text-sm leading-relaxed`}
          />
        </div>
      )}
    </SettingsGroup>
  );
}

const SYNC_DOT: Record<SyncState, string> = {
  idle: "var(--ok)",
  syncing: "var(--info)",
  error: "var(--danger)",
  needs_reauth: "var(--danger)",
  offline: "var(--bg4)",
};

function SyncSection() {
  const { t } = useTranslation();
  const { data: accounts } = useAccounts();
  const syncStatuses = useUi((state) => state.syncStatuses);
  const replaceSyncStatuses = useUi((state) => state.replaceSyncStatuses);
  const pushToast = useUi((state) => state.pushToast);
  const [busyAccountId, setBusyAccountId] = useState<number | null>(null);
  // A pass started from the top bar or the palette also blocks these buttons.
  const manualSyncRunning = useManualSyncBusy(null);
  const [reauthAccountId, setReauthAccountId] = useState<number | null>(null);

  const phaseLabel = (phase: SyncBackgroundPhase) => {
    switch (phase) {
      case "headers":
        return t("settings:sync.phase.headers");
      case "content":
        return t("settings:sync.phase.content");
      case "indexing":
        return t("settings:sync.phase.indexing");
      case "retrying":
        return t("settings:sync.phase.retrying");
    }
  };

  const syncNow = async (accountId: number, email: string) => {
    setBusyAccountId(accountId);
    try {
      // Resolves after the account's foreground Inbox pass and the cache and
      // status refresh (shared with the top bar and the command palette).
      await syncNowAndRefresh(accountId);
      pushToast({
        kind: "info",
        message: t("settings:sync.syncComplete", { email }),
      });
    } catch (error) {
      pushToast({
        kind: "error",
        message: t("settings:sync.syncFailed", {
          email,
          detail: errorMessage(error),
        }),
      });
    } finally {
      setBusyAccountId(null);
    }
  };

  // Reauth reopens the provider's browser consent and swaps fresh tokens onto
  // the same account; a second click while waiting cancels the pending flow.
  const reauth = async (accountId: number, email: string) => {
    if (reauthAccountId === accountId) {
      void call("cancel_oauth", {}).catch(() => {});
      return;
    }
    setReauthAccountId(accountId);
    try {
      await call("reauth_account", { accountId });
      const statuses = (await call("get_sync_status", {}))
        .map(normalizeSyncStatus)
        .filter((status): status is SyncStatus => status != null);
      replaceSyncStatuses(statuses);
      await queryClient.invalidateQueries({ queryKey: ["accounts"] });
      pushToast({
        kind: "info",
        message: t("settings:sync.reauthDone", { email }),
      });
    } catch (error) {
      const message = errorMessage(error);
      if (!message.includes("sign-in cancelled")) {
        pushToast({
          kind: "error",
          message: t("settings:sync.reauthFailed", { email, detail: message }),
        });
      }
    } finally {
      setReauthAccountId(null);
    }
  };

  return (
    (accounts ?? []).length === 0 ? (
      <EmptyState icon="repeat" title={t("settings:sync.noAccounts")} />
    ) : (
    <SettingsGroup title={t("settings:section.accounts")}>
      {(accounts ?? []).map((account) => {
        const status: SyncStatus = syncStatuses[account.id] ?? {
          accountId: account.id,
          state: account.syncState,
          foregroundPhase: account.syncState === "syncing" ? "inbox" : "idle",
          background: null,
        };
        const busy = busyAccountId === account.id;
        const foreground =
          status.foregroundPhase === "inbox"
            ? t("settings:sync.checking")
            : status.state === "idle"
              ? t("settings:sync.upToDate")
              : t(`common:syncState.${status.state}`);
        const background = status.background;
        const percent =
          background && background.total > 0
            ? Math.min(
                100,
                Math.max(0, (background.done / background.total) * 100),
              )
            : 0;

        return (
          <div key={account.id} className="!py-4">
            <div className="flex items-center gap-2.5">
              <span
                className="size-2 shrink-0 rounded-full"
                style={{ background: SYNC_DOT[status.state] }}
              />
              <div className="min-w-0 flex-1">
                <div className="truncate text-base font-medium text-ink">
                  {account.email}
                </div>
                <div className="text-xs text-ink-faint">
                  {t(`settings:accounts.provider.${account.provider}`)} ·{" "}
                  {t(`common:syncState.${status.state}`)}
                </div>
              </div>
              {status.state === "needs_reauth" &&
              account.provider !== "imap" ? (
                <Button
                  variant="primary"
                  size="sm"
                  busy={reauthAccountId === account.id}
                  disabled={
                    reauthAccountId != null && reauthAccountId !== account.id
                  }
                  aria-label={t("settings:sync.reauthAccount", {
                    email: account.email,
                  })}
                  onClick={() => void reauth(account.id, account.email)}
                >
                  {reauthAccountId === account.id
                    ? t("settings:sync.reauthWaiting")
                    : t("common:reauthBanner.action", {
                        provider: t(
                          `settings:accounts.provider.${account.provider}`,
                        ),
                      })}
                </Button>
              ) : (
                <Button
                  size="sm"
                  busy={busy || status.foregroundPhase === "inbox"}
                  disabled={busyAccountId != null || manualSyncRunning}
                  aria-label={t("settings:sync.syncNowAccount", {
                    email: account.email,
                  })}
                  onClick={() => void syncNow(account.id, account.email)}
                >
                  {busy || status.foregroundPhase === "inbox"
                    ? t("settings:sync.syncingNow")
                    : t("settings:sync.syncNow")}
                </Button>
              )}
            </div>

            <div className="mt-4 grid grid-cols-[110px_minmax(0,1fr)] gap-x-4 gap-y-3 border-t border-hairline pt-3 text-sm">
              <span className="text-ink-faint">
                {t("settings:sync.foreground")}
              </span>
              <span className="text-ink">{foreground}</span>

              <span className="text-ink-faint">
                {t("settings:sync.background")}
              </span>
              {background ? (
                <div className="min-w-0">
                  <div className="flex items-center justify-between gap-3">
                    <span className="text-ink">
                      {phaseLabel(background.phase)}
                    </span>
                    <span className="shrink-0 tabular-nums text-ink-muted">
                      {t("settings:sync.progress", {
                        done: background.done.toLocaleString(),
                        total: background.total.toLocaleString(),
                      })}
                    </span>
                  </div>
                  <div
                    className="mt-2 h-1.5 overflow-hidden rounded-full bg-bg3"
                    role="progressbar"
                    aria-label={phaseLabel(background.phase)}
                    aria-valuemin={0}
                    aria-valuemax={background.total}
                    aria-valuenow={Math.min(background.done, background.total)}
                  >
                    <div
                      className={`co-progress-fill h-full rounded-full bg-accent${
                        percent < 100 ? " is-loading" : ""
                      }`}
                      style={{ width: `${percent}%` }}
                    />
                  </div>
                  <div className="mt-1.5 text-xs text-ink-faint">
                    {t("settings:sync.failed", { count: background.failed })}
                  </div>
                </div>
              ) : (
                <span className="text-ink">{t("settings:sync.complete")}</span>
              )}
            </div>
          </div>
        );
      })}
    </SettingsGroup>
    )
  );
}

/** BETA UI opt-in. Per-device (localStorage), so it applies instantly and
 *  never syncs to other installs. */
function BetaUiRow() {
  const { t } = useTranslation();
  const beta = useBetaUi();
  const fullWidth = useBetaFullWidth();
  const readerFullWidth = useBetaReaderFullWidth();
  const toolbarIcons = useFocusToolbarIcons();
  const commandBar = useFocusCommandBar();
  const mailboxBar = useFocusMailboxBar();
  const folderTree = useFocusFolderTree();
  const openMotion = useFocusOpenMotion();
  const threadStyle = useFocusThreadStyle();
  const focusLabelId = useId();
  return (
    <div>
      <LayoutPicker labelId={focusLabelId} />
      {/* Focus layout preferences apply only while Focus is enabled. */}
      {beta && (
        <div className={fx.focusSubsettings} role="group" aria-label={t("settings:betaUi.label")}>
          <SettingRow label={t("settings:betaUi.threadStyleLabel")} hint={t("settings:betaUi.threadStyleHint")}>
            <Segmented<FocusThreadStyle>
              value={threadStyle}
              options={[
                { value: "focus", label: t("settings:betaUi.threadStyleFocus") },
                { value: "classic", label: t("settings:betaUi.threadStyleClassic") },
              ]}
              onChange={setFocusThreadStyle}
            />
          </SettingRow>
          <SettingRow label={t("settings:betaUi.toolbarIconsLabel")} hint={t("settings:betaUi.toolbarIconsHint")}>
            <Toggle label={t("settings:betaUi.toolbarIconsLabel")} checked={toolbarIcons} onChange={setFocusToolbarIcons} />
          </SettingRow>
          <SettingRow label={t("settings:betaUi.commandBarLabel")} hint={t("settings:betaUi.commandBarHint")}>
            <Segmented<FocusCommandBar>
              value={commandBar}
              options={[
                { value: "full", label: t("settings:betaUi.commandBarFull") },
                { value: "compact", label: t("settings:betaUi.commandBarCompact") },
                { value: "hidden", label: t("settings:betaUi.commandBarHidden") },
              ]}
              onChange={setFocusCommandBar}
            />
          </SettingRow>
          <SettingRow label={t("settings:betaUi.mailboxBarLabel")} hint={t("settings:betaUi.mailboxBarHint")}>
            <Toggle label={t("settings:betaUi.mailboxBarLabel")} checked={mailboxBar} onChange={setFocusMailboxBar} />
          </SettingRow>
          <SettingRow label={t("settings:betaUi.folderTreeLabel")} hint={t("settings:betaUi.folderTreeHint")}>
            <Toggle label={t("settings:betaUi.folderTreeLabel")} checked={folderTree} onChange={setFocusFolderTree} />
          </SettingRow>
          <SettingRow label={t("settings:betaUi.fullWidthLabel")} hint={t("settings:betaUi.fullWidthHint")}>
            <Toggle label={t("settings:betaUi.fullWidthLabel")} checked={fullWidth} onChange={setBetaFullWidth} />
          </SettingRow>
          <SettingRow label={t("settings:betaUi.readerFullWidthLabel")} hint={t("settings:betaUi.readerFullWidthHint")}>
            <Toggle
              label={t("settings:betaUi.readerFullWidthLabel")}
              checked={readerFullWidth}
              onChange={setBetaReaderFullWidth}
            />
          </SettingRow>
          <SettingRow label={t("settings:betaUi.openDurationLabel")} hint={t("settings:betaUi.openDurationHint")}>
            <Segmented
              value={openMotion.duration}
              options={FOCUS_OPEN_DURATIONS.map((n) => ({
                value: n as number,
                label: n === 0 ? t("settings:betaUi.off") : t("settings:betaUi.ms", { n }),
              }))}
              onChange={(duration) => setFocusOpenMotion({ duration })}
            />
          </SettingRow>
          {openMotion.duration > 0 && (
            <SettingRow label={t("settings:betaUi.openDelayLabel")} hint={t("settings:betaUi.openDelayHint")}>
              <Segmented
                value={openMotion.delay}
                options={FOCUS_OPEN_DELAYS.map((n) => ({ value: n as number, label: t("settings:betaUi.ms", { n }) }))}
                onChange={(delay) => setFocusOpenMotion({ delay })}
              />
            </SettingRow>
          )}
        </div>
      )}
    </div>
  );
}
