// IPC contract between the React frontend and the Rust backend.
// Rust DTOs serialize with serde(rename_all = "camelCase") to match these shapes.

export type Provider = "imap" | "gmail" | "microsoft" | "emayler";
export type AuthKind = "password" | "oauth2";
export type SyncState =
  "idle" | "syncing" | "error" | "needs_reauth" | "offline";

export interface Account {
  id: number;
  email: string;
  displayName: string | null;
  provider: Provider;
  authKind: AuthKind;
  syncState: SyncState;
}

export interface Address {
  name: string | null;
  email: string;
}

/** A contact matched by search suggestions, ranked by interaction affinity. */
export interface ContactSuggestion {
  name: string | null;
  email: string;
  interactions: number;
}

/** Which mailbox view the thread list shows. */
export type View =
  | "inbox"
  | "starred"
  | "snoozed"
  | "sent"
  | "drafts"
  | "outbox" // scheduled, sending or failed (#218)
  | "aside" // set aside (#212): out of the inbox, in the tray under it
  | "done" // archive
  | "trash"
  | "spam"
  | "all";

export interface ThreadSummary {
  id: number;
  accountId: number;
  accountEmail: string;
  subject: string;
  snippet: string;
  participants: Address[];
  lastMessageAt: number; // ms epoch
  messageCount: number;
  unreadCount: number;
  isStarred: boolean;
  hasAttachments: boolean;
  snoozedUntil: number | null; // ms epoch
  /** "Remind me if no reply" time on mail sent in this thread (ms epoch). */
  followUpAt?: number | null;
  /** That reminder came due with no reply: the thread is back in the inbox. */
  followUpDue?: boolean;
  /** Which side will send the message queued in this thread; null or absent
   *  when none is queued. */
  sendFrom?: SendFrom | null;
  /** That message's delivery state, as in `MessageDetail`. */
  sendState?: SendState | null;
  /** ids of labels present on any message in the thread */
  labels: number[];
}

export interface Label {
  id: number;
  name: string;
  /** hex swatch, e.g. "#6b7280" */
  color: string;
  /** IMAP keyword atom this label maps to on the server */
  keyword: string;
  position: number;
  /** System auto-category (Marketing/News/Social/Pitch); local-only and restorable. */
  isAuto?: boolean;
}

export type BodyState = "none" | "fetching" | "cached";

export interface AttachmentMeta {
  id: number;
  filename: string | null;
  mimeType: string | null;
  size: number | null;
  isInline: boolean;
}

export interface SheetPreview {
  name: string;
  rows: string[][];
  truncated: boolean;
}

/** Safe preview payload built in Rust (see comail-core/src/preview.rs).
 *  `html` variants are ammonia-sanitized; render them in a sandboxed iframe. */
export type AttachmentPreview =
  | { kind: "image"; dataUri: string }
  | { kind: "pdf"; base64: string }
  | { kind: "html"; html: string }
  | { kind: "sheet"; sheets: SheetPreview[] }
  | { kind: "slides"; slides: { lines: string[] }[] }
  | { kind: "text"; text: string; truncated: boolean }
  | { kind: "unsupported"; reason: string };

/** Delivery state of a queued draft, or "filing" while an accepted message
 *  waits for its private copy to reach the server's Sent mailbox.
 *  "not_sent": it waited for the server and never got there before this
 *  computer disconnected; nothing sends or retries it.
 *  "may_still_send": the server was told to send it, but its answer was lost
 *  before this computer disconnected or stopped waiting for a move. The server
 *  may send it later or have sent it already. */
export type SendState =
  | "queued" | "sending" | "failed" | "unconfirmed" | "accepted" | "filing" | "not_sent" | "may_still_send";

export interface MessageDetail {
  /** null for legacy mail until its original headers are recovered. */
  replyTo: Address[] | null;
  id: number;
  threadId: number;
  accountId: number;
  from: Address;
  to: Address[];
  cc: Address[];
  subject: string;
  date: number; // ms epoch
  isRead: boolean;
  isStarred: boolean;
  isDraft: boolean;
  isOutgoing: boolean;
  snippet: string;
  bodyState: BodyState;
  textBody: string | null;
  htmlBody: string | null; // sanitized in Rust; safe to render in sandboxed iframe
  /** Local-only note appended by an AI automation. */
  automationNote: string | null;
  attachments: AttachmentMeta[];
  /** raw List-Unsubscribe header value, e.g. `"<https://x/unsub>, <mailto:u@x>"` */
  listUnsubscribe: string | null;
  /** raw List-Unsubscribe-Post header; "List-Unsubscribe=One-Click" marks the
   *  HTTPS URI in `listUnsubscribe` as an RFC 8058 one-click endpoint. */
  listUnsubscribePost: string | null;
  /** Email from the Sender: header; shown as "via <domain>" when it differs from `from`. */
  via: string | null;
  sendState?: SendState | null;
  /** The last delivery error when `sendState` is "failed". */
  sendError?: string | null;
  /** When a queued draft is due to go out (ms epoch); scheduled sends show it. */
  sendAt?: number | null;
  /** Which side will send a queued draft; null or absent when nothing is queued.
   *  Stays "server" on a draft the server had accepted before this computer
   *  disconnected (`sendState` is then "unconfirmed"): the server still sends
   *  it, so sending it from here too would deliver it twice. */
  sendFrom?: SendFrom | null;
  /** One-time verification code found in received mail, if any. */
  verificationCode?: string | null;
  /** Null or absent: the message wasn't tracked. */
  opens?: Opens | null;
}

/** How often a sent message's image was loaded. It says neither who opened the
 *  message nor that anyone read it. */
export interface Opens {
  /** ms epoch; both null while nothing was loaded */
  first: number | null;
  last: number | null;
  count: number;
}

export interface OpenTrackingStatus {
  available: boolean;
  /** Where the images are served from. */
  address: string | null;
  /** Why not: this computer sends its own mail, or its server has no public
   *  address for the images. */
  reason: "no_server" | "no_address" | null;
}

export type OpensResult = "works" | "no_address" | "not_reachable" | "wrong_certificate" | "other_answer" | "unknown";

/** Newest one-time code from recently received mail. */
export interface VerificationCode {
  code: string;
  messageId: number;
  threadId: number;
  sender: string;
  subject: string;
  receivedAt: number;
}

export interface ThreadDetail {
  thread: ThreadSummary;
  messages: MessageDetail[];
}

/** What actually happened when unsubscribing - toasts must only claim
 *  "unsubscribed" for outcomes that really completed. */
export type UnsubscribeOutcome =
  | { kind: "oneClick" }
  | { kind: "mailtoSent" }
  | { kind: "needsBrowser"; url: string };

/** One bulk sender (mail carrying List-Unsubscribe) in one account. */
export interface SubscriptionSender {
  accountId: number;
  /** lowercased From address */
  address: string;
  name: string | null;
  /** emails received in the last 30 days */
  monthCount: number;
  latestSubject: string | null;
  latestAt: number;
  /** the newest message, which the unsubscribe acts on */
  latestMessageId: number;
  unsubscribed: UnsubscribeRecord | null;
}

export interface UnsubscribeRecord {
  at: number;
  /** "browser" = handed to the browser, so it may never have been finished */
  method: "oneClick" | "mailto" | "browser";
  /** mail arrived more than 14 days (10 business days) after unsubscribing */
  stillSending: boolean;
}

export interface ThreadPage {
  threads: ThreadSummary[];
  /** Pass back as `cursor` to fetch the next page; null = end. */
  nextCursor: number | null;
}

export type ActionKind =
  | "mark_read"
  | "mark_unread"
  | "star"
  | "unstar"
  | "archive"
  | "unarchive"
  | "trash"
  | "delete_permanently"
  | "spam"
  | "not_spam"
  | "move"
  | "snooze"
  | "unsnooze"
  | "add_label"
  | "remove_label";

export interface PerformActionArgs {
  kind: ActionKind;
  threadIds: number[];
  /** snooze: wakeAt (ms epoch). move: targetFolderId. add/remove_label: labelId. */
  params?: { wakeAt?: number; targetFolderId?: number; labelId?: number };
}

export interface ActionResult {
  actionIds: number[];
}

export type ImapSecurity = "tls" | "starttls";

export interface AddPasswordAccountArgs {
  email: string;
  displayName: string | null;
  username: string;
  password: string;
  imapHost: string;
  imapPort: number;
  smtpHost: string;
  smtpPort: number;
  imapSecurity?: ImapSecurity;
  trustedCertificate?: string | null;
}

export interface ConnectionTestResult {
  ok: boolean;
  error: string | null;
}

export type ComposeMode = "new" | "reply" | "reply_all" | "forward";

/** A file staged on a draft; the backend reads it from disk at dispatch. */
export interface DraftAttachment {
  filePath: string;
  filename: string;
}

export interface SaveDraftArgs {
  draftId: number | null;
  accountId: number;
  to: Address[];
  cc: Address[];
  bcc: Address[];
  subject: string;
  bodyText: string;
  /** rich body; sent as text/html alongside the bodyText fallback */
  bodyHtml?: string | null;
  mode: ComposeMode;
  /** message being replied to / forwarded, for References headers + quoting */
  inReplyToMessageId: number | null;
  attachments: DraftAttachment[];
  /** A send time kept on the draft without scheduling it (#218); Send
   *  schedules it then. Also kept when a scheduled email is reopened. */
  plannedSendAt?: number | null;
  /** Send + done at that time: the conversation is archived too. */
  plannedDone?: boolean;
  /** Notice when this message is opened; null follows the setting, and left
   *  out the draft keeps what it had. */
  trackOpens?: boolean | null;
}

export interface QueueSendArgs {
  draftId: number;
  /** ms epoch; omit for "send now" (goes out after the undo window) */
  sendAt?: number;
  /** "Remind me if no reply" by this time (ms epoch). */
  followUpAt?: number;
}

export interface QueueSendResult {
  actionId: number;
  /** when the message will actually leave, ms epoch */
  dispatchAt: number;
  /** Absent means "device". */
  sendFrom?: SendFrom;
}

/**
 * Which side will send a queued message.
 * - "device": this computer, so it must be on and awake.
 * - "waiting": meant for the server, which hasn't confirmed it has it yet.
 *   Nobody sends it until the server has it.
 * - "server": the server has it and sends it, even with this computer off.
 */
export type SendFrom = "device" | "waiting" | "server";

export interface Snippet {
  id: number;
  name: string;
  /** typed as `;shortcut` in the composer to expand */
  shortcut: string | null;
  subject: string | null;
  bodyText: string;
  usageCount: number;
}

export interface SplitRuleQuery {
  /** Set on a dedicated label tab created in Settings → Labels. */
  labelTabId?: number;
  /** match sender address or domain, e.g. "@github.com" or "boss@co.com" */
  senders?: string[];
  /** never match these sender addresses/domains, even when everything else hits */
  excludeSenders?: string[];
  /** match a recipient (To or Cc) address or domain */
  recipients?: string[];
  /** substring match on subject */
  subjectContains?: string[];
  /** match threads carrying any of these user label ids (e.g. an AI-applied "INVOICE") */
  labels?: number[];
  /** automated mail: has List-Id / List-Unsubscribe / Precedence: bulk */
  isAutomated?: boolean;
  /** match threads that have (true) or lack (false) an attachment */
  hasAttachment?: boolean;
}

/** How a text condition compares (case-insensitive; subjects are also accent-folded). */
export type TextOp = "contains" | "equals" | "startsWith" | "endsWith";

/** Typed split-rule condition tree (mirrors Rust `RuleCondition`). A tree only
 *  matches when some leaf sits under an even number of `not`s. */
export type RuleCondition =
  | { kind: "all"; of: RuleCondition[] }
  | { kind: "any"; of: RuleCondition[] }
  | { kind: "not"; cond: RuleCondition }
  | { kind: "sender"; op: TextOp; value: string }
  | { kind: "recipient"; op: TextOp; value: string }
  | { kind: "subject"; op: TextOp; value: string }
  | { kind: "label"; id: number }
  | { kind: "isAutomated"; value: boolean }
  | { kind: "hasAttachment"; value: boolean };

/** Route key: "important" | "other" | "pending" | "label:<id>" | "split:<id>". */
export type RouteKey = string;

export interface SplitRule {
  id: number;
  name: string;
  position: number;
  /** Legacy flat query; evaluated only when `condition` is unset. */
  query: SplitRuleQuery;
  /** Typed condition tree; replaces `query` when present. */
  condition?: RuleCondition | null;
  /** Where matching mail is routed: undefined/null = the rule is its own tab;
   *  otherwise a route key "important" | "other" | "label:<id>". */
  target?: RouteKey | null;
  /** Optional AI check (decision model, else chat model). With no condition
   *  the check alone decides; with no AI available it never matches. */
  ai?: AiCheck | null;
  /** Badge every conversation in the tab instead of only the unread ones, so a
   *  split that has been fully read still shows its size. Defaults to false. */
  countAll?: boolean;
  color?: string | null;
}

/** A yes/no question answered by the decision model (or chat fallback). */
export interface AiCheck {
  instruction: string;
  /** Overrides Settings.decisionMinConfidence for this check. */
  minConfidence?: number | null;
}

export interface LeafTrace {
  condition: RuleCondition;
  passed: boolean;
}

export interface RuleTrace {
  splitId: number;
  name: string;
  matched: boolean;
  /** false when the rule has no positive criterion and can never match */
  matchable: boolean;
  leaves: LeafTrace[];
  /** The condition passed through to this rule's AI check (verdict decided async). */
  aiCheck: boolean;
}

export interface Decision {
  route: RouteKey | null;
  matchedSplit: number | null;
  rules: RuleTrace[];
  /** A split's AI check applies; the thread waits for the async pass. */
  needsAi: boolean;
}

export interface RouteExplanation {
  /** threads.routed_tab as stored (rule, AI, or heuristic outcome) */
  current: RouteKey | null;
  decision: Decision;
}

export interface ConditionPreview {
  /** matches among the `scanned` most recent threads */
  total: number;
  scanned: number;
  samples: { id: number; subject: string; fromAddr: string; lastMessageAt: number }[];
}

export interface FolderInfo {
  id: number;
  accountId: number;
  /** Raw wire name (modified UTF-7); never shown, identifies the folder on the server. */
  imapName: string;
  /** Human-readable name decoded from `imapName` ("&BBAEQARFBDgEMg-" -> "Архив"). */
  displayName: string;
  /** IMAP hierarchy delimiter (e.g. "/" or "."), for nesting user folders. */
  delimiter: string | null;
  role: string | null;
}

export interface SyncStatus {
  accountId: number;
  state: SyncState;
  /** Foreground Inbox readiness. This alone controls the top-bar spinner. */
  foregroundPhase: "idle" | "inbox";
  /** Lower-priority historical work that continues after the Inbox is usable. */
  background: SyncBackgroundProgress | null;
}

export type SyncBackgroundPhase =
  "headers" | "content" | "indexing" | "retrying";

export interface SyncBackgroundProgress {
  phase: SyncBackgroundPhase;
  done: number;
  total: number;
  failed: number;
}

/** Exact unread badge counts; map keys are stringified split/label ids. */
export interface UnreadCounts {
  inbox: number;
  important: number;
  other: number;
  splits: Record<string, number>;
  labels: Record<string, number>;
  /** "starred" | "snoozed" | "spam" | "drafts" (drafts counts all drafts) */
  views: Record<string, number>;
}

/** Every conversation each inbox tab holds, read or not ("all" tab counts). */
export interface TabTotals {
  /** Every conversation in the inbox (not snoozed), whichever tab holds it. */
  inbox: number;
  important: number;
  other: number;
  splits: Record<string, number>;
  labels: Record<string, number>;
}

/** A named, rich-HTML signature belonging to one account. */
export interface Signature {
  id: string;
  accountId: number;
  name: string;
  /** Rich body (same HTML the composer emits). */
  html: string;
}

/** Per-account default signature choice: one for new mail, one for reply/forward.
 *  null/undefined means "no signature". */
export interface SignatureDefaults {
  newId?: string | null;
  replyId?: string | null;
}

/** AI model tier a scenario routes to. */
export type AiTier = "instant" | "cheap" | "intelligent";
export type TranslateEngine = "llm" | "on_device";

/** A translated email body (`ai_translate`). */
export interface AiTranslation {
  text: string;
  /** Detected or given source language (BCP-47), null when unknown. */
  source: string | null;
  /** "on_device" for Apple's translator, otherwise the model id. */
  engine: string;
}

export interface DetectedLanguage {
  code: string;
  /** 0-1 */
  confidence: number;
}

export type AiAutomationActionKind =
  | "route_to"
  | "add_label"
  | "remove_label"
  | "mark_read"
  | "star"
  | "archive"
  | "trash"
  | "subject_prefix"
  | "body_note"
  | "webhook";

/** A deterministic action executed only after the AI matches its parent rule.
 * `value` is a route key, label id, annotation text, or webhook URL depending
 * on `kind`. */
export interface AiAutomationAction {
  kind: AiAutomationActionKind;
  value: string;
}

export interface AiAutomationRule {
  id: string;
  name: string;
  /** Original natural-language request entered by the user. */
  sourcePrompt: string;
  instruction: string;
  enabled: boolean;
  actions: AiAutomationAction[];
  /** Deterministic condition (the rule decision API). With an empty
   *  `instruction` no model is used; with both, both must hold. */
  condition?: RuleCondition | null;
  /** Overrides Settings.decisionMinConfidence for the AI check. */
  minConfidence?: number | null;
  /** The AI check reads the email's text (up to 4,000 characters) instead of
   *  only its sender, subject and preview. New mail then waits for its body
   *  to download, and the check costs more tokens. */
  readBody?: boolean;
}

/** What a webhook answered to a test POST from the rule editor. */
export interface WebhookTestResult {
  /** The receiver answered 2xx. */
  ok: boolean;
  /** HTTP status, or null when no answer came. */
  status: number | null;
  latencyMs: number;
  /** Why no answer came. */
  failure: "timeout" | "connect" | "network" | null;
  /** The transport error, without the URL. */
  detail: string | null;
  /** An Authorization: Bearer token went with the request. */
  sentToken: boolean;
}

/** One decision model endpoint in the provider chain. */
export interface DecisionEndpoint {
  provider: Exclude<DecisionProvider, "off">;
  /** "" uses the provider default. */
  model: string;
  /** Endpoint for "custom". */
  baseUrl: string;
  /** Wire format for "custom". */
  format: "openrouter" | "openai" | "";
}

export interface AiAutomationPlan {
  supported: boolean;
  name: string;
  instruction: string;
  actions: AiAutomationAction[];
  summary: string;
  issues: string[];
}

export type AccountMarker = "label" | "ring" | "stripe";

export interface Settings {
  theme: "snow" | "carbon" | "system";
  /** Accent color preset key (see lib/accent.ts). */
  accentColor: string;
  /** Interface font: "" = system, otherwise a Google Fonts family name. */
  fontFamily: string;
  /** Page zoom as a percentage. */
  zoomPercent: number;
  /** Use brighter text when the active theme is dark. */
  higherDarkContrast: boolean;
  /** UI language: "system" follows the OS locale, otherwise a code like "en". */
  language: string;
  /** First day shown in calendar week and month views. */
  calendarWeekStart: "sunday" | "monday";
  /** Inbox UI: classic dense line, or tall avatar rows + bundles. */
  inboxUi: "classic" | "avatar";
  /** Avatar inbox UI: load sender photos from Gravatar (initials fallback). */
  showSenderPhotos: boolean;
  /** Avatar inbox UI: other tabs as bundle rows at the top of Important. */
  showBundles: boolean;
  /** Number beside inbox tabs and bundle rows: unread conversations, every
   *  conversation the tab holds (hidden on the open tab), or none. */
  tabCounts: "unread" | "all" | "off";
  /** Avatar inbox UI: bundles sit among Important mail by their newest message
   *  and open in place; the tab bar is hidden on Important. */
  inlineBundles: boolean;
  /** Bundles on top: hide the tab bar on Important (#209). */
  hideTabsWithBundles: boolean;
  /** Inbox tabs hidden while they hold no mail (#211), by route key
   *  ("s3" for a split, "l7" for a label tab, "other"). */
  hideEmptyTabs: string[];
  undoSendSeconds: number;
  /** Sent messages carry an image that tells when they are opened. */
  openTracking: boolean;
  loadRemoteImages: boolean;
  aiBaseUrl: string;
  /** OpenRouter only: route chat and decision requests to zero-data-retention
   *  providers that don't collect prompts. */
  aiZeroRetention: boolean;
  aiModel: string;
  /** Per-tier model ids (shared base URL + key). Empty falls back to `aiModel`. */
  aiModelInstant: string;
  aiModelCheap: string;
  aiModelIntelligent: string;
  /** Which tier each AI scenario uses. */
  aiTierAsk: AiTier;
  aiTierDraft: AiTier;
  aiTierSummarize: AiTier;
  aiTierVoice: AiTier;
  /** OAuth app registrations; env vars (COMAIL_GOOGLE_CLIENT_ID…) override. */
  googleClientId: string;
  googleClientSecret: string;
  zoomClientId: string;
  msClientId: string;
  /** Only for Web-type Entra registrations; leave empty for desktop apps. */
  msClientSecret: string;
  /** Desktop notification on new mail. */
  notificationsEnabled: boolean;
  /** Which incoming mail raises a desktop notification: "important" (mail that
   * lands in the Important tab, the default), "all" (every incoming message), or
   * "tabs" (only the tabs listed in `notificationTabs`). */
  notificationScope: "important" | "all" | "tabs";
  /** Route keys whose mail notifies when `notificationScope` is "tabs":
   * "important", "other", "split:<id>", or "label:<id>". */
  notificationTabs: string[];
  /** Play a sound when new mail arrives. */
  soundEnabled: boolean;
  /** Play a sound when sending. */
  sendSoundEnabled: boolean;
  /** Show the opening of the body in new-mail notifications (never for spam). */
  notificationBodyExcerpt: boolean;
  /** Copy verification codes from new mail to the clipboard. */
  copyVerificationCodes: boolean;
  /** After archiving from a conversation, open the next thread (vs. back to list). */
  autoAdvance: boolean;
  /** Archiving or trashing a thread also marks its unread mail read. */
  archiveMarksRead: boolean;
  /** After sending a reply, leave the conversation (next one or the list, per autoAdvance). */
  leaveAfterReply: boolean;
  /** After selecting a thread with `x`, advance the cursor to the next row. Off
   *  toggles in place (Gmail-style), leaving the cursor put. */
  selectAdvance: boolean;
  /** Opening a conversation expands every message (not just unread + latest). */
  expandAllMessages: boolean;
  /** Open new messages and replies in their own window. */
  composeInWindow: boolean;
  /** Action shortcuts act on the row under the mouse when nothing is selected. */
  hoverActions: boolean;
  /** Esc on another inbox tab returns to Important. */
  escToPrimaryTab: boolean;
  /** Press and drag across list rows to select them. */
  dragSelect: boolean;
  /** After unsubscribing, offer to archive the sender's older inbox mail. */
  unsubscribeArchiveOffer: boolean;
  /** Automatic Marketing/News/Social/Pitch categorization at sync time. */
  autoLabelsEnabled: boolean;
  showGmailLabelTabs: boolean;
  /** Sort mail that no rule catches into a category with the AI classifier. */
  aiCategorize: boolean;
  /** Natural-language description of the categories for the AI classifier. */
  aiCategoryPrompt: string;
  /** Compound AI-triggered workflows. The AI matches rules; configured actions
   * are executed deterministically by the app. */
  aiAutomationRules: AiAutomationRule[];
  /** Decision model for categories and rule questions; falls back to the
   *  chat classifier, then the heuristic. */
  decisionProvider: DecisionProvider;
  /** Endpoint for the "custom" provider. */
  decisionBaseUrl: string;
  /** Wire format for the "custom" provider. */
  decisionFormat: "openrouter" | "openai";
  /** Model id; "" uses the provider default. */
  decisionModel: string;
  /** Answers less certain than this (0..1) count as "no". */
  decisionMinConfidence: number;
  /** Backup decision providers, tried in order when the primary fails. */
  decisionBackups: DecisionEndpoint[];
  /** Where decision models are used; off = that feature asks the chat model. */
  decisionUseCategories: boolean;
  decisionUseRules: boolean;
  decisionUseSplits: boolean;
  /** When decision models fail or none is set, ask the chat model (API,
   *  local, or Apple on-device). */
  decisionChatFallback: boolean;
  /** Guidance per AI category, keyed by the category label's keyword. */
  aiCategoryDescriptions: Record<string, string>;
  /** Serve the local MCP endpoint so AI clients can use the mailbox. */
  mcpEnabled: boolean;
  /** Loopback port for the MCP endpoint (default 47823). */
  mcpPort: number;
  /** MCP clients may create, edit and delete drafts (never sends). */
  mcpAllowDrafts: boolean;
  /** MCP clients may send drafts (still subject to the undo-send delay). */
  mcpAllowSend: boolean;
  /** MCP clients may archive, trash, label, move and flag threads. */
  mcpAllowActions: boolean;
  /** MCP clients may irreversibly delete messages already in Trash (also needs mcpAllowActions). */
  mcpAllowPermanentDelete: boolean;
  /** MCP clients may change settings, labels, inbox tabs, snippets and automation rules. */
  mcpAllowSettings: boolean;
  /** MCP clients may create, edit, delete and answer calendar events. */
  mcpAllowCalendar: boolean;
  /** The user's own rules, appended to what MCP clients are told about comail. */
  mcpInstructions: string;
  /** Model tier the AI classifier uses. */
  aiTierCategorize: AiTier;
  /** How mail is translated: the AI model (default), or Apple's on-device
   *  translator with the AI model for pairs that aren't downloaded. */
  translateEngine: TranslateEngine;
  /** Model tier translation uses on the AI model. */
  aiTierTranslate: AiTier;
  /** Language mail is translated into (BCP-47); "" follows the app language. */
  translateTarget: string;
  /** Offer "Translate" on mail written in another language. */
  translateOffer: boolean;
  /** Languages never offered for translation (base codes, e.g. "vi"). */
  translateNever: string[];
  /** Group the thread list under date headers (Today / Yesterday / …). */
  groupByDate: boolean;
  /** When true, compose "To" autocomplete suggests contacts from every account;
   * off (default) scopes suggestions to the account you're sending from. */
  contactSuggestAllAccounts: boolean;
  /** Show the unread count on the app icon (macOS Dock badge). */
  dockBadgeEnabled: boolean;
  /** Which count the badge shows: "inbox" (all unread) | "important". */
  dockBadgeSource: "inbox" | "important";
  /** Show the unread count on the tray icon (drawn on Windows and Linux) and
   *  in its tooltip. Counts what `dockBadgeSource` picks. */
  trayBadgeEnabled: boolean;
  /** Legacy plain-text signature map; superseded by signatureList/Defaults and
   *  folded in by the backend on read. Kept for type/serde compatibility. */
  signatures: Record<string, string>;
  /** Rich signatures across all accounts (an account may own several). */
  signatureList: Signature[];
  /** Which signature each account defaults to, keyed by stringified account id. */
  signatureDefaults: Record<string, SignatureDefaults>;
  /** Per-account theme override, keyed by stringified account id. Missing = global theme. */
  accountThemes: Record<string, "snow" | "carbon" | "system">;
  /** Show which account each unified-inbox row belongs to (dot + short name). */
  showAccountBadges: boolean;
  /** How the BETA list marks a row's account: dot and short name, a ring
   *  around the sender's picture, or a bar on the row's left edge. */
  accountMarker: AccountMarker;
  /** Region format for dates and times, like "de-DE"; "" follows the
   *  interface language (#217). */
  dateRegion: string;
  /** The clock: the region's own, or forced 12- or 24-hour. */
  hourCycle: "auto" | "h12" | "h23";
  /** When comail starts at sign-in, keep the window hidden in the tray (the
   *  Dock on macOS). Starting at sign-in itself is an OS login item. */
  startMinimized: boolean;
  showMessagePreviews: boolean;
  /** Per-account marker color (hex), keyed by stringified account id. Missing =
   * a stable hue derived from the address. */
  accountColors: Record<string, string>;
  /** Short name shown on inbox rows, keyed by stringified account id. Missing =
   * display name, else the address local part. */
  accountShortNames: Record<string, string>;
  /** Semantic-search backend: "local" runs a small on-device model, "off" is keyword-only. */
  embeddingBackend: "local" | "off";
  /** Registry key of the local embedding model. */
  embeddingModel: string;
  /** Suggest AI quick replies when a reply composer opens (sends the thread). */
  aiQuickReplies: boolean;
  /** When true, AI drafts are written in the user's learned voice. */
  voiceDrafting: boolean;
  /** Distilled writing-style profile learned from sent mail. */
  voiceProfile: string;
  /** When the voice profile was last learned (ms epoch; 0 = never). */
  voiceLearnedAt: number;
  /** Minutes before a meeting to fire a desktop reminder; 0 disables. */
  meetingNotifyLeadMinutes: number;
  /** Rebound keyboard shortcuts: command id -> its full key list in registry
   *  form ("e", "shift+e", "mod+enter", "g i"); [] = unbound. Commands without
   *  an entry keep their default keys. */
  keyboardShortcuts: Record<string, string[]>;
}

export interface AiUsageDay {
  date: string;
  totalTokens: number;
  requests: number;
}

export interface AiUsageStats {
  totalTokens: number;
  totalRequests: number;
  todayTokens: number;
  yesterdayTokens: number;
  last7DaysTokens: number;
  last30DaysTokens: number;
  days: AiUsageDay[];
}

export interface EmailActivityDay {
  date: string;
  sent: number;
  received: number;
}

export interface EmailStats {
  totalSent: number;
  totalReceived: number;
  todaySent: number;
  todayReceived: number;
  last7DaysSent: number;
  last7DaysReceived: number;
  last30DaysSent: number;
  last30DaysReceived: number;
  days: EmailActivityDay[];
}

export interface CalendarEvent {
  id: number;
  accountId: number;
  messageId: number | null;
  summary: string | null;
  location: string | null;
  organizer: string | null;
  description: string | null;
  attendees: EventAttendee[];
  joinUrl: string | null;
  /** Our response to the invite: ACCEPTED | TENTATIVE | DECLINED. */
  rsvpStatus: string | null;
  /** Created in Comail (vs. parsed from an incoming invite). */
  isLocal: boolean;
  /** CalDAV collection this event syncs with; null = local-only. */
  calendarId: number | null;
  /** Raw RRULE when the event repeats. */
  rrule: string | null;
  /** Original dates when this row represents one occurrence of a series. */
  seriesStartsAt?: number | null;
  seriesEndsAt?: number | null;
  startsAt: number;
  endsAt: number | null;
  allDay: boolean;
  status: string | null;
  method: string | null;
  /** The service hosting its online meeting, when we know it. */
  meetingProvider?: MeetingProvider | null;
  /** Its link hasn't arrived yet, from Outlook or this computer's server. */
  meetingPending?: boolean;
  /** Set on a just-saved event that Outlook or Zoom didn't fully take. */
  syncError?: string | null;
}

export type MeetingProvider = "teams" | "zoom";

/** A change to an event or its meeting that the provider keeps refusing. It is
 *  tried again by itself until the provider takes it. */
export interface StuckChange {
  id: string;
  service: "zoom" | "calendar";
  change: "update" | "delete";
  title: string | null;
  error: string;
  /** ms epoch */
  since: number;
}

export interface ZoomStatus {
  /** The official app is available for a one-click connection. */
  builtIn: boolean;
  /** Some Zoom app is set up: the person's own, or the official one. */
  configured: boolean;
  connected: boolean;
  /** The one address the Zoom app must allow. */
  redirectUri: string;
}

/** A discovered CalDAV calendar collection. */
export interface Calendar {
  id: number;
  accountId: number;
  url: string;
  displayName: string | null;
  color: string | null;
  readOnly: boolean;
  enabled: boolean;
  isDefault: boolean;
  lastSyncedAt: number | null;
}

/** A discovered CardDAV address book (read-only contact sync). */
export interface AddressBook {
  id: number;
  accountId: number;
  url: string;
  displayName: string | null;
  enabled: boolean;
  /** Cards in it that carry at least one email address. */
  cardCount: number;
  lastSyncedAt: number | null;
}

/** A mail account's CardDAV connection with its address books. */
export interface ContactServer {
  accountId: number;
  baseUrl: string;
  username: string | null;
  /** Last sync cycle's error ("needs_reauth" when the login was rejected);
   *  null when it succeeded. */
  lastError: string | null;
  /** End of the last sync cycle that finished without errors. */
  lastSyncedAt: number | null;
  addressBooks: AddressBook[];
}

/** A generic CalDAV login a CardDAV connection on the same server can reuse.
 *  Never carries the password. */
export interface CalendarLogin {
  accountId: number;
  username: string;
  /** Origin of the configured calendar server. */
  origin: string;
}

export interface CardEmail {
  email: string;
  /** TYPE or label: "work", "home", "cell"…; comma-joined when several. */
  kind: string | null;
}

export interface CardPhone {
  number: string;
  kind: string | null;
}

/** Address-book details for one email address (contact pane). */
export interface ContactCard {
  name: string | null;
  nickname: string | null;
  org: string | null;
  title: string | null;
  emails: CardEmail[];
  phones: CardPhone[];
  addressBook: string | null;
}

export interface EventAttendee {
  email: string;
  name: string | null;
  /** NEEDS-ACTION | ACCEPTED | TENTATIVE | DECLINED */
  partstat: string | null;
}

export interface CreateEventArgs {
  accountId: number;
  /** Target calendar collection; null/omitted = account's default (or local-only). */
  calendarId?: number | null;
  summary: string;
  description?: string | null;
  location?: string | null;
  joinUrl?: string | null;
  startsAt: number;
  endsAt: number;
  allDay?: boolean;
  /** Invites are emailed (ICS METHOD:REQUEST) to every attendee. */
  attendees?: Address[];
  /** Create an online meeting with the event. On an update, "none" removes a
   *  Zoom meeting and leaving it out keeps what the event has. */
  onlineMeeting?: MeetingProvider | "none" | null;
}

export type RsvpResponse = "accepted" | "tentative" | "declined";

export type CalendarEditSnapshot = Pick<CalendarEvent,
  "summary" | "description" | "location" | "joinUrl" | "startsAt" | "endsAt" | "allDay" | "attendees"
>;
export interface UpdateEventArgs extends CreateEventArgs {
  expected?: CalendarEditSnapshot;
  eventId: number;
  /** Email an updated REQUEST ICS to attendees (default true). */
  notify?: boolean;
}

/** Tone and length the reply drafter asks `ai_draft` for. */
export type ReplyTone = "friendly" | "concise" | "formal";
export type ReplyLength = "short" | "medium" | "long";

export interface AiStatus {
  configured: boolean;
  model: string;
  baseUrl: string;
  /** Apple Intelligence (on-device model) availability on this Mac. */
  appleIntelligence: AppleIntelligenceAvailability;
  /** A decision provider is selected and has a key. */
  decisionConfigured: boolean;
  /** Decision model in use ("" when off). */
  decisionModel: string;
}

/** Decision model backend: TypeSafe Jev & co. on OpenRouter, OpenAI's
 *  Decisions API, or any endpoint speaking one of those two formats. */
export type DecisionProvider = "off" | "openrouter" | "openai" | "custom";

export interface DecisionTestResult {
  provider: string;
  model: string;
  ok: boolean;
  latencyMs: number;
  /** Probability the sample invoice was judged an invoice. */
  probability: number;
  /** Why it failed ("" when ok). */
  error: string;
}

export type AppleIntelligenceAvailability =
  | "available"
  | "deviceNotEligible"
  | "notEnabled"
  | "modelNotReady"
  | "osTooOld"
  | "unsupported";

/** Structured action parsed by AI from a natural-language palette query. */
/** One answered clarification round of `ai_search_filter`. */
export interface AiFilterTurn {
  question: string;
  answer: string;
}

export type AiSearchFilter =
  | { kind: "query"; query: string }
  | { kind: "ask"; question: string; options: { label: string; value: string }[] };

export interface AiIntent {
  /** "create_event" | "compose" | "search" | "go_to" | "none" */
  kind: string;
  summary: string | null;
  location: string | null;
  startsAt: number | null;
  endsAt: number | null;
  allDay: boolean | null;
  to: string[] | null;
  subject: string | null;
  body: string | null;
  query: string | null;
  view: string | null;
}

/** One chronological beat of a thread, for the AI summary timeline. */
export interface TimelineEntry {
  /** Who acted - a person's name, or "You" for the account owner. */
  actor: string;
  /** A terse, past-tense description of what they did. */
  event: string;
}

/** A concrete dated item found in a thread that the user may want to review
 * and add to their calendar. Dates are ISO-8601 strings from the model. */
export interface AiCalendarSuggestion {
  title: string;
  start: string;
  end: string | null;
  allDay: boolean;
  location: string | null;
  description: string | null;
}

/** A follow-up the AI proposes for a finished draft (from `ai_draft_actions`),
 * discriminated by `kind`. Narrow with `switch (action.kind)`. */
export type AiDraftAction = { kind: "create_event" } & AiCalendarSuggestion;

/** Structured, sidebar-ready AI read of a whole thread (from `ai_summarize`). */
export interface AiThreadSummary {
  timeline: TimelineEntry[];
  keyPoints: string[];
  /** The single next thing to do, or null if nothing is owed. */
  nextAction: string | null;
  /** A ready-to-send draft reply, or null if no reply is warranted. */
  proposedReply: string | null;
  /** Optional event/deadline suggestion; the user must review it before saving. */
  calendarSuggestion: AiCalendarSuggestion | null;
}

export interface SearchArgs {
  query: string;
  /** Scope results to one account; null/omitted searches all accounts. */
  accountId?: number | null;
  limit?: number;
}

/** An operator the search parser understood (comail-core/src/search/mod.rs).
 *  `start`/`end` are the operator's span in the query (JS string indices). */
export interface SearchChip {
  kind:
    | "from"
    | "to"
    | "label"
    | "in"
    | "is"
    | "has"
    | "subject"
    | "body"
    | "exclude"
    | "after"
    | "before"
    | "between"
    | "last"
    | "older_than"
    | "sort";
  value: string;
  start: number;
  end: number;
}

/** A query token the parser could not use, with the closest valid spelling. */
export interface SearchWarning {
  kind: "unknown_operator" | "bad_value" | "unknown_label";
  token: string;
  suggestion: string | null;
  start: number;
  end: number;
}

/** What a query will do - drives the chips + sentence under the search box. */
export interface SearchExplain {
  chips: SearchChip[];
  warnings: SearchWarning[];
  /** Free-text words and phrases every result must contain. */
  terms: string[];
  afterMs: number | null;
  beforeMs: number | null;
  sort: "relevance" | "newest" | "oldest";
}

/** Why a thread matched: all terms in the subject / sender, all in the mail,
 *  only some terms, meaning only (semantic), or an operator-only query. */
export type MatchReason = "subject" | "sender" | "content" | "partial" | "similar" | "filter";

export interface SearchHit {
  threadId: number;
  /** 1 = exact subject/sender match … 5 = similar meaning only. */
  tier: number;
  reason: MatchReason;
}

export interface SearchResults {
  threads: ThreadSummary[];
  /** Index-aligned with `threads`. */
  hits: SearchHit[];
  explain: SearchExplain;
}

export interface EmbeddingStatus {
  /** Whether the local embedding backend is enabled. */
  enabled: boolean;
  /** Active model registry key. */
  model: string;
  /** Messages with a cached body (embedding candidates). */
  total: number;
  /** Messages embedded for the active model. */
  embedded: number;
  /** Messages queued for embedding. */
  pending: number;
  /** Whether the model is loaded and the index is serving. */
  ready: boolean;
  /** Whether the active model's files are on this computer. When not, first
   *  use downloads them. */
  modelOnDisk: boolean;
  /** Whether the model is being downloaded right now. */
  downloading: boolean;
  /** Bytes received so far while `downloading`. */
  downloadBytes: number;
  /** Expected download size in bytes; 0 while unknown. */
  downloadTotal: number;
}

export interface AskCitation {
  messageId: number;
  threadId: number;
  subject: string;
  from: string;
  date: number;
  snippet: string;
}

// ---------- Assistant chat ----------

export interface AssistantChat {
  id: string;
  title: string;
  accountId: number | null;
  createdAt: number;
  updatedAt: number;
}

export type AssistantStepStatus = "running" | "done" | "error" | "waiting" | "rejected" | "stopped";
export type AssistantTurnStatus = "working" | "waiting" | "done" | "stopped" | "error";

export interface PreviewThread {
  subject: string;
  from: string;
}

/** What an action will do, shown on its approval card. */
export type ApprovalPreview =
  | { kind: "draft"; to: string[]; cc: string[]; subject: string; body: string; replyTo: string | null; draftId: number | null }
  | { kind: "send"; to: string[]; cc: string[]; subject: string; body: string; undoSeconds: number }
  | { kind: "threads"; action: string; target: string | null; until: string | null; threads: PreviewThread[] }
  | { kind: "event"; title: string; start: string; end: string; location: string | null; attendees: string[] }
  | { kind: "rsvp"; title: string | null; response: string };

export interface AssistantApproval {
  preview: ApprovalPreview;
  note: string | null;
  /** true approved, false sent back, null still waiting. */
  approved: boolean | null;
}

export interface AssistantStep {
  /** The model's tool call id. */
  id: string;
  tool: string;
  args: Record<string, unknown>;
  status: AssistantStepStatus;
  /** What the step works on: the query searched, the subject read. */
  target: string | null;
  count: number | null;
  output: string | null;
  error: string | null;
  approval: AssistantApproval | null;
  /** A draft the step created or changed. */
  draftId: number | null;
  /** The conversation a reply draft belongs to: Open draft opens it there. */
  threadId?: number | null;
  startedAt: number;
  endedAt: number | null;
}

export interface AssistantTurn {
  id: string;
  chatId: string;
  question: string;
  steps: AssistantStep[];
  /** Markdown citing sources as [n]. */
  answer: string;
  status: AssistantTurnStatus;
  error: string | null;
  model: string;
  startedAt: number;
  /** Time the assistant worked, without waiting for approval. */
  elapsedMs: number;
}

export interface AssistantChatDetail {
  chat: AssistantChat;
  turns: AssistantTurn[];
  /** Every numbered email in the chat: [n] is citations[n - 1]. */
  citations: AskCitation[];
}

export interface AssistantStarted {
  chatId: string;
  turnId: string;
  turn: AssistantTurn;
}

export type AssistantEvent = { chatId: string; turnId: string } & (
  | { kind: "step"; step: AssistantStep }
  | { kind: "token"; delta: string }
  | { kind: "reasoning"; delta: string }
  | { kind: "reset" }
  | { kind: "citations"; citations: AskCitation[] }
  | { kind: "status"; status: AssistantTurnStatus }
  | { kind: "done"; turn: AssistantTurn }
);

// ---------- Events (Rust -> frontend) ----------

export interface SyncProgressEvent {
  accountId: number;
  folder: string;
  phase: "folders" | "headers" | "bodies" | "history" | "idle";
  done: number;
  total: number;
}

/** Authoritative per-account foreground and background synchronization state. */
export type SyncStatusEvent = SyncStatus;

export interface MailNewEvent {
  accountId: number;
  threadIds: number[];
}

export interface MailUpdatedEvent {
  threadIds: number[];
}

export interface ActionStateEvent {
  actionId: number;
  kind?: string;
  state: "pending" | "inflight" | "done" | "failed" | "cancelled" | "paused" | "unconfirmed" | "accepted";
  error: string | null;
  messageKey?: string | null;
}

export interface ThreadWokeEvent {
  threadId: number;
}

export interface NetworkStateEvent {
  online: boolean;
}

export interface AccountStateEvent {
  accountId: number;
  syncState: SyncState;
}

export interface CalendarUpdatedEvent {
  accountId: number;
}

/** CardDAV sync status changed; `changed` = contact data itself changed, so
 *  sender names in thread lists may be stale. */
export interface ContactsUpdatedEvent {
  accountId: number;
  changed: boolean;
}

/** Desktop reminder for an upcoming meeting (per occurrence for recurrences). */
export interface CalendarReminderEvent {
  event: CalendarEvent;
  occurrenceStart: number;
}

/** Minimal shape of an event the incremental CalDAV pull just discovered. */
export interface NewEventInfo {
  summary: string | null;
  startsAt: number;
  allDay: boolean;
}

/** New calendar events arrived via an incremental sync (not initial backfill). */
export interface CalendarNewEvent {
  accountId: number;
  events: NewEventInfo[];
}

/** A local edit lost a CalDAV conflict (server won; edit kept as a copy). */
export interface CalendarConflictEvent {
  eventId: number;
  summary: string | null;
}

/** One raw response chunk for an in-progress structured thread summary. */
export interface AiDraftTokenEvent {
  requestId: string;
  delta: string;
}

export interface AiSummaryTokenEvent {
  threadId: number;
  delta: string;
}

export interface EventMap {
  "sync:status": SyncStatusEvent;
  "sync:progress": SyncProgressEvent;
  "mail:new": MailNewEvent;
  "mail:updated": MailUpdatedEvent;
  "action:state": ActionStateEvent;
  "thread:woke": ThreadWokeEvent;
  "followup:due": ThreadWokeEvent;
  "network:state": NetworkStateEvent;
  "account:state": AccountStateEvent;
  "ai:chat": AssistantEvent;
  "ai:summary:token": AiSummaryTokenEvent;
  "ai:translate:token": AiDraftTokenEvent;
  "ai:draft:token": AiDraftTokenEvent;
  "calendar:updated": CalendarUpdatedEvent;
  "calendar:new": CalendarNewEvent;
  "calendar:reminder": CalendarReminderEvent;
  "calendar:conflict": CalendarConflictEvent;
  /** A change got stuck, or (null) one that was stuck got through. */
  "calendar:stuck": { change: StuckChange | null };
  "contacts:updated": ContactsUpdatedEvent;
  /** Wake the composer to retrieve queued OS mail links. */
  "deeplink:mailto": null;
  /** Siri / Shortcuts "Search Mail"; payload is the query. */
  "intent:search": string;
  /** An AI client called a tool on the local MCP server. */
  "mcp:activity": McpCall;
  /** A pop-out compose window finished (sent, saved or discarded); sent to
   *  the main window so it can refresh and offer Undo Send. */
  "compose:window": ComposeWindowEvent;
  /** The connection to the person's own server changed in any way: the whole
   *  new status, not a difference. */
  "server:status": ServerStatus;
  /** A move to the server advanced, finished, failed or was cancelled. */
  "server:move:progress": ServerMoveProgress;
}

/** A send queued from a composer: what the window that shows the result
 *  needs for its toasts, Undo Send and Send & done. */
export interface QueuedSend {
  result: QueueSendResult;
  draftId: number;
  replyTo?: MessageDetail;
  sendAt?: number;
  instant?: boolean;
  markDone?: boolean;
}

export type ComposeWindowEvent =
  | { kind: "sent"; send: QueuedSend }
  | { kind: "saved" }
  | { kind: "discarded" };

// ---------- The person's own server ----------
//
// All `server_*` commands run on this device (policy DeviceOnly). They reject
// with the usual `{ code, message }`. Codes the interface has words for:
//   insecure_address     plain http to anything but this computer
//   bad_address          not an address or a link we understand
//   unreachable          no answer, or not a Slim Email server
//   untrusted_certificate a certificate no authority vouches for, and no
//                        fingerprint to compare it with
//   certificate_changed  not the certificate that was pinned
//   wrong_login, bad_login, bad_password, too_many_attempts, wrong_code,
//   already_set_up, device_limit, storage_full, protocol_unsupported, busy,
//   internal, signed_out, host_failed
//   other_server         not the server this computer is connected to (another
//                        server id): use a link from the right one, or
//                        disconnect first
//   server_unproven      the known server id with a new certificate, and no
//                        valid proof that it is the same server; nothing was
//                        sent or changed
// Tokens, setup codes and passwords never appear in a reply or an event.

/**
 * - "off": not connected to a server.
 * - "connecting": connected before, trying to reach it now.
 * - "online": reachable and signed in.
 * - "offline": can't be reached; changes wait here and go up later.
 * - "signed_out": the server no longer accepts this device (revoked, or the
 *   password was changed elsewhere).
 * - "certificate_changed": the server showed another certificate than the
 *   pinned one. Nothing is sent to it, and there is no way to accept it: only
 *   disconnecting, or connecting again with a new link.
 * - "other_server": a different server (another server id) answers at the
 *   saved address. Syncing has stopped, nothing was sent, and unsent changes
 *   are kept here. Left by a new link from the right server, or by
 *   disconnecting. The same id and certificate at a new address is no error:
 *   the address is updated and everything stays.
 */
export type ServerConnectionState =
  | "off"
  | "connecting"
  | "online"
  | "offline"
  | "signed_out"
  | "certificate_changed"
  | "other_server";

export interface ServerStatus {
  state: ServerConnectionState;
  /** Origin only, e.g. "https://mail.example.org:8787"; null when "off". */
  url: string | null;
  /** The server's own id. It stays the same when its address changes. */
  serverId: string | null;
  /** Its public key, 64 lowercase hex digits. The server proves with it who it is. */
  serverKey: string | null;
  login: string | null;
  /** SHA-256 of the pinned certificate, lowercase hex without separators;
   *  null when an authority vouches for it or the server is on this computer. */
  fingerprint: string | null;
  /** The certificate seen instead, only with "certificate_changed". */
  seenFingerprint: string | null;
  /** This computer runs that server itself (`server_host_start`). */
  hostedHere: boolean;
  /** This computer's data is on the server, which now does the sending. False
   *  between connecting and a finished move: this computer still sends.
   *  Connecting a computer without mail accounts (a new install) needs no
   *  move: this is true at once. */
  moved: boolean;
  /** Last full exchange with the server (ms epoch). */
  lastSyncAt: number | null;
  /** Changes made here that the server hasn't confirmed yet. */
  waitingChanges: number;
  /** The recovery key exists and nobody confirmed keeping it yet. */
  recoveryKeyPending: boolean;
  /** Folder with the data from before the move, while it is still there. */
  backupPath: string | null;
}

/** What `server_check` found at an address or in a link. No account needed. */
export interface ServerCheck {
  /** Cleaned-up origin to pass on to the next command. */
  url: string;
  /** Fingerprint from the link, already compared with the certificate the
   *  server showed; null for a plain address. */
  fingerprint: string | null;
  /** The server has no owner yet: `server_set_up` comes next. */
  needsSetup: boolean;
  /** What the link holds: a one-time sign-in ("pair", use
   *  `server_connect_link`), a setup code ("setup"), or nothing: an address. */
  link: "pair" | "setup" | null;
  /** The setup code from a "setup" link, to fill in the form. */
  setupCode: string | null;
}

export interface ServerDevice {
  id: string;
  name: string;
  createdAt: number;
  lastSeen: number;
  /** The device this runs on; it disconnects instead of being revoked. */
  current: boolean;
}

/** A one-time sign-in for a phone. */
export interface ServerPairingCode {
  /** `slimemail://pair?server=<url>&code=<code>&fp=<fingerprint>`, drawn as a QR
   *  code and also usable as pasted text. `fp` is left out only when an
   *  authority vouches for the certificate. */
  link: string;
  /** ms epoch */
  expiresAt: number;
}

/** The server program this computer runs itself. */
export interface ServerHostStatus {
  /** False where this build carries no server program. */
  supported: boolean;
  state: "stopped" | "starting" | "running" | "failed";
  /** Why it isn't running, with "failed". */
  error: { code: string; message: string } | null;
  /** Address other devices on the same network use, while running. */
  url: string | null;
  startAtSignIn: boolean;
  /** A server with an owner is already on this computer, running or not, e.g.
   *  from before the app was reinstalled. `server_host_start` then starts and
   *  signs in to that one, and never creates another. */
  existing: boolean;
  /** Commands that install a server on another machine (Linux, NAS, Raspberry
   *  Pi) and print its link. Only tested, published ones; empty until then. */
  installCommands: { method: "docker" | "direct"; command: string }[];
}

/** A scheduled send the move touches. */
export interface ServerMoveSend {
  draftId: number;
  subject: string;
  /** ms epoch */
  sendAt: number;
}

export type ServerMoveKind =
  | "accounts"
  | "settings"
  | "labels"
  | "tabs"
  | "snippets"
  | "rules"
  | "drafts"
  | "scheduled"
  | "snoozed"
  | "followUps";

export interface ServerMovePreview {
  /** Everything that will be moved, including kinds with a count of 0. */
  counts: { kind: ServerMoveKind; count: number }[];
  /** Accounts whose sign-in only works on this computer. They are moved, but
   *  get no new mail until the person signs in again. */
  signInAgain: { accountId: number; email: string; provider: Provider }[];
  /** Scheduled sends due within the next 10 minutes, soonest first. They wait
   *  while the move runs. */
  dueSoon: ServerMoveSend[];
  /** Folder the backup of today's data will be kept in, and its size. */
  backupPath: string;
  backupBytes: number;
}

/**
 * In order: "pausing" (local sending stops), "uploading", "confirming" (the
 * server checks it has everything), "switching" (this computer starts using
 * the server). Then exactly one of:
 * - "done": the server does the sending.
 * - "failed" / "cancelled": nothing changed here or on the server, and local
 *   sending has already resumed when the event arrives. The exception is
 *   "failed" with error "gave_up": the held messages are now plain drafts,
 *   and the server may have sent them.
 */
export type ServerMovePhase =
  | "idle"
  | "pausing"
  | "uploading"
  | "confirming"
  | "switching"
  | "done"
  | "failed"
  | "cancelled";

export interface ServerMoveProgress {
  phase: ServerMovePhase;
  /** Items in "uploading"; 0/0 when a phase has no measure. */
  done: number;
  total: number;
  /** False once switching has begun: `server_move_cancel` is refused then. */
  canCancel: boolean;
  /**
   * With "failed": why. "gave_up" means the person used `server_move_give_up`.
   * "unreachable" while still "switching" means the answer to the final
   * confirmation was lost: nobody knows yet which side owns the scheduled
   * sends in `held`, so neither sends them. It ends by itself when the server
   * answers, and survives a restart.
   */
  error: { code: string; message: string } | null;
  /** Sends on hold in that one case, soonest first; empty otherwise. */
  held: ServerMoveSend[];
  /** With "done": where the old data is kept. */
  backupPath: string | null;
}

// ---------- MCP (AI clients) ----------

export type SettingsTransferKind = "ai" | "all";

export interface SettingsFileInfo {
  kind: SettingsTransferKind;
  encrypted: boolean;
  exportedAt: number;
  appVersion: string;
  /** null until an encrypted file is unlocked */
  settingCount: number | null;
  secretNames: string[] | null;
}

/** How a scheduled data-folder move is carried out at the next launch. */
export type DataMoveMode = "copy" | "use_existing";

export interface DataPendingMove {
  /** Destination folder; null = the default folder. */
  to: string | null;
  mode: DataMoveMode;
  deleteOld: boolean;
}

/** What happened to the data folder at this launch (data_location.rs `Notice`). */
export type DataLocationNotice =
  | { kind: "moved"; from: string; to: string; oldRemoved: boolean; cleanupError: string | null }
  | { kind: "switched_to_existing"; from: string; to: string }
  | { kind: "move_failed"; to: string; error: string }
  | { kind: "unavailable"; configured: string; reason: string }
  | { kind: "pointer_unreadable"; reason: string };

export interface DataLocationReport {
  defaultDir: string;
  /** Folder in use this launch. */
  dataDir: string;
  /** Custom folder the pointer names (may be unavailable this launch). */
  configuredDir: string | null;
  pendingMove: DataPendingMove | null;
  notice: DataLocationNotice | null;
}

export interface DataTargetCheck {
  /** Folder the data would live in (may be `<picked>/comail`). */
  target: string;
  isDefault: boolean;
  mode: DataMoveMode;
}

export interface SettingsImportSummary {
  kind: SettingsTransferKind;
  settingsApplied: number;
  secretsApplied: number;
  /** Interface preferences from an "all" file, for localStorage. */
  local?: Record<string, unknown>;
}

export interface McpStatus {
  running: boolean;
  port: number;
  url: string;
  error: string | null;
  /** Distinct clients that connected since the server started. */
  clientCount: number;
}

export interface McpCall {
  at: number;
  client: string;
  tool: string;
  ok: boolean;
  error: string | null;
}

export type McpInstallMethod = "command" | "deeplink" | "write" | "copy";

export interface McpClientInfo {
  id: string;
  name: string;
  method: McpInstallMethod;
  detected: boolean;
  configPath: string | null;
  snippetLang: "json" | "toml" | "yaml" | "shell" | "text";
}

export interface McpInstallResult {
  ok: boolean;
  message: string;
  path: string | null;
  openUrl: string | null;
}

// ---------- Command signatures ----------

export interface Commands {
  list_accounts(args: Record<string, never>): Promise<Account[]>;
  add_account_password(args: {
    args: AddPasswordAccountArgs;
  }): Promise<Account>;
  test_connection(args: {
    args: AddPasswordAccountArgs;
  }): Promise<ConnectionTestResult>;
  /** Store a new password for a password account, once the mail server accepts
   *  it. Nothing else about the account changes. */
  set_account_password(args: { accountId: number; password: string }): Promise<Account>;
  set_account_display_name(args: { accountId: number; name: string }): Promise<Account>;
  remove_account(args: { accountId: number }): Promise<void>;
  /** `signup` opens the provider's create-account page (Emayler only). */
  start_oauth(args: { provider: Provider; signup?: boolean }): Promise<Account>;
  reauth_account(args: { accountId: number }): Promise<Account>;
  cancel_oauth(args: Record<string, never>): Promise<void>;

  list_threads(args: {
    view: View;
    splitId?: number | null;
    accountId?: number | null;
    labelId?: number | null;
    folderId?: number | null;
    cursor?: number | null;
    limit?: number;
  }): Promise<ThreadPage>;
  get_thread(args: { threadId: number }): Promise<ThreadDetail>;
  prepare_compose_source(args: { messageId: number; forward: boolean }): Promise<MessageDetail>;
  get_body(args: { messageId: number }): Promise<MessageDetail>;
  /** Newest message of the thread that can be unsubscribed from, or null when
   *  the thread really offers none. Recovers the header from the cached raw
   *  message for mail synced before it was fetched. */
  thread_unsubscribe_message(args: {
    threadId: number;
  }): Promise<number | null>;
  /** Unsubscribe from the list this message came from (RFC 8058 one-click
   *  POST, mailto: send, or hand back a URL for the browser). */
  unsubscribe_message(args: { messageId: number }): Promise<UnsubscribeOutcome>;
  /** Unstarred inbox threads in the message's account that hold mail from
   *  its sender, offered for archiving after an unsubscribe. */
  sender_inbox_threads(args: { messageId: number }): Promise<number[]>;
  /** Bulk senders for the Subscriptions page: active ones (mail in the last
   *  90 days) busiest first, then unsubscribed ones, newest first. */
  list_subscriptions(args: { accountId: number | null }): Promise<SubscriptionSender[]>;
  /** Extracts the attachment to disk and returns the file path. */
  get_attachment(args: { attachmentId: number }): Promise<string>;
  open_attachment(args: { attachmentId: number }): Promise<void>;
  /** Saves (downloads) the attachment to a chosen destination path. */
  save_attachment(args: { attachmentId: number; dest: string }): Promise<void>;
  /** Reveals the app's logs folder in the OS file manager. */
  open_logs_dir(args: Record<string, never>): Promise<void>;
  /** The project notice (NOTIFICATION.md on GitHub), or null when there is none. */
  fetch_notice(args: Record<string, never>): Promise<string | null>;
  /** Where the data lives this launch, and any startup move/fallback notice. */
  data_location_status(args: Record<string, never>): Promise<DataLocationReport>;
  /** Bytes of comail data in the folder in use. */
  data_location_usage(args: Record<string, never>): Promise<number>;
  /** Validate a destination folder (null = default) without changing anything. */
  data_location_check(args: { path: string | null }): Promise<DataTargetCheck>;
  /** Schedule a move for the next launch; restart the app to carry it out. */
  data_location_schedule(args: {
    path: string | null;
    deleteOld: boolean;
  }): Promise<DataLocationReport>;
  data_location_cancel(args: Record<string, never>): Promise<DataLocationReport>;
  /** After a fallback, stop pointing at the unavailable custom folder. */
  data_location_forget(args: Record<string, never>): Promise<DataLocationReport>;
  /** Reveals the data folder in use in the OS file manager. */
  open_data_dir(args: Record<string, never>): Promise<void>;
  /** Brings the (possibly tray-hidden) main window forward and focuses it. */
  focus_main_window(args: Record<string, never>): Promise<void>;
  /** Whether to leave the main window hidden instead of revealing it once
   *  the UI is up (closed to the tray, or launched minimized at sign-in). */
  main_window_stays_hidden(args: Record<string, never>): Promise<boolean>;
  /** Whether comail starts when the user signs in (an OS login item). */
  autostart_enabled(args: Record<string, never>): Promise<boolean>;
  /** Turn starting at sign-in on or off; resolves to the resulting state. */
  set_autostart(args: { enabled: boolean }): Promise<boolean>;
  /** Unread count on the tray icon (drawn on Windows and Linux) and in its
   *  tooltip; 0 restores the plain icon. */
  set_tray_unread(args: { count: number; tooltip: string }): Promise<void>;
  /** Converts the attachment to a safe in-app preview payload. */
  preview_attachment(args: {
    attachmentId: number;
  }): Promise<AttachmentPreview>;
  list_folders(args: { accountId?: number | null }): Promise<FolderInfo[]>;
  /** Creates an Archive folder on the server for an account with nowhere to
   *  archive to, named in the UI `language`. Does nothing if it has one. */
  create_archive_folder(args: { accountId: number; language: string }): Promise<void>;

  perform_action(args: { args: PerformActionArgs }): Promise<ActionResult>;
  undo_last(args: Record<string, never>): Promise<{ undone: boolean }>;
  cancel_send(args: { actionId: number }): Promise<{ cancelled: boolean }>;
  send_now(args: { actionId: number }): Promise<{ sent: boolean }>;

  save_draft(args: { args: SaveDraftArgs }): Promise<{ draftId: number }>;
  get_draft(args: { draftId: number }): Promise<SaveDraftArgs>;
  reopen_draft(args: { draftId: number }): Promise<SaveDraftArgs>;
  delete_draft(args: { draftId: number }): Promise<void>;
  queue_send(args: { args: QueueSendArgs }): Promise<QueueSendResult>;
  list_contacts(args: {
    prefix: string;
    accountId?: number;
    limit?: number;
  }): Promise<Address[]>;
  suggest_contacts(args: {
    query: string;
    accountId?: number | null;
    limit?: number;
  }): Promise<ContactSuggestion[]>;
  /** Cancel "remind me if no reply" on a thread. */
  cancel_follow_up(args: { threadId: number }): Promise<void>;
  /** Colleagues' photos from the Microsoft 365 directory: "on", "off" (can be
   *  allowed) or "unavailable". */
  org_photos_status(args: { accountId: number }): Promise<"on" | "off" | "unavailable">;
  allow_org_photos(args: { accountId: number }): Promise<void>;
  /** The account the user last wrote to this address from, if any. */
  last_sending_account(args: { email: string }): Promise<number | null>;

  search(args: { args: SearchArgs }): Promise<SearchResults>;
  /** Parse-only: what `query` will do, for the live explain row. */
  explain_search(args: { query: string }): Promise<SearchExplain>;
  /** Remember a thread opened from search results (local ranking feedback). */
  record_search_open(args: { query: string; threadId: number }): Promise<void>;
  clear_search_history(args: Record<string, never>): Promise<void>;
  /** Fire-and-forget: pre-computes the semantic query embedding while typing. */
  warm_search_embedding(args: { query: string }): Promise<void>;

  list_snippets(args: Record<string, never>): Promise<Snippet[]>;
  save_snippet(args: {
    snippet: Omit<Snippet, "id" | "usageCount"> & { id: number | null };
  }): Promise<Snippet>;
  delete_snippet(args: { snippetId: number }): Promise<void>;
  use_snippet(args: { snippetId: number }): Promise<void>;

  set_split_color(args: { splitId: number; color: string | null }): Promise<void>;
  list_splits(args: Record<string, never>): Promise<SplitRule[]>;
  save_split(args: {
    expected?: SplitRule;
    // `countAll` is required, not optional as on SplitRule: a save rewrites the
    // whole row, so a caller that omits it silently turns the flag back off.
    split: Omit<SplitRule, "id" | "countAll"> & {
      id: number | null;
      countAll: boolean;
    };
  }): Promise<SplitRule>;
  delete_split(args: { splitId: number; expected?: SplitRule }): Promise<void>;
  /** First rule (position order) matching the thread; null when routed by AI/heuristic. */
  find_matching_split(args: { threadId: number }): Promise<SplitRule | null>;
  /** Move threads into an inbox tab by hand (#227); they stay there ahead of
   *  every rule. `tab`: "important" | "other" | "label:<id>" | "split:<id>". */
  move_to_tab(args: { threadIds: number[]; tab: string }): Promise<void>;
  /** Stored tab plus a trace of every split rule tried for the thread. */
  explain_route(args: { threadId: number }): Promise<RouteExplanation>;
  /** Dry-run a draft condition against recent mail. */
  preview_split_condition(args: {
    condition: RuleCondition;
    limit?: number;
  }): Promise<ConditionPreview>;
  /** Persist the shared top-to-bottom order of custom splits and auto-label tabs. */
  reorder_tabs(args: {
    order: { kind: "split" | "label"; id: number }[];
  }): Promise<void>;

  list_labels(args: Record<string, never>): Promise<Label[]>;
  save_label(args: {
    label: Omit<Label, "id" | "keyword"> & { id: number | null };
  }): Promise<Label>;
  delete_label(args: { labelId: number }): Promise<void>;
  /** Recreate missing Marketing, News, Social, and Pitch categories. */
  restore_auto_labels(args: Record<string, never>): Promise<number>;

  sync_now(args: { accountId?: number | null }): Promise<void>;
  get_sync_status(args: Record<string, never>): Promise<SyncStatus[]>;
  /** Exact unread counts for split tabs and sidebar rows. */
  unread_counts(args: { accountId?: number | null }): Promise<UnreadCounts>;
  /** Every conversation each inbox tab holds, read or not. */
  tab_totals(args: { accountId?: number | null }): Promise<TabTotals>;
  /** Re-run auto-label classification over stored mail; returns labeled count. */
  relabel_auto(args: Record<string, never>): Promise<number>;
  /** Re-resolve every thread's tab (rules + AI + heuristic) and run the
   *  automation rules over the inbox ("Run automations"); returns thread count. */
  reroute_all(args: Record<string, never>): Promise<number>;

  get_settings(args: Record<string, never>): Promise<Settings>;
  /** Sender picture as a data URL (Gravatar, BIMI brand logo, or site icon), cached on disk. */
  sender_avatar(args: { email: string }): Promise<string | null>;
  set_settings(args: { settings: Settings }): Promise<void>;
  /** Write a settings file: "ai" (AI section) or "all"; optional keys and password encryption. */
  export_settings(args: {
    kind: SettingsTransferKind;
    includeSecrets: boolean;
    password: string | null;
    path: string;
    /** "all" only: interface preferences kept in localStorage. */
    local?: Record<string, string>;
  }): Promise<void>;
  /** Read a settings file's header (and contents once unlocked) without applying it. */
  inspect_settings_file(args: { path: string; password: string | null }): Promise<SettingsFileInfo>;
  /** Apply a settings file over the current settings (and store its keys when asked). */
  import_settings(args: {
    path: string;
    password: string | null;
    includeSecrets: boolean;
  }): Promise<SettingsImportSummary>;
  /** Open the system print dialog for this window (#203). */
  print_page(args: Record<string, never>): Promise<void>;
  mcp_status(args: Record<string, never>): Promise<McpStatus>;
  mcp_get_token(args: Record<string, never>): Promise<string>;
  mcp_regenerate_token(args: Record<string, never>): Promise<string>;
  mcp_activity(args: Record<string, never>): Promise<McpCall[]>;
  mcp_list_clients(args: Record<string, never>): Promise<McpClientInfo[]>;
  mcp_client_snippet(args: { id: string }): Promise<string>;
  mcp_install_client(args: { id: string }): Promise<McpInstallResult>;

  list_events(args: {
    startMs: number;
    endMs: number;
  }): Promise<CalendarEvent[]>;
  /** Invite events carried by one message (the thread invite card). */
  events_for_message(args: { messageId: number }): Promise<CalendarEvent[]>;
  /** Create a meeting; attendees get an emailed ICS invite. */
  create_event(args: { args: CreateEventArgs }): Promise<CalendarEvent>;
  /** Answer an invite; the organizer gets an emailed ICS reply. */
  rsvp_event(args: {
    args: { eventId: number; response: RsvpResponse };
  }): Promise<CalendarEvent>;
  /** Edit an event we organize; attendees get an updated ICS when notify. */
  update_event(args: { args: UpdateEventArgs }): Promise<CalendarEvent>;
  /** Delete an event; organized events email METHOD:CANCEL when notify. */
  /** Resolves to the reason when the event's Zoom meeting couldn't be deleted. */
  delete_event(args: { eventId: number; notify?: boolean }): Promise<string | null>;
  /**
   * Connect a calendar: "google" runs OAuth re-consent then CalDAV,
   * "microsoft" runs Graph consent (Outlook has no CalDAV), "generic" is a
   * plain CalDAV server with an app password.
   */
  connect_calendar(args: {
    args: {
      accountId: number;
      kind: "google" | "microsoft" | "generic";
      url?: string;
      username?: string;
      password?: string;
    };
  }): Promise<Calendar[]>;
  disconnect_calendar(args: { accountId: number }): Promise<void>;
  list_stuck_changes(args: Record<string, never>): Promise<StuckChange[]>;
  open_tracking_status(args: Record<string, never>): Promise<OpenTrackingStatus>;
  zoom_status(args: Record<string, never>): Promise<ZoomStatus>;
  /** Sign in to Zoom in the browser; cancel_oauth stops waiting. */
  connect_zoom(args: Record<string, never>): Promise<ZoomStatus>;
  disconnect_zoom(args: Record<string, never>): Promise<ZoomStatus>;
  list_calendars(args: { accountId?: number | null }): Promise<Calendar[]>;
  set_calendar_enabled(args: {
    calendarId: number;
    enabled: boolean;
  }): Promise<void>;
  /** User override of the calendar's display color (#RRGGBB); null clears it. */
  set_calendar_color(args: {
    calendarId: number;
    color: string | null;
  }): Promise<void>;
  /** Make this calendar the account's target for newly created events. */
  set_default_calendar(args: { calendarId: number }): Promise<void>;
  calendar_sync_now(args: { accountId?: number | null }): Promise<void>;
  /**
   * Connect a CardDAV server (read-only contact sync) to a mail account.
   * Credentials are typed, or reused from the generic CalDAV login of
   * `reuseCalendarAccountId` on the same server.
   */
  connect_contacts(args: {
    args: {
      accountId: number;
      url: string;
      username?: string;
      password?: string;
      reuseCalendarAccountId?: number | null;
    };
  }): Promise<ContactServer>;
  disconnect_contacts(args: { accountId: number }): Promise<void>;
  list_contact_servers(args: Record<string, never>): Promise<ContactServer[]>;
  /** Excluding drops the book's contacts; including pulls it in full. */
  set_address_book_enabled(args: {
    addressBookId: number;
    enabled: boolean;
  }): Promise<void>;
  contacts_sync_now(args: { accountId?: number | null }): Promise<void>;
  /** Address-book card for an email address; null when none holds it. */
  get_contact_card(args: { email: string }): Promise<ContactCard | null>;
  list_calendar_logins(args: Record<string, never>): Promise<CalendarLogin[]>;

  /** Startup show (first-run intro) is done, or absent: release the deferred
   *  account sync (and with it the first OS keyring access). */
  take_pending_mailtos(args: Record<string, never>): Promise<string[]>;
  ui_ready(args: Record<string, never>): Promise<void>;
  /** Open a compose-only window seeded with `composer` (a ComposerState);
   *  resolves to the new window's label. */
  open_compose_window(args: { composer: unknown; title: string }): Promise<string>;
  /** The ComposerState handed to the calling compose window (once). */
  take_compose_payload(args: Record<string, never>): Promise<unknown>;
  /** Fade (fadeMs, eval'd into the backdrop by Rust) and close (after
   *  delayMs) the intro's cinema backdrop window. Rust-side teardown: no
   *  webview capability or global-API wiring can break it. */
  cinema_close(args: {
    delayMs: number | null;
    fadeMs: number | null;
  }): Promise<void>;

  ai_status(args: Record<string, never>): Promise<AiStatus>;
  latest_verification_code(args: {
    maxAgeMinutes?: number;
  }): Promise<VerificationCode | null>;
  /** Model ids from the endpoint's GET /models (OpenAI-compatible). */
  ai_list_models(args: Record<string, never>): Promise<string[]>;
  ai_usage_stats(args: Record<string, never>): Promise<AiUsageStats>;
  email_stats(args: Record<string, never>): Promise<EmailStats>;
  ai_plan_automation(args: { prompt: string }): Promise<AiAutomationPlan>;
  /** Store the bearer token a rule's webhook sends, in the OS keyring; an
   *  empty token forgets it. */
  set_rule_webhook_token(args: { ruleId: string; token: string }): Promise<void>;
  /** Whether a rule's webhook has a stored token. The token never comes back. */
  has_rule_webhook_token(args: { ruleId: string }): Promise<boolean>;
  /** POST a made-up message (event "rule.test") to a webhook once, before the
   *  rule is saved. `token` is the one typed in the form; without one, the
   *  rule's saved token goes along only with `useSavedToken` and only to the
   *  origin the saved rule posts to. */
  test_rule_webhook(args: {
    ruleId: string;
    ruleName: string;
    url: string;
    token: string;
    useSavedToken: boolean;
  }): Promise<WebhookTestResult>;
  set_ai_key(args: { apiKey: string }): Promise<void>;
  set_decision_key(args: {
    provider: Exclude<DecisionProvider, "off">;
    apiKey: string;
  }): Promise<void>;
  /** Probe every provider in the chain, in order. */
  test_decision_provider(args: Record<string, never>): Promise<DecisionTestResult[]>;
  /** Add a custom AI category (a local auto label) with model guidance. */
  create_category(args: { name: string; color: string; description: string }): Promise<Label>;
  /** Parse a natural-language palette query into an executable intent. */
  ai_command(args: { query: string }): Promise<AiIntent>;
  /** Plain-language description → search query; may ask a clarifying question first. */
  ai_search_filter(args: { request: string; history?: AiFilterTurn[]; accountId?: number | null }): Promise<AiSearchFilter>;
  ai_summarize(args: { threadId: number }): Promise<AiThreadSummary>;
  /** Up to 3 short thread-grounded reply options, e.g. "Thursday works" (instant tier). */
  ai_quick_replies(args: { threadId: number }): Promise<string[]>;
  ai_draft(args: {
    threadId: number | null;
    /** The message the user hit reply on, so the draft targets the right one. */
    replyToMessageId: number | null;
    instruction: string;
    /** Edit mode: the body to revise per `instruction` (omit for a fresh draft). */
    currentDraft?: string | null;
    senderName: string | null;
    /** Write in the user's learned voice; falls back to the saved setting when omitted. */
    voice?: boolean;
    /** A signature will be appended to the draft, so the model skips its own sign-off. */
    hasSignature?: boolean;
    /** Reply drafter style: sets the greeting ("Hi Ana," / "Dear Ana Moreau,") and register. */
    tone?: ReplyTone;
    /** Reply drafter length. */
    length?: ReplyLength;
    /** Stream answer text as `ai:draft:token` events tagged with this id. */
    requestId?: string;
  }): Promise<string>;
  /** Translate an email body; streams `ai:translate:token` events with `requestId`. */
  ai_translate(args: {
    text: string;
    /** BCP-47 target, e.g. "en". */
    target: string;
    /** The target's English name, for the prompt. */
    targetName: string;
    source?: string | null;
    requestId?: string;
  }): Promise<AiTranslation>;
  /** On-device language detection (no AI call); null when unsure or unsupported. */
  detect_language(args: { text: string }): Promise<DetectedLanguage | null>;
  /** Typed follow-ups for a finished draft, e.g. a calendar event to create. */
  ai_draft_actions(args: { threadId: number | null; draft: string }): Promise<AiDraftAction[]>;
  /** Copy-edit a draft (plain text or simple HTML); returns the corrected draft. */
  ai_proofread(args: { body: string }): Promise<string>;
  /** Generate a clean email signature from an account's name/email (plain text). */
  ai_signature(args: { name: string; email: string }): Promise<string>;
  /** Learn the user's writing voice from their sent mail; returns the profile text. */
  ai_learn_voice(args: Record<string, never>): Promise<string>;
  /** Ask the assistant (a new chat when chatId is null). Returns at once; the
   *  turn streams `ai:chat` events and ends with kind "done". */
  assistant_send(args: { chatId: string | null; text: string; accountId?: number | null }): Promise<AssistantStarted>;
  /** Stop a running turn; what it streamed so far is kept. */
  assistant_stop(args: { turnId: string }): Promise<void>;
  /** Approve or send back an action the assistant waits on. */
  assistant_decide(args: { turnId: string; stepId: string; approve: boolean; note?: string | null }): Promise<void>;
  /** Saved chats, newest first. */
  assistant_list(args: Record<string, never>): Promise<AssistantChat[]>;
  assistant_get(args: { chatId: string }): Promise<AssistantChatDetail>;
  assistant_rename(args: { chatId: string; title: string }): Promise<void>;
  assistant_delete(args: { chatId: string }): Promise<void>;
  /** Progress of the semantic (vector) index. */
  embedding_status(args: Record<string, never>): Promise<EmbeddingStatus>;
  /** Requeue the whole mailbox for (re-)embedding; returns the number queued. */
  semantic_reindex(args: Record<string, never>): Promise<number>;

  /** Cheap: answers from memory, also while the server can't be reached. */
  server_status(args: Record<string, never>): Promise<ServerStatus>;
  /** Look at an address or a `slimemail://` link before signing in. Sends no
   *  code or password. */
  server_check(args: { url: string }): Promise<ServerCheck>;
  /**
   * Sign in with a password. `fingerprint` is the one from `server_check`, or
   * the pinned one from `server_status` to sign in again.
   *
   * This and `server_connect_link` also work while connected, signed out or
   * stopped. The same server at a new address, with the pinned certificate,
   * keeps the local copy and `waitingChanges`. Another server id is refused
   * with "other_server". The known id with a new certificate connects when the
   * server proves itself with its signing key, which is part of its backups;
   * otherwise it is refused with "server_unproven", and there is no way to
   * accept it anyway. The proof comes before any password, code or change is
   * sent.
   *
   * On a computer without mail accounts they return once the server's accounts
   * and settings are here (`moved` is true); the mail follows.
   */
  server_connect(args: {
    url: string;
    fingerprint: string | null;
    login: string;
    password: string;
  }): Promise<ServerStatus>;
  /** Sign in with a one-time "pair" link from another device. */
  server_connect_link(args: { link: string }): Promise<ServerStatus>;
  /** Create the owner of a new server and sign in. */
  server_set_up(args: {
    url: string;
    fingerprint: string | null;
    setupCode: string;
    login: string;
    password: string;
  }): Promise<ServerStatus>;
  /** The recovery key, only while `recoveryKeyPending`; null afterwards. */
  server_recovery_key(args: Record<string, never>): Promise<string | null>;
  /** Write the recovery key to a file the person chose. */
  server_recovery_key_save(args: { path: string }): Promise<void>;
  /** The person kept the key: forget it here. It can't be shown again. */
  server_recovery_key_confirm(args: Record<string, never>): Promise<ServerStatus>;
  /** The server asks its own public address for an image. */
  server_opens_check(args: Record<string, never>): Promise<{ address: string | null; result: OpensResult }>;
  /** A new one-time code; an earlier unused one stops working. */
  server_pairing_code(args: Record<string, never>): Promise<ServerPairingCode>;
  server_devices(args: Record<string, never>): Promise<ServerDevice[]>;
  server_revoke_device(args: { id: string }): Promise<void>;
  server_move_preview(args: Record<string, never>): Promise<ServerMovePreview>;
  /** Returns once the move has begun; `server:move:progress` tells the rest. */
  server_move_start(args: Record<string, never>): Promise<void>;
  /** The current move, or the last one's result since the app started; phase
   *  "idle" when there was none. For a dialog reopened during a move. */
  server_move_progress(args: Record<string, never>): Promise<ServerMoveProgress>;
  /** Stop and undo. The "cancelled" event says when it is finished. */
  server_move_cancel(args: Record<string, never>): Promise<void>;
  /** Only while sends are `held`: stop waiting for the server's answer. This
   *  computer goes back to how it was, the held messages become drafts to
   *  review and are never sent by themselves, and the server may already have
   *  sent them. Ends in "failed" with error "gave_up". */
  server_move_give_up(args: Record<string, never>): Promise<void>;
  /**
   * Stop using the server on this computer. The server keeps its data and
   * still sends what it has accepted, so none of that may be queued here
   * again. With `keepCopy` the mail stays readable here and this computer
   * talks to the mail providers itself again (accounts may need a sign-in);
   * without it the local copy is deleted. Changes in `waitingChanges` never
   * reach the server either way. With `keepCopy` they stay here: this computer
   * carries out waiting stars, archives and labels itself, and messages among
   * them are marked as not sent. A scheduled message the server has accepted
   * stays visible with `sendFrom: "server"`.
   */
  server_disconnect(args: { keepCopy: boolean }): Promise<void>;
  server_host_status(args: Record<string, never>): Promise<ServerHostStatus>;
  /** Start the server on this computer and connect to it. Creates its owner
   *  only when there is none; with `existing` it signs in without a password,
   *  since whoever can read the server's folder is its owner. Calling it while
   *  running and connected only changes `startAtSignIn`. */
  server_host_start(args: { startAtSignIn: boolean }): Promise<ServerHostStatus>;
  /** Stop it and don't start it at sign-in. Its data is kept. */
  server_host_stop(args: Record<string, never>): Promise<ServerHostStatus>;
}
