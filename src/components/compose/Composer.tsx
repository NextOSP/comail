import { forwardSubject, replySubject } from "../../lib/subject";
import { createPortal } from "react-dom";
import { Fragment, useCallback, useEffect, useMemo, useRef, useState, type PointerEvent } from "react";
import { useTranslation } from "react-i18next";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import i18n from "../../i18n";
import { describeSendFailure } from "../../lib/sendError";
import { proofread } from "../../lib/proofread";
import { errorMessage } from "../../ipc/errors";
import { call } from "../../ipc/commands";
import { MOCK_MODE } from "../../ipc/mock";
import { fillSnippet, type SnippetPeople } from "../../lib/snippetFill";
import { subscribeEvent } from "../../ipc/events";
import type {
  Account, Address, AiDraftAction, CalendarEvent, DraftAttachment, MessageDetail, QueuedSend, QueueSendResult, Settings, Snippet,
} from "../../ipc/types";
import { RecipientField } from "./RecipientField";
import { useRecipientDrag } from "./useRecipientDrag";
import { moveRecipient, type RecipientSlot } from "../../lib/recipients";
import { Checkbox } from "../ui/Field";
import { onComposerAction } from "../../keyboard/commands";
import { buildCommandContext, leaveThreads } from "../../keyboard/context";
import { shortcutHint, useShortcutHint, withShortcut } from "../../keyboard/registry";
import { DraftSaves } from "../../lib/draftSaves";
import { calendarPrefill } from "../../lib/calendarSuggestion";
import { accountColor, accountShortName, addressName, longTime, MOD_LABEL } from "../../lib/format";
import { forwardBlock, forwardHtml, replyRecipients } from "../../lib/composeSource";
import { restoreDraftBody, stripQuoteMarkers } from "../../lib/quotes";
import { decodeEntities, escapeHtml, htmlToText, isHtmlEmpty, textToHtml } from "../../lib/richtext";
import {
  pickSignature,
  replaceSignature,
  signaturesForAccount,
  stripSignature,
  type ComposeMode,
} from "../../lib/signatures";
import { playSound } from "../../lib/sound";
import { RichBody, type RichBodyHandle } from "./RichBody";
import { deleteDrafts, performThreadAction } from "../../queries/actions";
import { queryClient } from "../../queries/client";
import { useAccounts, useSenderAvatar, useSettings, useSnippets } from "../../queries/hooks";
import { savedComposer, useUi, workspaceScreen, type ComposerState, type Undoable } from "../../stores/ui";
import { sendLaterSide } from "../../lib/server";
import { useOpenTracking, useServerStatus } from "../../queries/server";
import { TimePopover } from "../common/TimePopover";
import { AvailabilityPicker } from "../calendar/AvailabilityPicker";
import { Button, IconButton } from "../ui/Button";
import { AiBadge, AiSparkle, AiSurface } from "../ui/Ai";
import { Icon } from "../ui/Icon";
import { AiReplyDraft } from "./AiReplyDraft";
import { ToneTuner } from "./ToneTuner";
import { MeetingDialog } from "./MeetingDialog";
import { meetingBlock } from "../../lib/meeting";
import { reportEventSync, useMeetingProviders } from "../../queries/meetings";
import { MenuDivider, MenuItem, Popover } from "../ui/Menu";
import { Spinner } from "../ui/Spinner";
import { useBetaUi } from "../../lib/betaUi";
import { useShowShortcutHints } from "../../lib/shortcutHints";
import { canPopOut, IS_COMPOSE_WINDOW, notifyMainWindow, openComposeWindow } from "../../lib/composeWindow";
import { overlayExit } from "../../lib/exitAnimation";
import { Avatar } from "../kit/avatar/avatar";
import { Input as KitInput } from "../kit/input/input";
import { Kbd } from "../kit/kbd/kbd";
import { SearchField } from "../kit/search-field/search-field";
import { Select as KitSelect } from "../kit/select/select";
import { Switch as KitSwitch } from "../kit/switch/switch";
import { Textarea as KitTextarea } from "../kit/textarea/textarea";
import c from "./compose.module.css";
import { dateLocale } from "../../lib/dateLocale";

type PendingRecipients = Record<RecipientSlot, { text: string; input: HTMLInputElement | null }>;

type SendUndo = Extract<Undoable, { type: "send" }>;

export function showSendUndo({
  actionId, dispatchAt, reopen,
}: QueueSendResult & Pick<SendUndo, "reopen">) {
  const ui = useUi.getState();
  const undoKey = shortcutHint("undo");
  let handled = false;

  const finish = () => {
    handled = true;
    const current = useUi.getState();
    if (current.lastUndo?.type === "send" && current.lastUndo.actionId === actionId) {
      current.set({ lastUndo: null });
    }
    current.dismissToast(toastId);
  };

  const undo = async () => {
    if (handled) return;
    const origin = useUi.getState();
    finish();
    try {
      const { cancelled } = await call("cancel_send", { actionId });
      if (!cancelled) {
        ui.pushToast({ kind: "error", message: i18n.t("commands:undo.tooLate") });
        return;
      }
    } catch {
      ui.pushToast({ kind: "error", message: i18n.t("commands:undo.cancelFailed") });
      return;
    }
    void queryClient.invalidateQueries({ queryKey: ["threads"] });
    void queryClient.invalidateQueries({ queryKey: ["thread"] });
    const current = useUi.getState();
    if (
      current.composerRequest !== origin.composerRequest ||
      current.composer !== origin.composer ||
      current.openThreadId !== origin.openThreadId ||
      workspaceScreen(current) !== workspaceScreen(origin)
    ) return;
    current.openComposer(async () => {
      try {
        const draft = await call("get_draft", { draftId: reopen.draftId });
        return savedComposer(draft, reopen.replyTo);
      } catch (err) {
        ui.pushToast({
          kind: "error",
          message: i18n.t("thread:draftOpenFailed", { detail: errorMessage(err) }),
        });
      }
    });
  };

  const toastId = ui.pushToast({
    kind: "info",
    message: undoKey ? i18n.t("compose:sendingIn", { key: undoKey }) : i18n.t("compose:sendingInNoKey"),
    countdown: true,
    durationMs: Math.max(1000, dispatchAt - Date.now()),
    secondaryLabel: i18n.t("compose:sendNow"),
    onSecondary: () => {
      if (handled) return;
      finish();
      void call("send_now", { actionId });
      void queryClient.invalidateQueries({ queryKey: ["threads"] });
    },
    actionLabel: i18n.t("compose:undo"),
    onAction: undo,
  });
  ui.set({ lastUndo: { type: "send", actionId, reopen, undo } });
}

/** What follows a queued send in the window the user is looking at (the
 *  main window, also for sends from a pop-out composer): refresh the lists,
 *  the Undo Send or "scheduled" toast, and Send & done's archive. */
export function afterQueued({ result, draftId, replyTo, sendAt, instant, markDone }: QueuedSend) {
  const ui = useUi.getState();
  // Show the queued reply (with its body) in the thread right away.
  void queryClient.invalidateQueries({ queryKey: ["threads"] });
  if (replyTo) void queryClient.invalidateQueries({ queryKey: ["thread", replyTo.threadId] });

  if (instant) {
    ui.pushToast({ kind: "info", message: i18n.t("compose:queued"), durationMs: 2500 });
  } else if (sendAt) {
    ui.pushToast({
      kind: "info",
      message: i18n.t(result.sendFrom === "waiting" ? "server:waitingToast"
        : result.sendFrom === "server" ? "server:scheduledToast" : "compose:scheduled", {
        date: new Date(result.dispatchAt).toLocaleString(dateLocale(), {
          weekday: "short",
          hour: "numeric",
          minute: "2-digit",
        }),
      }),
    });
  } else {
    showSendUndo({ ...result, reopen: { draftId, replyTo } });
  }

  if (replyTo) {
    const tid = replyTo.threadId;
    // Leave the main window alone when a pop-out sent a reply to a thread
    // that isn't the one open there.
    const here = ui.openThreadId == null || ui.openThreadId === tid;
    if (markDone) {
      // Honor Auto-advance like every other way of finishing a thread (#182).
      if (here) leaveThreads([tid]);
      void performThreadAction("archive", [tid]);
    } else if (here && ui.openThreadId === tid &&
      queryClient.getQueryData<Settings>(["settings"])?.leaveAfterReply) {
      // "Leave after replying" (#181): move on right away; the Undo Send
      // toast stays up over wherever the user lands.
      leaveThreads([tid]);
    }
  }

  // sent/drafts lists changed
  setTimeout(() => {
    void queryClient.invalidateQueries({ queryKey: ["threads"] });
    if (replyTo) void queryClient.invalidateQueries({ queryKey: ["thread", replyTo.threadId] });
  }, (sendAt || instant ? 0 : result.dispatchAt - Date.now()) + 500);
}

const LATER_DONE_KEY = "comail:sendLaterDone";

/** A time as the footer shows it: the weekday within a week, else the date. */
function footerTime(at: number) {
  const soon = at - Date.now() < 6 * 24 * 3600_000;
  return new Date(at).toLocaleString(
    dateLocale(),
    soon
      ? { weekday: "short", hour: "numeric", minute: "2-digit" }
      : { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" },
  );
}

/** "Send later"; with a time kept on the draft (#218) it shows that time,
 *  and × takes it off so Send sends now. */
function SendLaterButton({
  planned,
  disabled,
  title,
  onOpen,
  onClear,
  labelClassName,
}: {
  planned: { at: number; done: boolean } | null;
  disabled: boolean;
  title: string;
  onOpen: () => void;
  onClear: () => void;
  labelClassName?: string;
}) {
  const { t } = useTranslation();
  if (!planned) {
    return (
      <Button variant="ghost" icon="clock" onClick={onOpen} disabled={disabled} aria-label={t("compose:sendLater")} title={title}>
        <span className={labelClassName}>{t("compose:sendLater")}</span>
      </Button>
    );
  }
  const when = footerTime(planned.at);
  return (
    <span className="inline-flex items-center">
      <Button variant="ghost" icon="clock" onClick={onOpen} disabled={disabled} title={t("compose:plannedHint", { when })}>
        {when}
      </Button>
      <IconButton icon="close" label={t("compose:plannedClear")} onClick={onClear} disabled={disabled} />
    </span>
  );
}

/** "Follow up": set when to be reminded if nobody replies; once set it shows
 *  the time, and × clears it. */
function FollowUpButton({
  at,
  disabled,
  onOpen,
  onClear,
  labelClassName,
}: {
  at: number | null;
  disabled: boolean;
  onOpen: () => void;
  onClear: () => void;
  /** Lets a narrow footer show the bell alone (BETA). */
  labelClassName?: string;
}) {
  const { t } = useTranslation();
  if (at == null) {
    return (
      <Button
        variant="ghost"
        icon="bell"
        onClick={onOpen}
        disabled={disabled}
        aria-label={t("compose:followUp.button")}
        title={`${t("compose:followUp.button")} · ${t("compose:followUp.hint")}`}
      >
        <span className={labelClassName}>{t("compose:followUp.button")}</span>
      </Button>
    );
  }
  // Compact, so the footer stays on one line; the bell and the tooltip
  // say what it is.
  const when = footerTime(at);
  return (
    <span className="inline-flex items-center">
      <Button
        variant="ghost"
        icon="bell"
        onClick={onOpen}
        disabled={disabled}
        title={`${t("compose:followUp.set", { when })} · ${t("compose:followUp.hint")}`}
      >
        {when}
      </Button>
      <IconButton icon="close" label={t("compose:followUp.clear")} onClick={onClear} disabled={disabled} />
    </span>
  );
}

/** Open tracking for this message; the lit eye shows that it is on. */
function TrackOpensButton({
  on,
  disabled,
  onToggle,
  labelClassName,
}: {
  on: boolean;
  disabled: boolean;
  onToggle: () => void;
  labelClassName?: string;
}) {
  const { t } = useTranslation();
  const label = t(on ? "server:opens.composeOn" : "server:opens.composeOff");
  return (
    <Button
      variant="ghost"
      icon="eye"
      className={on ? "text-accent" : ""}
      aria-pressed={on}
      aria-label={t("server:opens.composeOff")}
      disabled={disabled}
      title={t(on ? "server:opens.composeOnTip" : "server:opens.composeOffTip")}
      onClick={onToggle}
    >
      <span className={labelClassName}>{label}</span>
    </Button>
  );
}

/** One key per "Keep this draft?" button: each label's first letter when
 *  those are distinct Latin letters, else s / d / k. */
export function confirmKeyLetters(labels: string[]): string[] {
  const firsts = labels.map((l) => l.trim().charAt(0).toLowerCase());
  const usable = firsts.every((c) => /^[a-z]$/.test(c)) && new Set(firsts).size === firsts.length;
  return usable ? firsts : ["s", "d", "k"];
}

/** A button label with its key: the first letter underlined when it is the
 *  key, else the key shown after the label. */
function KeyLabel({ label, hotkey }: { label: string; hotkey: string }) {
  if (label.trim().charAt(0).toLowerCase() === hotkey) {
    const text = label.trim();
    return (
      <span>
        <span style={{ textDecoration: "underline", textUnderlineOffset: 2 }}>{text.charAt(0)}</span>
        {text.slice(1)}
      </span>
    );
  }
  return (
    <span>
      {label} <span style={{ opacity: 0.6 }}>({hotkey.toUpperCase()})</span>
    </span>
  );
}

function quote(m: MessageDetail): string {
  const body = (m.textBody ?? m.snippet)
    .split("\n")
    .map((l) => `> ${l}`)
    .join("\n");
  const header = i18n.t("compose:quoteHeader", {
    date: longTime(m.date),
    name: addressName(m.from),
    email: m.from.email,
  });
  return `${header}\n${body}`;
}

/** The quoted/forwarded original, kept out of the editable body and shown
 *  collapsed behind a "⋯" toggle; appended back at save/send time. */
function quoteFor(c: ComposerState): string {
  const m = c.replyTo;
  if (!m || c.mode === "new") return "";
  return c.mode === "forward" ? forwardBlock(m) : quote(m);
}

function initialFields(c: ComposerState, selfEmails: Set<string>) {
  if (c.initial) {
    const quote = quoteFor(c);
    const restored = restoreDraftBody({
      text: c.initial.body ?? "",
      html: c.initial.bodyHtml,
      quote,
      quoteHtml: quote && quoteMarkup(c, quote),
    });
    return {
      to: c.initial.to ?? [],
      cc: c.initial.cc ?? [],
      bcc: c.initial.bcc ?? [],
      subject: c.initial.subject ?? "",
      ...restored,
    };
  }
  const m = c.replyTo;
  if (!m || c.mode === "new") {
    return { to: [], cc: [], bcc: [], subject: "", bodyHtml: "", quote: "" };
  }
  // A passage the user selected in the thread seeds the body as a blockquote.
  const prefillHtml = c.prefillBody ? textToHtml(c.prefillBody) : c.prefillQuote ? selectionQuoteHtml(c.prefillQuote) : "";
  const reSubject = replySubject(m.subject, (subject) => i18n.t("compose:replyPrefix", { subject }));
  if (c.mode === "forward") {
    return {
      to: [],
      cc: [],
      bcc: [],
      subject: forwardSubject(m.subject, (subject) => i18n.t("compose:forwardPrefix", { subject })),
      bodyHtml: "",
      quote: forwardBlock(m),
    };
  }
  return {
    ...replyRecipients(m, c.mode === "reply_all", selfEmails),
    bcc: [],
    subject: reSubject,
    bodyHtml: prefillHtml,
    quote: quote(m),
  };
}

/** Bare closing words a draft might end on ("Best,", "Kind regards", ...). Used
 *  to drop a model-generated sign-off before the stored signature is appended,
 *  so the reply never shows two closings. */
const SIGNOFF_RE =
  /^(best|regards|thanks|thank you|cheers|sincerely|warmly|best regards|kind regards|best wishes|all the best|warm regards|many thanks)[\s,.!]*$/i;

/** Trim trailing blank lines and a single trailing sign-off line from a plain
 *  text draft (the appended signature carries its own closing). */
function stripTrailingSignoff(text: string): string {
  const lines = text.replace(/\s+$/, "").split("\n");
  while (lines.length && lines[lines.length - 1].trim() === "") lines.pop();
  if (lines.length > 1 && SIGNOFF_RE.test(lines[lines.length - 1].trim())) {
    lines.pop();
    while (lines.length && lines[lines.length - 1].trim() === "") lines.pop();
  }
  return lines.join("\n");
}

/** Follow-up edits offered on an AI result (Superhuman's chip row). Sent to
 *  the model as the instruction, so they stay English like the backend prompts. */
const AI_REFINE = {
  shorten: "Make it shorter and more concise, keeping the meaning and tone.",
  lengthen: "Make it a little longer with more helpful detail, keeping the tone.",
  improve: "Improve the writing: clarity, flow and grammar, keeping the meaning.",
} as const;

/** A passage selected from the thread, rendered as a leading blockquote with a
 *  blank line after it for the reply. Shared by the seeded-reply path and the
 *  "insert into the open composer" action. */
function selectionQuoteHtml(text: string): string {
  return `<blockquote>${textToHtml(text)}</blockquote><div><br></div>`;
}

function quoteMarkup(state: ComposerState, quoteText: string): string {
  return state.mode === "forward" && state.replyTo ? forwardHtml(state.replyTo) : quoteToHtml(quoteText);
}

/** The plain-text wire quote rendered as HTML: attribution line + blockquote. */
function quoteToHtml(quoteText: string): string {
  const lines = quoteText.split("\n");
  const header = lines[0] ?? "";
  const rest = stripQuoteMarkers(lines.slice(1).join("\n"));
  return `<div>${escapeHtml(header)}</div><blockquote>${textToHtml(rest)}</blockquote>`;
}

interface ComposerProps {
  state: ComposerState;
  inline?: boolean;
}

export function Composer(props: ComposerProps) {
  const session = useUi((s) => s.composerSession);
  return <ComposerSession key={session} {...props} />;
}

function ComposerSession({ state, inline }: ComposerProps) {
  const { t } = useTranslation();
  const hint = useShortcutHint();
  const showHints = useShowShortcutHints();
  const sendKeys =
    hint("send") && hint("send-done")
      ? t("compose:footerHints", { send: hint("send"), sendDone: hint("send-done") })
      : "";
  // The footer text is a hint; Send's tooltip names the keys either way.
  const sendHints = showHints ? sendKeys : "";
  const { data: accounts } = useAccounts();
  const { data: snippets } = useSnippets();
  const { data: aiSettings } = useSettings();
  const confirmOpen = useUi((s) => s.composerConfirmOpen);
  const composerDirty = useUi((s) => s.composerDirty);
  const accountFilter = useUi((s) => s.accountFilter);
  const set = useUi((s) => s.set);
  const closeComposer = useCallback((confirmedDestination?: (() => void) | null) => {
    const ui = useUi.getState();
    if (ui.composer === state) ui.closeComposer(confirmedDestination);
  }, [state]);
  const pushToast = useUi((s) => s.pushToast);
  const availabilityOpen = useUi((s) => s.availabilityOpen);
  const beta = useBetaUi();
  const accountMenuOpenRef = useRef(false);

  const selfEmails = useMemo(
    () => new Set((accounts ?? []).map((a) => a.email.toLowerCase())),
    [accounts],
  );
  const init = useMemo(() => initialFields(state, selfEmails), [state, selfEmails]);

  const [accountId, setAccountId] = useState<number>(
    state.accountId ?? accountFilter ?? accounts?.[0]?.id ?? 1,
  );
  const [to, setTo] = useState<Address[]>(init.to);
  const [cc, setCc] = useState<Address[]>(init.cc);
  const [bcc, setBcc] = useState<Address[]>(init.bcc);
  const pendingRecipients = useRef<PendingRecipients>({
    to: { text: "", input: null }, cc: { text: "", input: null }, bcc: { text: "", input: null },
  });
  const pendingSlot = () => (["to", "cc", "bcc"] as const).find((slot) => pendingRecipients.current[slot].text.trim());
  const [subject, setSubject] = useState(init.subject);
  /** rich HTML body (plain-text fallback is derived at save/send time) */
  const [body, setBody] = useState(init.bodyHtml);
  // Cc and Bcc each stay hidden behind their own button until used (#188).
  const [showCc, setShowCc] = useState(init.cc.length > 0);
  const [showBcc, setShowBcc] = useState(init.bcc.length > 0);
  /** The field a Cc / Bcc button just revealed, to focus it. */
  const [revealed, setRevealed] = useState<"cc" | "bcc" | null>(null);
  const reveal = (field: "cc" | "bcc") => {
    if (field === "cc") setShowCc(true);
    else setShowBcc(true);
    setRevealed(field);
  };
  const [saves] = useState(() => new DraftSaves(state.draftId ?? null));
  const finishing = useRef(false);
  const [savedAt, setSavedAt] = useState<number | null>(null);
  const [sendLaterOpen, setSendLaterOpen] = useState(false);
  const laterSide = sendLaterSide(useServerStatus().data);
  const sendLaterNote = t(laterSide === "device" ? "compose:sendLaterNote" : `server:sendLater.${laterSide}`);
  // "Remind me if no reply" (#188): sent along with the mail, so the thread
  // comes back to the inbox if nobody answers by then.
  const [followUpAt, setFollowUpAt] = useState<number | null>(null);
  const [followUpOpen, setFollowUpOpen] = useState(false);
  // A send time set without scheduling yet, or kept from a scheduled email
  // opened to edit (#218): Send schedules it then.
  const [planned, setPlanned] = useState(state.plannedSend ?? null);
  const plannedRef = useRef(planned);
  plannedRef.current = planned;
  // Open tracking: this message's own choice; null or undefined follows the setting.
  const canTrack = useOpenTracking().data?.available === true;
  const [trackOpens, setTrackOpens] = useState(state.trackOpens);
  const trackRef = useRef(trackOpens);
  trackRef.current = trackOpens;
  const tracked = trackOpens ?? aiSettings?.openTracking ?? false;
  const toggleTracking = () => {
    trackRef.current = !tracked;
    setTrackOpens(!tracked);
    markDirty();
  };
  const followUpRef = useRef<number | null>(null);
  followUpRef.current = followUpAt;
  const [snippetOpen, setSnippetOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [attachments, setAttachmentState] = useState<DraftAttachment[]>(
    state.initial?.attachments ?? [],
  );
  // Extraction can finish in the same tick as Save. Persist the latest list
  // even before React has painted its chips.
  const attachmentList = useRef(attachments);
  const setAttachments = (update: (files: DraftAttachment[]) => DraftAttachment[]) => {
    attachmentList.current = update(attachmentList.current);
    setAttachmentState(attachmentList.current);
  };
  const [dragOver, setDragOver] = useState(false);
  /** forwarded originals still being extracted; sending waits for them */
  const [forwardPending, setForwardPending] = useState(0);
  const forwardPendingRef = useRef(0);
  const forwardLoad = useRef<Promise<void[]> | null>(null);
  const forwardError = useRef<string | null>(null);
  /** the original's extracted files, kept so the toggle can re-add them */
  const forwardFilesRef = useRef<DraftAttachment[]>([]);
  const [includeForwardFiles, setIncludeForwardFiles] = useState(true);
  const includeForwardFilesRef = useRef(true);
  const forwardFileCount = (state.replyTo?.attachments ?? []).filter((a) => !a.isInline).length;
  const offerForwardFiles =
    state.mode === "forward" && !state.initial && !state.draftId && forwardFileCount > 0;

  // Quoted original: collapsed behind "⋯", appended back on save/send.
  const [quoteOpen, setQuoteOpen] = useState(false);
  const [quoteRemoved, setQuoteRemoved] = useState(false);

  // "Write with AI" inline bar
  const [aiOpen, setAiOpen] = useState(false);
  const [aiInstruction, setAiInstruction] = useState("");
  const [aiPending, setAiPending] = useState(false);
  /** null = follow the saved setting; true/false = per-draft override */
  const [aiVoice, setAiVoice] = useState<boolean | null>(null);
  /** one-shot undo: body as it was before the current run of AI edits */
  const [aiPrevBody, setAiPrevBody] = useState<string | null>(null);
  /** The last AI draft/edit, so the result row's Retry can run it again on the
   *  body it started from. */
  const [aiLastRun, setAiLastRun] = useState<{ instruction: string; base: string } | null>(null);
  /** Typed follow-ups the AI suggested for the last draft (e.g. create an event). */
  const [aiActions, setAiActions] = useState<AiDraftAction[]>([]);
  const [signatureMenu, setSignatureMenu] = useState<{ x: number; y: number } | null>(null);
  const [proofPending, setProofPending] = useState(false);
  const [meetingOpen, setMeetingOpen] = useState(false);
  const aiInputRef = useRef<HTMLTextAreaElement>(null);

  // Reply with AI: with a model set up, replies get the drafter panel (its
  // quick-reply chips pop in once the suggestions arrive). Without one, the
  // static i18n chips are the fallback; they also show when AI quick replies
  // are off in the classic layout.
  const [quickReplies, setQuickReplies] = useState<string[] | null>(null);
  const [quickRepliesFallback, setQuickRepliesFallback] = useState(false);
  /** The configured model's name, or null while unknown / not set up. */
  const [aiModel, setAiModel] = useState<string | null>(null);
  const [draftPanelOpen, setDraftPanelOpen] = useState(true);
  const [draftActive, setDraftActive] = useState(false);
  /** The body text the tone tuner started from; null while it is closed. */
  const [tuneText, setTuneText] = useState<string | null>(null);
  const aiQuickReplies = aiSettings?.aiQuickReplies;
  useEffect(() => {
    if (state.mode !== "reply" && state.mode !== "reply_all") return;
    const threadId = state.replyTo?.threadId;
    if (threadId == null) return;
    // Wait for settings: the request sends the whole thread to the AI.
    if (aiQuickReplies === undefined) return;
    let cancelled = false;
    void (async () => {
      try {
        const status = await call("ai_status", {});
        if (cancelled) return;
        if (!status.configured) {
          setQuickRepliesFallback(true);
          return;
        }
        setAiModel(status.model);
        if (!aiQuickReplies) {
          setQuickRepliesFallback(true);
          setQuickReplies([]);
          return;
        }
        const suggestions = await call("ai_quick_replies", { threadId });
        if (cancelled) return;
        setQuickReplies(suggestions);
        if (suggestions.length === 0) setQuickRepliesFallback(true);
      } catch {
        if (!cancelled) {
          setQuickReplies((cur) => cur ?? []);
          setQuickRepliesFallback(true);
        }
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [state.mode, state.replyTo?.threadId, aiQuickReplies]);

  const bodyRef = useRef<RichBodyHandle>(null);
  // "Keep this draft?" takes focus when it opens and hands it back to the
  // body when it closes. Otherwise focus stays on the Discard button that
  // opened it, and the Esc that closes the prompt makes the browser draw the
  // keyboard focus ring around Discard.
  const confirmPrimaryRef = useRef<HTMLButtonElement>(null);
  const confirmWasOpen = useRef(false);
  const confirmFocusRecipient = useRef<RecipientSlot | null>(null);
  useEffect(() => {
    if (confirmOpen) confirmPrimaryRef.current?.focus();
    else if (confirmWasOpen.current) requestAnimationFrame(() => {
      const slot = confirmFocusRecipient.current;
      confirmFocusRecipient.current = null;
      if (slot) pendingRecipients.current[slot].input?.focus();
      else bodyRef.current?.focus();
    });
    confirmWasOpen.current = confirmOpen;
  }, [confirmOpen]);
  const fieldsRef = useRef({
    accountId, to, cc, bcc, subject, body, attachments,
    quote: init.quote, quoteRemoved,
  });
  fieldsRef.current = {
    accountId, to, cc, bcc, subject, body, attachments,
    quote: init.quote, quoteRemoved,
  };

  useEffect(() => {
    if (accounts && !accounts.some((a) => a.id === accountId) && accounts[0]) {
      setAccountId(accounts[0].id);
    }
  }, [accounts, accountId]);

  // New mail starts from the account last used to write to its first
  // recipient (#184), until the user picks a From account themselves.
  const fromPicked = useRef(state.accountId != null || state.mode !== "new" || state.draftId != null);
  const firstTo = to[0]?.email?.toLowerCase() ?? "";
  useEffect(() => {
    if (fromPicked.current || !firstTo || (accounts ?? []).length < 2) return;
    let live = true;
    void call("last_sending_account", { email: firstTo })
      .then((id) => {
        if (!live || fromPicked.current || id == null) return;
        if ((accounts ?? []).some((a) => a.id === id)) setAccountId(id);
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [firstTo, accounts]);

  // Manual signature override for this compose: undefined = follow the mode
  // default, null = explicitly none, string = a specific signature id.
  const [manualSigId, setManualSigId] = useState<string | null | undefined>(undefined);
  // A manual pick belongs to the account it was made on; reset when it changes.
  useEffect(() => setManualSigId(undefined), [accountId]);

  const accountSigs = useMemo(
    () => (aiSettings ? signaturesForAccount(aiSettings, accountId) : []),
    [aiSettings, accountId],
  );

  const activeSig = useMemo(() => {
    if (!aiSettings) return null;
    if (manualSigId === null) return null;
    if (manualSigId !== undefined) {
      return accountSigs.find((s) => s.id === manualSigId) ?? null;
    }
    return pickSignature(aiSettings, accountId, state.mode as ComposeMode);
  }, [aiSettings, accountId, manualSigId, accountSigs, state.mode]);

  // Keep the active signature block in the body (fresh composes only; reopened
  // drafts keep their content untouched). The block is swapped in place, so
  // changing the account, mode default, or manual pick works after typing too.
  useEffect(() => {
    if (state.initial) return;
    const cur = fieldsRef.current.body;
    const next = replaceSignature(cur, activeSig?.html ?? "");
    if (next === cur) return;
    const pristine = stripSignature(cur) === init.bodyHtml || isHtmlEmpty(stripSignature(cur));
    setBody(next);
    // keep the caret at the top for replies so typing lands above the signature
    if (pristine && (state.mode === "reply" || state.mode === "reply_all")) {
      requestAnimationFrame(() => bodyRef.current?.focusStart());
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeSig]);

  // A fresh forward carries the original's files (not inline images, which
  // belong to the quoted body). Each is extracted to disk, then staged like a
  // picked file when the draft saves.
  useEffect(() => {
    if (state.mode !== "forward" || state.initial || state.draftId) return;
    const files = (state.replyTo?.attachments ?? []).filter((a) => !a.isInline);
    if (files.length === 0) return;
    let cancelled = false;
    forwardPendingRef.current = files.length;
    setForwardPending(files.length);
    forwardError.current = null;
    forwardLoad.current = Promise.all(
      files.map(async (a) => {
        try {
          const filePath = await call("get_attachment", { attachmentId: a.id });
          if (cancelled) return;
          const file = { filePath, filename: a.filename ?? t("thread:attachment.fallbackName") };
          forwardFilesRef.current.push(file);
          if (!includeForwardFilesRef.current) return;
          setAttachments((cur) =>
            cur.some((x) => x.filePath === filePath) ? cur : [...cur, file],
          );
          if (saves.id != null || saves.pending || saves.dirty) markDirty();
        } catch (e) {
          if (!cancelled) {
            forwardError.current = t("compose:forwardAttachFailed", {
              name: a.filename ?? t("thread:attachment.fallbackName"),
              detail: errorMessage(e),
            });
            pushToast({ kind: "error", message: forwardError.current });
          }
        } finally {
          if (!cancelled) {
            forwardPendingRef.current -= 1;
            setForwardPending(forwardPendingRef.current);
          }
        }
      }),
    );
    return () => {
      cancelled = true;
      forwardPendingRef.current = 0;
      forwardFilesRef.current = [];
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const updatePendingRecipient = (slot: RecipientSlot, value: string) => {
    pendingRecipients.current[slot].text = value;
    const dirty = saves.dirty || pendingSlot() != null;
    if (useUi.getState().composerDirty !== dirty) set({ composerDirty: dirty });
  };

  const markDirty = () => {
    if (!saves.dirty) set({ composerDirty: true });
    saves.markDirty();
  };

  const saveDraft = useCallback(async (): Promise<number> => {
    if (includeForwardFilesRef.current) {
      if (forwardPendingRef.current) await forwardLoad.current;
      if (includeForwardFilesRef.current && forwardError.current) throw new Error(forwardError.current);
    }
    const f = fieldsRef.current;
    const plain = htmlToText(f.body);
    const withQuote = f.quote !== "" && !f.quoteRemoved;
    const fullBody = withQuote ? `${plain.replace(/\s+$/, "")}\n\n${f.quote}` : plain;
    const fullHtml = withQuote ? `${f.body}<br><br>${quoteMarkup(state, f.quote)}` : f.body;
    const files = attachmentList.current;
    const newId = await saves.save(async (draftId) => {
      const result = await call("save_draft", {
        args: {
          draftId,
          accountId: f.accountId,
          to: f.to,
          cc: f.cc,
          bcc: f.bcc,
          subject: f.subject,
          bodyText: fullBody,
          bodyHtml: fullHtml,
          mode: state.mode,
          inReplyToMessageId: state.replyTo?.id ?? null,
          attachments: files,
          plannedSendAt: plannedRef.current?.at ?? null,
          plannedDone: plannedRef.current?.done ?? false,
          trackOpens: trackRef.current,
        },
      });
      return result.draftId;
    });
    if (useUi.getState().composer === state) {
      setSavedAt(Date.now());
      set({ composerDirty: saves.dirty || !!pendingSlot(), editingDraftId: newId });
    }
    return newId;
  }, [saves, state, set]);

  // Auto-save every 3s while dirty.
  useEffect(() => {
    const t = setInterval(() => {
      if (saves.dirty && !saves.pending && !finishing.current
          && (!includeForwardFilesRef.current || (!forwardPendingRef.current && !forwardError.current))) {
        // Keep failed saves dirty so the next tick can retry.
        void saveDraft().catch(() => {});
      }
    }, 3000);
    return () => clearInterval(t);
  }, [saves, saveDraft]);

  // Focus: recipients for new/forward, body for replies.
  useEffect(() => {
    if (state.mode === "reply" || state.mode === "reply_all") {
      bodyRef.current?.focusStart();
    }
    // new/forward: RecipientField autoFocus handles it
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const doSend = useCallback(
    async (opts: { sendAt?: number; markDone?: boolean; instant?: boolean } = {}) => {
      const f = fieldsRef.current;
      const unresolved = pendingSlot();
      if (unresolved) {
        pendingRecipients.current[unresolved].input?.focus();
        pushToast({ kind: "error", message: t("compose:invalidRecipient"), durationMs: 3000 });
        return;
      }
      if (f.to.length === 0 && f.cc.length === 0 && f.bcc.length === 0) {
        pushToast({ kind: "error", message: t("compose:addRecipient"), durationMs: 3000 });
        return;
      }
      if (forwardPendingRef.current > 0 && includeForwardFilesRef.current) {
        pushToast({ kind: "info", message: t("compose:forwardAttaching"), durationMs: 3000 });
        return;
      }
      if (finishing.current) return;
      // Send with a time set ahead schedules it for then (#218); a time
      // that has passed sends now.
      const plan = plannedRef.current;
      if (plan && opts.sendAt == null && !opts.instant) {
        opts = {
          sendAt: plan.at > Date.now() + 60_000 ? plan.at : undefined,
          markDone: opts.markDone || plan.done,
        };
      }
      // Kept on the draft, so opening it again from the Outbox keeps the
      // time and Send + done.
      if (opts.sendAt != null) plannedRef.current = { at: opts.sendAt, done: opts.markDone === true };
      finishing.current = true;
      setBusy(true);
      // Play the "whoosh" synchronously on the user's send gesture - webviews
      // block audio started later from an async callback (no user activation).
      playSound("send");
      try {
        const id = await saveDraft();
        const sendAt = opts.instant ? Date.now() : opts.sendAt;
        const res = await call("queue_send", {
          args: { draftId: id, sendAt, followUpAt: followUpRef.current ?? undefined },
        });
        const sent: QueuedSend = {
          result: res,
          draftId: id,
          replyTo: state.replyTo,
          sendAt: opts.sendAt,
          instant: opts.instant,
          markDone: opts.markDone,
        };
        if (IS_COMPOSE_WINDOW) {
          // The main window shows Undo Send and does Send & done; this one closes.
          await notifyMainWindow({ kind: "sent", send: sent });
          closeComposer();
          return;
        }
        closeComposer();
        afterQueued(sent);
      } catch (err) {
        const raw = errorMessage(err);
        const failure = describeSendFailure(raw);
        pushToast({
          kind: "error",
          message:
            failure.kind === "adminDisabledSmtp"
              ? t("thread:sendError.smtpDisabled")
              : t("compose:couldntSend", { error: failure.reason || raw }),
        });
        finishing.current = false;
        setBusy(false);
      }
    },
    [saveDraft, state.replyTo, closeComposer, pushToast, t],
  );

  // Send later options (#218): Send + done for a reply, remembered; and
  // "Don't schedule yet", which keeps the time on the draft until Send.
  const [laterDone, setLaterDone] = useState(() => localStorage.getItem(LATER_DONE_KEY) === "1");
  const [laterHold, setLaterHold] = useState(false);
  const pickSendLater = (at: number) => {
    setSendLaterOpen(false);
    const done = state.replyTo != null && laterDone;
    if (laterHold) {
      setPlanned({ at, done });
      markDirty();
      return;
    }
    void doSend({ sendAt: at, markDone: done });
  };
  const laterOptions = (
    <div className="flex flex-col gap-1.5 px-1 pt-2">
      {state.replyTo && (
        <Checkbox
          checked={laterDone}
          label={t("compose:laterDone")}
          onChange={(v) => {
            setLaterDone(v);
            localStorage.setItem(LATER_DONE_KEY, v ? "1" : "0");
          }}
        />
      )}
      <Checkbox
        checked={laterHold}
        label={t("compose:laterHold")}
        hint={t("compose:laterHoldHint")}
        onChange={setLaterHold}
      />
    </div>
  );

  // Merge picked/dropped paths into the attachment list, skipping dupes.
  const stageAttachmentPaths = (paths: string[]) => {
    setAttachments((cur) => [
      ...cur,
      ...paths
        .filter((p) => !cur.some((a) => a.filePath === p))
        .map((p) => ({ filePath: p, filename: p.split(/[\\/]/).pop() || p })),
    ]);
    markDirty();
  };

  // Stage files to attach; the backend reads them from disk at dispatch time.
  const attachFiles = useCallback(async () => {
    if (MOCK_MODE) {
      // fake picker: add one mock file chip
      setAttachments((cur) => [
        ...cur,
        {
          filePath: `/tmp/comail-mock/quarterly-report-${cur.length + 1}.pdf`,
          filename: `quarterly-report-${cur.length + 1}.pdf`,
        },
      ]);
      markDirty();
      return;
    }
    try {
      const picked = await openFileDialog({ multiple: true });
      if (!picked) return;
      const paths = Array.isArray(picked) ? picked : [picked];
      if (paths.length === 0) return;
      stageAttachmentPaths(paths);
    } catch (err) {
      pushToast({
        kind: "error",
        message: t("compose:couldntPickFiles", { error: errorMessage(err) }),
      });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pushToast]);

  // The webview intercepts native OS file drops at the window level (no
  // "over any composer" scoping needed - App.tsx only ever mounts one
  // Composer at a time, full-screen or inline). Skipped in mock/browser dev
  // since there's no real Tauri webview to subscribe to.
  useEffect(() => {
    if (MOCK_MODE) return;
    let unlisten: (() => void) | undefined;
    void getCurrentWebview()
      .onDragDropEvent((event) => {
        if (event.payload.type === "drop") {
          setDragOver(false);
          stageAttachmentPaths(event.payload.paths);
        } else if (event.payload.type === "enter" || event.payload.type === "over") {
          setDragOver(true);
        } else {
          setDragOver(false);
        }
      })
      .then((fn) => {
        unlisten = fn;
      });
    return () => unlisten?.();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  /** Forward with or without the original's files. */
  const toggleForwardFiles = () => {
    const next = !includeForwardFilesRef.current;
    includeForwardFilesRef.current = next;
    setIncludeForwardFiles(next);
    const files = forwardFilesRef.current;
    const paths = new Set(files.map((f) => f.filePath));
    setAttachments((cur) => {
      const rest = cur.filter((a) => !paths.has(a.filePath));
      return next ? [...rest, ...files] : rest;
    });
    markDirty();
  };

  const removeAttachment = (filePath: string) => {
    setAttachments((cur) => cur.filter((a) => a.filePath !== filePath));
    markDirty();
  };

  // "Write with AI": Enter runs ai_draft, result replaces the body.
  const voiceOn = aiVoice ?? aiSettings?.voiceDrafting ?? false;

  // With text already in the body the bar edits it ("Edit with AI"): the
  // current draft is sent separately so the model revises it rather than
  // re-expanding. Empty bodies get a fresh draft. Tokens stream straight into
  // the body; once done, a typed follow-up pass may suggest a calendar event.
  const runAiDraft = useCallback(async (rawInstruction: string, baseBody?: string) => {
    const instruction = rawInstruction.trim();
    if (!instruction || aiPending) return;
    setAiPending(true);
    setAiActions([]);
    const base = baseBody ?? fieldsRef.current.body;
    const hadPrev = aiPrevBody != null;
    // The signature is re-attached to the draft here (the model is told to
    // skip its own sign-off), so the AI reply carries the account's signature.
    const sigHtml = (activeSig?.html ?? "").trim();
    const requestId = crypto.randomUUID();
    let streamed = "";
    let frame = 0;
    const paint = () => {
      frame = 0;
      setBody(replaceSignature(textToHtml(streamed.trimStart()), sigHtml));
    };
    const unlisten = await subscribeEvent("ai:draft:token", (e) => {
      if (e.requestId !== requestId) return;
      if (!streamed) {
        // First token: swap the instruction bar for the live result row.
        setAiPrevBody((prev) => prev ?? base);
        setAiOpen(false);
      }
      streamed += e.delta;
      if (!frame) frame = requestAnimationFrame(paint);
    });
    try {
      const current = htmlToText(stripSignature(base)).trim();
      const account = accounts?.find((a) => a.id === fieldsRef.current.accountId);
      const threadId = state.replyTo?.threadId ?? null;
      const text = await call("ai_draft", {
        threadId,
        replyToMessageId: state.replyTo?.id ?? null,
        instruction,
        currentDraft: current || null,
        senderName: account ? (account.displayName ?? account.email) : null,
        voice: voiceOn,
        hasSignature: sigHtml !== "",
        requestId,
      });
      if (frame) cancelAnimationFrame(frame);
      setAiPrevBody((prev) => prev ?? base);
      setAiLastRun({ instruction, base });
      // The model is told to skip its own sign-off, but strip any stray
      // trailing "Best,"/"Regards," it adds anyway so it never doubles up with
      // the signature block.
      const finalText = sigHtml ? stripTrailingSignoff(text) : text;
      setBody(replaceSignature(textToHtml(finalText), sigHtml));
      markDirty();
      setAiOpen(false);
      setAiInstruction("");
      requestAnimationFrame(() => bodyRef.current?.focus());
      // Typed follow-ups (e.g. "add this meeting to your calendar"); best-effort.
      call("ai_draft_actions", { threadId, draft: finalText })
        .then(setAiActions)
        .catch(() => {});
    } catch (err) {
      if (frame) cancelAnimationFrame(frame);
      // Roll back any partially streamed text.
      if (streamed) {
        setBody(base);
        if (!hadPrev) setAiPrevBody(null);
        setAiOpen(true);
      }
      pushToast({ kind: "error", message: errorMessage(err) });
    } finally {
      unlisten();
      setAiPending(false);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [aiPending, aiPrevBody, accounts, state.replyTo, pushToast, voiceOn, activeSig]);

  /** Open the event form prefilled from an AI suggestion, inviting the
   *  draft's recipients. */
  const createSuggestedEvent = (action: AiDraftAction) => {
    const prefill = calendarPrefill(action);
    if (!prefill) return;
    const f = fieldsRef.current;
    useUi.getState().set({
      eventCreate: { prefill: { ...prefill, attendees: [...f.to, ...f.cc] } },
    });
    setAiActions((cur) => cur.filter((a) => a !== action));
  };

  /** Put a text draft (from the reply drafter or the tone tuner) into the
   *  body with the account's signature. Replacing text the user wrote keeps a
   *  one-step "Restore previous". */
  const putAiText = (text: string) => {
    const sigHtml = (activeSig?.html ?? "").trim();
    const base = fieldsRef.current.body;
    const finalText = sigHtml ? stripTrailingSignoff(text) : text;
    if (!isHtmlEmpty(stripSignature(base))) setAiPrevBody((prev) => prev ?? base);
    setBody(replaceSignature(textToHtml(finalText), sigHtml));
    markDirty();
    requestAnimationFrame(() => bodyRef.current?.focus());
    return finalText;
  };

  const insertAiReply = (text: string) => {
    const finalText = putAiText(text);
    setDraftPanelOpen(false);
    // Typed follow-ups (e.g. "add this meeting to your calendar"); best-effort.
    call("ai_draft_actions", { threadId: state.replyTo?.threadId ?? null, draft: finalText })
      .then(setAiActions)
      .catch(() => {});
  };

  const openToneTuner = () => {
    const text = htmlToText(stripSignature(fieldsRef.current.body)).trim();
    if (!text) return;
    setAiOpen(false);
    setTuneText(text);
  };

  /** One tone rewrite: the original body as the current draft, revised per the
   *  tuner's instruction, grounded in the thread when replying. */
  const rewriteTone = useCallback(
    ({ text, instructions }: { text: string; instructions: string }) => {
      const account = accounts?.find((a) => a.id === fieldsRef.current.accountId);
      return call("ai_draft", {
        threadId: state.replyTo?.threadId ?? null,
        replyToMessageId: state.replyTo?.id ?? null,
        instruction: instructions,
        currentDraft: text,
        senderName: account ? (account.displayName ?? account.email) : null,
        voice: false,
        hasSignature: (activeSig?.html ?? "").trim() !== "",
      });
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [accounts, state.replyTo, activeSig],
  );

  const acceptAiResult = () => {
    setAiPrevBody(null);
    setAiLastRun(null);
    requestAnimationFrame(() => bodyRef.current?.focus());
  };

  // "Proofread": AI copy-edits the current body in place; the existing
  // restore bar undoes it. HTML formatting is preserved by the prompt.
  const runProofread = useCallback(async () => {
    const cur = fieldsRef.current.body;
    if (isHtmlEmpty(cur) || proofPending) return;
    setProofPending(true);
    try {
      const fixed = await proofread(cur);
      if (fixed && fixed !== cur) {
        setAiPrevBody((prev) => prev ?? cur);
        setAiLastRun(null);
        // Plain-text answers (model stripped the markup) are re-encoded;
        // decode first so entities from the HTML input don't double-escape.
        setBody(/<[a-z][^>]*>/i.test(fixed) ? fixed : textToHtml(decodeEntities(fixed)));
        markDirty();
      } else {
        pushToast({ kind: "info", message: t("compose:proofreadClean"), durationMs: 2500 });
      }
    } catch (err) {
      pushToast({ kind: "error", message: errorMessage(err) });
    } finally {
      setProofPending(false);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [proofPending, pushToast, t]);

  const meetingProviders = useMeetingProviders()(accountId);
  const meetingLabel =
    meetingProviders.length === 1
      ? t(meetingProviders[0] === "teams" ? "compose:meeting.teams" : "compose:meeting.zoom")
      : t("compose:meeting.button");

  const meetingGuests = () => {
    const own = accounts?.find((acc) => acc.id === accountId)?.email.toLowerCase();
    const seen = new Set([own]);
    return [...to, ...cc].filter((a) => {
      const email = a.email.toLowerCase();
      return !seen.has(email) && seen.add(email);
    });
  };

  // The event exists now; put its link where the cursor was.
  const onMeetingCreated = (event: CalendarEvent) => {
    setMeetingOpen(false);
    reportEventSync(event);
    if (!event.joinUrl) return;
    const block = meetingBlock(
      {
        title: event.summary ?? "",
        startsAt: event.startsAt,
        endsAt: event.endsAt ?? event.startsAt,
        joinUrl: event.joinUrl,
      },
      t("compose:meeting.join"),
    );
    markDirty();
    requestAnimationFrame(() => bodyRef.current?.insertHtml(block));
    if (!event.syncError) pushToast({ kind: "info", message: t("compose:meeting.created"), durationMs: 2500 });
  };
  const meetingDialog = meetingOpen && accountId != null && meetingProviders.length > 0 && (
    <MeetingDialog
      accountId={accountId}
      providers={meetingProviders}
      subject={subject}
      guests={meetingGuests()}
      onCreated={onMeetingCreated}
      onClose={() => setMeetingOpen(false)}
    />
  );

  const restorePreviousBody = () => {
    if (aiPrevBody == null) return;
    setBody(aiPrevBody);
    setAiPrevBody(null);
    setAiLastRun(null);
    setAiActions([]);
    markDirty();
    requestAnimationFrame(() => bodyRef.current?.focus());
  };

  // Keyboard bridge: Cmd+Enter etc. arrive via the shared command registry.
  useEffect(() => {
    return onComposerAction((action, text) => {
      if (finishing.current) return;
      if (action === "send") void doSend();
      else if (action === "send_done") void doSend({ markDone: true });
      else if (action === "send_later") setSendLaterOpen(true);
      else if (action === "snippet") setSnippetOpen(true);
      else if (action === "instant_send") void doSend({ instant: true });
      else if (action === "attach") void attachFiles();
      else if (action === "share_availability") useUi.getState().set({ availabilityOpen: true });
      else if (action === "proofread") void runProofread();
      else if (action === "discard") set({ composerConfirmOpen: true });
      else if (action === "quote_selection") {
        if (text) {
          markDirty();
          requestAnimationFrame(() => bodyRef.current?.insertHtml(selectionQuoteHtml(text)));
        }
      } else if (action === "ai") {
        setAiOpen(true);
        requestAnimationFrame(() => aiInputRef.current?.focus());
      }
    });
  }, [doSend, attachFiles, runProofread]);

  useEffect(() => {
    if (aiOpen) requestAnimationFrame(() => aiInputRef.current?.focus());
  }, [aiOpen]);

  // Inline snippet expansion: typing ";shortcut " in the editor expands in
  // place (RichBody handles the caret surgery, we resolve the shortcut).
  const accountsRef = useRef(accounts);
  accountsRef.current = accounts;
  const expandShortcut = useCallback(
    (name: string): string | null => {
      const snip = snippets?.find((s) => s.shortcut?.toLowerCase() === name.toLowerCase());
      if (!snip) return null;
      void call("use_snippet", { snippetId: snip.id });
      markDirty();
      return fillSnippet(snip.bodyText, snippetPeople());
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [snippets],
  );

  // A colleague picked from the body's "@" mention menu is pulled into the
  // recipients so they actually receive the mail: the first mention seeds an
  // empty To field, later ones (or replies with a To already set) go to Cc.
  const addMention = (a: Address) => {
    const email = a.email.toLowerCase();
    const has = (list: Address[]) => list.some((v) => v.email.toLowerCase() === email);
    if (has(to) || has(cc) || has(bcc)) return;
    if (to.length === 0) {
      setTo([a]);
    } else {
      setCc([...cc, a]);
      setShowCc(true);
    }
    markDirty();
  };

  const insertSnippet = (snipId: number) => {
    const snip = snippets?.find((s) => s.id === snipId);
    if (!snip) return;
    if (snip.subject && !subject) setSubject(snip.subject);
    markDirty();
    void call("use_snippet", { snippetId: snip.id });
    setSnippetOpen(false);
    const text = fillSnippet(snip.bodyText, snippetPeople());
    requestAnimationFrame(() => bodyRef.current?.insertText(text));
  };

  // "Save as snippet" (#167): this email's text (without the signature or
  // quote) becomes a snippet, named after the subject, to edit in Settings.
  const saveAsSnippet = async () => {
    setSnippetOpen(false);
    const text = htmlToText(stripSignature(fieldsRef.current.body)).trim();
    if (!text) return;
    const subj = fieldsRef.current.subject.trim();
    try {
      await call("save_snippet", {
        snippet: {
          id: null,
          name: subj || text.split("\n")[0].slice(0, 40),
          shortcut: null,
          subject: subj || null,
          bodyText: text,
        },
      });
      void queryClient.invalidateQueries({ queryKey: ["snippets"] });
      pushToast({ kind: "info", message: t("compose:snippetSaved"), durationMs: 2500 });
    } catch (err) {
      pushToast({ kind: "error", message: errorMessage(err) });
    }
  };

  // Who a snippet's {first_name} / {my_name} placeholders refer to: the first
  // To recipient and the From account (#167).
  const snippetPeople = (): SnippetPeople => {
    const f = fieldsRef.current;
    const from = accountsRef.current?.find((a) => a.id === f.accountId);
    return { to: f.to[0] ?? null, from: from ? { name: from.displayName, email: from.email } : null };
  };

  const discard = async () => {
    if (finishing.current) return;
    const { composerDestination } = useUi.getState();
    finishing.current = true;
    setBusy(true);
    try {
      // The first autosave may still be assigning the draft its ID.
      await saves.pending?.catch(() => {});
      if (saves.id != null) await deleteDrafts([saves.id]);
      if (IS_COMPOSE_WINDOW) await notifyMainWindow({ kind: "discarded" });
      closeComposer(composerDestination);
    } catch (err) {
      finishing.current = false;
      setBusy(false);
      pushToast({
        kind: "error",
        message: t("compose:discardFailed", { detail: errorMessage(err) }),
      });
    }
  };

  const saveAndClose = async () => {
    if (finishing.current) return;
    const unresolved = pendingSlot();
    if (unresolved) {
      confirmFocusRecipient.current = unresolved;
      set({ composerConfirmOpen: false });
      pushToast({ kind: "error", message: t("compose:invalidRecipient"), durationMs: 3000 });
      return;
    }
    const { composerDestination } = useUi.getState();
    finishing.current = true;
    setBusy(true);
    try {
      await saveDraft();
      if (IS_COMPOSE_WINDOW) {
        // The window closes; the main window confirms and refreshes.
        await notifyMainWindow({ kind: "saved" });
        closeComposer(composerDestination);
        return;
      }
      void queryClient.invalidateQueries({ queryKey: ["threads"] });
      void queryClient.invalidateQueries({ queryKey: ["thread"] });
      closeComposer(composerDestination);
      pushToast({ kind: "info", message: t("compose:draftSaved"), durationMs: 2500 });
    } catch (err) {
      finishing.current = false;
      setBusy(false);
      pushToast({ kind: "error", message: errorMessage(err) });
    }
  };

  // "Keep this draft?" answers by key (#176): the first letter of each
  // button (S / D / K in English), underlined; S / D / K where the labels
  // don't start with distinct letters (e.g. Chinese).
  const confirmLabels = [t("compose:saveDraftButton"), t("compose:discard"), t("compose:keepWriting")];
  const confirmKeys = confirmKeyLetters(confirmLabels);
  const confirmActions = useRef<(() => void)[]>([]);
  confirmActions.current = [
    () => void saveAndClose(),
    () => void discard(),
    () => set({ composerConfirmOpen: false }),
  ];
  useEffect(() => {
    if (!confirmOpen) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey || e.isComposing) return;
      const i = confirmKeys.indexOf(e.key.toLowerCase());
      if (i < 0) return;
      e.preventDefault();
      e.stopPropagation();
      confirmActions.current[i]?.();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [confirmOpen, confirmKeys.join("")]);

  // Pop out: save, hand the saved draft to a window of its own, and close
  // this composer. The draft keeps its id, so nothing is duplicated.
  const popOut = async () => {
    if (finishing.current) return;
    const unresolved = pendingSlot();
    if (unresolved) {
      pendingRecipients.current[unresolved].input?.focus();
      pushToast({ kind: "error", message: t("compose:invalidRecipient"), durationMs: 3000 });
      return;
    }
    finishing.current = true;
    setBusy(true);
    try {
      const id = await saveDraft();
      const draft = await call("get_draft", { draftId: id });
      await openComposeWindow(savedComposer(draft, state.replyTo));
      closeComposer();
      void queryClient.invalidateQueries({ queryKey: ["threads"] });
      if (state.replyTo) void queryClient.invalidateQueries({ queryKey: ["thread", state.replyTo.threadId] });
    } catch (err) {
      finishing.current = false;
      setBusy(false);
      pushToast({ kind: "error", message: t("compose:windowFailed", { detail: errorMessage(err) }) });
    }
  };
  const showPopOut = canPopOut();
  const popOutButton = showPopOut && (
    <button
      type="button"
      onClick={() => void popOut()}
      title={t("compose:popOutTip")}
      data-testid="compose-pop-out"
      aria-label={t("compose:popOutTip")}
      className="flex shrink-0 items-center text-ink-faint hover:text-ink-muted"
    >
      <Icon name="popOut" size={14} />
    </button>
  );
  const betaPopOutButton = showPopOut && (
    <IconButton
      icon="popOut"
      label={t("compose:popOutTip")}
      onClick={() => void popOut()}
      data-testid="compose-pop-out"
    />
  );

  // From: the account's name and color (as in the account switcher), with the
  // address in the tooltip and the list.
  const fromName = (a: Account) => accountShortName(a, aiSettings?.accountShortNames);
  const fromColor = (a: Account) => accountColor(a, aiSettings?.accountColors);
  const fromAccount = accounts?.find((a) => a.id === accountId);
  const fromTitle = fromAccount
    ? `${t("compose:fromAccount")}: ${fromName(fromAccount)} <${fromAccount.email}>`
    : t("compose:fromAccount");

  // The native select stays (keyboard, a11y, OS list) but sits invisibly over
  // the name + color dot it would otherwise render as a bare address.
  const accountSelect = (
    <label
      title={fromTitle}
      data-testid="from-account"
      className="relative flex min-w-0 shrink cursor-pointer items-center gap-1.5 rounded-control px-1 text-sm text-ink-faint hover:text-ink-muted has-[select:focus-visible]:text-ink has-[select:focus-visible]:ring-2 has-[select:focus-visible]:ring-accent/40"
    >
      {fromAccount && (
        <FromPhotoOrDot
          email={fromAccount.email}
          color={fromColor(fromAccount)}
          photos={aiSettings?.showSenderPhotos ?? true}
        />
      )}
      <span className="min-w-0 truncate">{fromAccount ? fromName(fromAccount) : ""}</span>
      <Icon name="chevronDown" size={12} className="shrink-0" />
      <select
        aria-label={t("compose:fromAccount")}
        value={accountId}
        onChange={(e) => {
          fromPicked.current = true;
          setAccountId(Number(e.target.value));
          markDirty();
        }}
        className="absolute inset-0 size-full cursor-pointer opacity-0"
      >
        {(accounts ?? []).map((a) => {
          const name = fromName(a);
          return (
            <option key={a.id} value={a.id}>
              {name === a.email ? a.email : `${name} (${a.email})`}
            </option>
          );
        })}
      </select>
    </label>
  );

  if (beta) {
    const bodyEmpty = isHtmlEmpty(stripSignature(body));
    // kit Select: Esc closes the open list. Radix doesn't stop the key, so
    // keep it from also reaching the global esc-stack (which would close the
    // composer).
    const betaAccountSelect = (
      <div
        className={`${c.account} ${c.hideLabel}`}
        onKeyDown={(e) => {
          if (e.key === "Escape" && accountMenuOpenRef.current) e.stopPropagation();
        }}
      >
        <KitSelect
          label={t("compose:fromAccount")}
          value={String(accountId)}
          triggerTitle={fromTitle}
          options={(accounts ?? []).map((a) => {
            const name = fromName(a);
            const color = fromColor(a);
            return {
              value: String(a.id),
              label: name,
              detail: name === a.email ? undefined : a.email,
              icon: (
                <FromAvatar
                  name={name}
                  email={a.email}
                  color={color}
                  photos={aiSettings?.showSenderPhotos ?? true}
                  className={c.fromAvatar}
                />
              ),
            };
          })}
          onOpenChange={(open) => {
            // Radix reports the Esc close from a capture listener, before the
            // key bubbles to the wrapper above, so the "open" flag lingers a tick.
            if (open) accountMenuOpenRef.current = true;
            else window.setTimeout(() => (accountMenuOpenRef.current = false), 0);
          }}
          onValueChange={(v) => {
            fromPicked.current = true;
            setAccountId(Number(v));
            markDirty();
          }}
        />
      </div>
    );
    return (
      <div inert={busy} className={inline ? `co-composer co-fade-in ${c.inline}` : `co-composer co-fade-in ${c.page}`}>
        <div className={inline ? c.inlineInner : c.sheet}>
          {!inline && (
            <header className={c.top}>
              <Button
                variant="ghost"
                size="sm"
                icon="chevronLeft"
                className={c.close}
                onClick={() => buildCommandContext().escape()}
              >
                {t("compose:close")}
                <Kbd size="sm">Esc</Kbd>
              </Button>
              <div className={c.grow} />
              {betaPopOutButton}
              {betaAccountSelect}
            </header>
          )}

          <div className={`${c.main} flex min-w-0 flex-col`}>
            {inline && (
              <div className={c.draftHead}>
                <span className={c.draftLabel}>{t("compose:draftLabel")}</span>
                {to.length > 0 && (
                  <span className={c.draftTo}>{t("compose:draftTo", { names: to.map(addressName).join(", ") })}</span>
                )}
                <div className={c.grow} />
                {betaPopOutButton}
                {betaAccountSelect}
              </div>
            )}
            <div className={c.recipients} data-cc-toggle={!(showCc && showBcc) || undefined}>
              <div className={c.recipientsMain}>
                <RecipientRow
                  pendingRecipients={pendingRecipients}
                  onPendingChange={updatePendingRecipient}
                  to={to}
                  setTo={(v) => {
                    setTo(v);
                    markDirty();
                  }}
                  cc={cc}
                  setCc={(v) => {
                    setCc(v);
                    markDirty();
                  }}
                  bcc={bcc}
                  setBcc={(v) => {
                    setBcc(v);
                    markDirty();
                  }}
                  showCc={showCc || cc.length > 0}
                  showBcc={showBcc || bcc.length > 0}
                  revealed={revealed}
                  autoFocusTo={state.mode === "new" || state.mode === "forward"}
                  suggestAccountId={aiSettings?.contactSuggestAllAccounts ? undefined : accountId}
                />
              </div>
              {!(showCc && showBcc) && (
                <span className={c.ccToggle}>
                  {!showCc && cc.length === 0 && (
                    <Button variant="ghost" size="sm" tabIndex={-1} onClick={() => reveal("cc")}>
                      {t("compose:cc")}
                    </Button>
                  )}
                  {!showBcc && bcc.length === 0 && (
                    <Button variant="ghost" size="sm" tabIndex={-1} onClick={() => reveal("bcc")}>
                      {t("compose:bcc")}
                    </Button>
                  )}
                </span>
              )}
            </div>

            {/* Replies keep the derived "Re:" subject out of sight. */}
            {!inline && (
              <div className={`${c.subject} ${c.hideLabel}`}>
                <KitInput
                  label={t("compose:subject")}
                  value={subject}
                  onChange={(e) => {
                    setSubject(e.target.value);
                    markDirty();
                  }}
                  placeholder={t("compose:subject")}
                  spellCheck={false}
                />
              </div>
            )}

            {tuneText != null && (
              <ToneTuner
                key={tuneText}
                text={tuneText}
                model={aiModel ?? ""}
                rewrite={rewriteTone}
                onApply={(text) => {
                  putAiText(text);
                  setTuneText(null);
                }}
                onClose={() => {
                  setTuneText(null);
                  requestAnimationFrame(() => bodyRef.current?.focus());
                }}
              />
            )}

            {aiOpen && (
              <div data-testid="ai-bar" className={`co-fade-in ${c.ai}`}>
                <div className={c.aiHead}>
                  <span className={c.aiTitle}>
                    <span className={c.accentIcon}>
                      <Icon name="sparkle" size={13} />
                    </span>
                    {bodyEmpty ? t("compose:ai.write") : t("compose:ai.edit")}
                  </span>
                  <label className={c.voice} title={t("compose:ai.voiceTip")}>
                    {t("compose:aiVoice")}
                    <KitSwitch
                      checked={voiceOn}
                      onCheckedChange={(v) => setAiVoice(v)}
                      aria-label={t("compose:aiVoice")}
                    />
                  </label>
                </div>
                <div className={`${c.aiText} ${c.hideLabel}`}>
                  <KitTextarea
                    ref={aiInputRef}
                    label={bodyEmpty ? t("compose:ai.write") : t("compose:ai.edit")}
                    rows={2}
                    value={aiInstruction}
                    onChange={(e) => {
                      setAiInstruction(e.target.value);
                      // Auto-grow up to ~6 lines, then scroll.
                      const el = e.currentTarget;
                      el.style.height = "auto";
                      el.style.height = `${Math.min(el.scrollHeight, 160)}px`;
                    }}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" && !e.shiftKey) {
                        e.preventDefault();
                        void runAiDraft(aiInstruction);
                      } else if (e.key === "Escape") {
                        e.preventDefault();
                        e.stopPropagation();
                        setAiOpen(false);
                        requestAnimationFrame(() => bodyRef.current?.focus());
                      }
                    }}
                    disabled={aiPending}
                    placeholder={t("compose:aiPlaceholder")}
                  />
                </div>
                <div className={c.aiFoot}>
                  <span className={c.hint}>{t("compose:ai.hint")}</span>
                  <Button
                    size="sm"
                    variant="primary"
                    icon="sparkle"
                    busy={aiPending}
                    disabled={!aiInstruction.trim()}
                    onClick={() => void runAiDraft(aiInstruction)}
                  >
                    {aiPending ? t("compose:drafting") : t("compose:ai.generate")}
                  </Button>
                </div>
              </div>
            )}

            {aiPrevBody != null && !aiOpen && (
              <div data-testid="ai-result" className={`co-fade-in ${c.aiResult}`}>
                <span className={c.accentIcon}>
                  <Icon name="sparkle" size={12} />
                </span>
                <span className={c.aiResultText}>{t("compose:aiDraftInserted")}</span>
                {aiPending ? (
                  <span className={c.busy}>
                    <Spinner />
                    <span>{t("compose:drafting")}</span>
                  </span>
                ) : (
                  <>
                    <Button size="sm" variant="secondary" icon="check" onClick={acceptAiResult}>
                      {t("compose:ai.accept")}
                    </Button>
                    {aiLastRun && (
                      <Button
                        size="sm"
                        variant="ghost"
                        icon="repeat"
                        onClick={() => void runAiDraft(aiLastRun.instruction, aiLastRun.base)}
                      >
                        {t("compose:ai.retry")}
                      </Button>
                    )}
                    <Button size="sm" variant="ghost" onClick={() => void runAiDraft(AI_REFINE.shorten)}>
                      {t("compose:ai.shorten")}
                    </Button>
                    <Button size="sm" variant="ghost" onClick={() => void runAiDraft(AI_REFINE.lengthen)}>
                      {t("compose:ai.lengthen")}
                    </Button>
                    <Button size="sm" variant="ghost" onClick={() => void runAiDraft(AI_REFINE.improve)}>
                      {t("compose:ai.improve")}
                    </Button>
                    <Button size="sm" variant="ghost" onClick={restorePreviousBody}>
                      {t("compose:restorePrevious")}
                    </Button>
                  </>
                )}
              </div>
            )}

            {aiActions.length > 0 && !aiPending && (
              <div data-testid="ai-actions" className={`co-fade-in ${c.suggestions}`}>
                {aiActions.map((action, i) => {
                  switch (action.kind) {
                    case "create_event": {
                      const prefill = calendarPrefill(action);
                      if (!prefill) return null;
                      const when = new Date(prefill.startsAt).toLocaleString(dateLocale(), {
                        weekday: "short",
                        month: "short",
                        day: "numeric",
                        ...(action.allDay ? {} : { hour: "numeric", minute: "2-digit" }),
                      });
                      return (
                        <button
                          key={i}
                          type="button"
                          onClick={() => createSuggestedEvent(action)}
                          title={t("compose:ai.addToCalendarTip")}
                          className={c.suggestion}
                        >
                          <Icon name="calendar" size={12} />
                          <span>{t("compose:ai.addToCalendar")}</span>
                          <span className={c.suggestionMeta}>
                            {action.title} · {when}
                          </span>
                        </button>
                      );
                    }
                  }
                })}
                <Button size="sm" variant="ghost" onClick={() => setAiActions([])}>
                  {t("compose:ai.dismiss")}
                </Button>
              </div>
            )}

            {(attachments.length > 0 || offerForwardFiles) && (
              <div data-testid="attachment-chips" className={c.files}>
                {offerForwardFiles && (
                  <Checkbox
                    checked={includeForwardFiles}
                    onChange={toggleForwardFiles}
                    label={t("compose:forwardIncludeFiles", { count: forwardFileCount })}
                  />
                )}
                {includeForwardFiles && forwardPending > 0 && (
                  <span className={`${c.file} ${c.filePending}`}>
                    <Spinner />
                    {t("compose:forwardAttachingCount", { count: forwardPending })}
                  </span>
                )}
                {attachments.map((a) => (
                  <span key={a.filePath} className={c.file} title={a.filePath}>
                    <span className={c.fileIcon}>
                      <Icon name="paperclip" size={12} />
                    </span>
                    <span className={c.fileName}>{a.filename}</span>
                    <button
                      type="button"
                      className={c.remove}
                      onClick={() => removeAttachment(a.filePath)}
                      aria-label={t("compose:removeNamed", { name: a.filename })}
                    >
                      <Icon name="close" size={12} />
                    </button>
                  </span>
                ))}
              </div>
            )}

            <RichBody
              ref={bodyRef}
              value={body}
              onChange={(html) => {
                setBody(html);
                markDirty();
              }}
              placeholder={t("compose:bodyPlaceholder", { mod: MOD_LABEL })}
              minHeightClass={inline ? "min-h-[140px]" : IS_COMPOSE_WINDOW ? "min-h-[120px]" : "min-h-[320px]"}
              expandShortcut={expandShortcut}
              onMention={addMention}
            />

            {(state.mode === "reply" || state.mode === "reply_all") &&
            state.replyTo &&
            aiModel != null &&
            draftPanelOpen &&
            tuneText == null &&
            (bodyEmpty || draftActive) ? (
              <AiReplyDraft
                threadId={state.replyTo.threadId}
                replyToMessageId={state.replyTo.id}
                senderName={(() => {
                  const account = accounts?.find((a) => a.id === accountId);
                  return account ? (account.displayName ?? account.email) : null;
                })()}
                hasSignature={(activeSig?.html ?? "").trim() !== ""}
                voice={voiceOn}
                model={aiModel}
                suggestions={quickReplies}
                onInsert={insertAiReply}
                onClose={() => setDraftPanelOpen(false)}
                onActiveChange={setDraftActive}
              />
            ) : (
              (state.mode === "reply" || state.mode === "reply_all") &&
              aiModel == null &&
              quickRepliesFallback &&
              bodyEmpty && (
                <div className={c.quick} data-testid="quick-replies">
                  {[t("compose:quickReply1"), t("compose:quickReply2"), t("compose:quickReply3")].map((q, i) => (
                    <button
                      key={q}
                      type="button"
                      style={{ animationDelay: `${(i + 1) * 60}ms` }}
                      className={`co-chip-pop ${c.quickChip}`}
                      onClick={() => {
                        markDirty();
                        bodyRef.current?.insertText(q);
                      }}
                    >
                      {q}
                    </button>
                  ))}
                </div>
              )
            )}

            {init.quote && !quoteRemoved && (
              <div className={c.quoteWrap}>
                {!quoteOpen ? (
                  <button
                    type="button"
                    className={c.dots}
                    title={t("compose:showQuoted")}
                    aria-label={t("compose:showQuoted")}
                    onClick={() => setQuoteOpen(true)}
                  >
                    <Icon name="dots" size={16} filled />
                  </button>
                ) : (
                  <div className={`co-fade-in ${c.quote}`}>
                    <div className={c.quoteHead}>
                      <span className={c.quoteTitle}>{t("compose:quotedLabel")}</span>
                      <div className={c.grow} />
                      <button type="button" className={c.textButton} onClick={() => setQuoteOpen(false)}>
                        {t("compose:hideQuoted")}
                      </button>
                      <button
                        type="button"
                        className={`${c.textButton} ${c.textButtonDanger}`}
                        onClick={() => {
                          setQuoteRemoved(true);
                          markDirty();
                        }}
                      >
                        {t("compose:removeQuoted")}
                      </button>
                    </div>
                    <pre className={c.quoteText}>{stripQuoteMarkers(init.quote)}</pre>
                  </div>
                )}
              </div>
            )}
          </div>

          <div className={c.foot}>
            <Button variant="primary" onClick={() => void doSend()} disabled={busy} title={sendKeys || undefined}>
              {planned ? t("compose:schedule") : t("compose:send")}
            </Button>
            <SendLaterButton
              planned={planned}
              disabled={busy}
              title={withShortcut(t("compose:sendLater"), hint("send-later"))}
              onOpen={() => setSendLaterOpen(true)}
              onClear={() => {
                setPlanned(null);
                markDirty();
              }}
              labelClassName={c.footLabel}
            />
            <FollowUpButton
              at={followUpAt}
              disabled={busy}
              onOpen={() => setFollowUpOpen(true)}
              onClear={() => setFollowUpAt(null)}
              labelClassName={c.footLabel}
            />
            {canTrack && (
              <TrackOpensButton
                on={tracked}
                disabled={busy}
                onToggle={toggleTracking}
                labelClassName={c.footLabel}
              />
            )}
            <Button
              variant="ghost"
              icon="paperclip"
              onClick={() => void attachFiles()}
              aria-label={t("compose:attach")}
              title={withShortcut(t("compose:attach"), hint("attach-files"))}
            >
              {/* Makes room for the eye, so Discard stays on this line. */}
              <span className={canTrack ? c.footLabel : undefined}>{t("compose:attach")}</span>
            </Button>
            <Button
              variant="ghost"
              icon="sparkle"
              onClick={() => void runProofread()}
              busy={proofPending}
              disabled={bodyEmpty}
              title={withShortcut(t("compose:proofread"), hint("ai-proofread"))}
            >
              {t("compose:proofread")}
            </Button>
            <Button
              variant="ghost"
              icon="sparkle"
              aria-pressed={tuneText != null}
              disabled={bodyEmpty}
              title={t("compose:tone.openTip")}
              onClick={() => (tuneText != null ? setTuneText(null) : openToneTuner())}
            >
              {t("compose:tone.open")}
            </Button>
            {meetingProviders.length > 0 && (
              <Button
                variant="ghost"
                icon="video"
                onClick={() => setMeetingOpen(true)}
                aria-label={meetingLabel}
                title={t("compose:meeting.tip")}
              >
                <span className={canTrack ? c.footLabel : undefined}>{meetingLabel}</span>
              </Button>
            )}
            {sendHints && (
              <span className={c.footHint} title={sendHints}>
                {sendHints}
              </span>
            )}
            <div className={c.grow} />
            {/* Left of the buttons: the slot keeps its width while empty, so
                Discard stays at the edge and nothing moves as autosave runs. */}
            <SaveStatus dirty={composerDirty} saved={savedAt != null} className={c.saved} />
            <Button
              variant="ghost"
              icon="trash"
              onClick={() => set({ composerConfirmOpen: true })}
              title={withShortcut(t("compose:discardDraft"), hint("discard-draft"))}
            >
              {t("compose:discard")}
            </Button>
            {!state.initial && accountSigs.length > 0 && (
              <Button
                variant="ghost"
                aria-haspopup="menu"
                aria-expanded={signatureMenu != null}
                title={t("compose:signature.label")}
                data-testid="signature-picker"
                onClick={(e) => {
                  const r = e.currentTarget.getBoundingClientRect();
                  setSignatureMenu(signatureMenu ? null : { x: r.left, y: r.bottom + 4 });
                }}
              >
                {t("compose:signature.trigger", { name: activeSig?.name ?? t("compose:signature.none") })}
                <Icon name="chevronDown" size={12} />
              </Button>
            )}
            {signatureMenu && (
              <Popover x={signatureMenu.x} y={signatureMenu.y} onClose={() => setSignatureMenu(null)}>
                {accountSigs.map((sig) => (
                  <MenuItem
                    key={sig.id}
                    label={sig.name}
                    active={activeSig?.id === sig.id}
                    icon={<SigCheck on={activeSig?.id === sig.id} />}
                    onClick={() => {
                      setManualSigId(sig.id);
                      setSignatureMenu(null);
                      markDirty();
                    }}
                  />
                ))}
                <MenuDivider />
                <MenuItem
                  label={t("compose:signature.none")}
                  active={!activeSig}
                  icon={<SigCheck on={!activeSig} />}
                  onClick={() => {
                    setManualSigId(null);
                    setSignatureMenu(null);
                    markDirty();
                  }}
                />
              </Popover>
            )}
          </div>

          {confirmOpen && (
            <div className={`co-fade-in ${c.scrim}`}>
              <div className={c.confirm} role="alertdialog" aria-label={t("compose:keepDraft")}>
                <span className={c.confirmText}>{t("compose:keepDraft")}</span>
                <div className={c.confirmActions}>
                  <Button ref={confirmPrimaryRef} variant="primary" onClick={() => void saveAndClose()}>
                    <KeyLabel label={confirmLabels[0]} hotkey={confirmKeys[0]} />
                  </Button>
                  <Button variant="danger" onClick={() => void discard()}>
                    <KeyLabel label={confirmLabels[1]} hotkey={confirmKeys[1]} />
                  </Button>
                  <Button onClick={() => set({ composerConfirmOpen: false })}>
                    <KeyLabel label={confirmLabels[2]} hotkey={confirmKeys[2]} />
                  </Button>
                </div>
              </div>
            </div>
          )}

          {dragOver && (
            <div className={`co-fade-in ${c.drop}`}>
              <span className={c.dropLabel}>{t("compose:dropToAttach")}</span>
            </div>
          )}

          {meetingDialog}
          {sendLaterOpen && (
            <TimePopover
              title={t("compose:sendLater")}
              verb={t("compose:send")}
              note={sendLaterNote}
              onClose={() => setSendLaterOpen(false)}
              extra={laterOptions}
              onPick={pickSendLater}
            />
          )}
          {followUpOpen && (
            <TimePopover
              title={t("compose:followUp.title")}
              verb={t("compose:followUp.verb")}
              note={t("compose:followUp.note")}
              onClose={() => setFollowUpOpen(false)}
              onPick={(at) => {
                setFollowUpOpen(false);
                setFollowUpAt(at);
              }}
            />
          )}

          {snippetOpen && (
            <SnippetPicker
              snippets={snippets ?? []}
              onClose={() => setSnippetOpen(false)}
              onPick={insertSnippet}
              onSaveCurrent={bodyEmpty ? undefined : () => void saveAsSnippet()}
            />
          )}

          {availabilityOpen && (
            <AvailabilityPicker
              onClose={() => useUi.getState().set({ availabilityOpen: false })}
              onInsert={(html) => {
                markDirty();
                requestAnimationFrame(() => bodyRef.current?.insertHtml(html));
              }}
            />
          )}
        </div>
      </div>
    );
  }

  return (
    <div
      inert={busy}
      className={
        inline
          ? "co-composer co-fade-in border border-hairline bg-bg1"
          : "co-composer co-fade-in min-h-0 flex-1 overflow-y-auto px-6 pt-6 pb-24"
      }
      style={inline ? { boxShadow: "var(--elev-card)" } : undefined}
    >
      {/* New messages float as a card on the canvas, matching the inline reply composer. */}
      <div
        className={
          inline
            ? "relative flex w-full flex-col px-5 py-4"
            : "relative mx-auto flex w-full max-w-[860px] flex-col rounded-xl border border-hairline bg-bg1 px-7 pt-5 pb-4"
        }
        style={inline ? undefined : { boxShadow: "var(--elev-card)" }}
      >
        {!inline && (
          <header className="co-hairline-b -mx-7 mb-2 flex items-center justify-between gap-4 px-7 pb-3">
            <button
              className="flex items-center gap-1.5 text-sm text-ink-faint hover:text-ink-muted"
              onClick={() => buildCommandContext().escape()}
            >
              ← {t("compose:close")}
              <kbd className="co-kbd !text-2xs">Esc</kbd>
            </button>
            <div className="flex min-w-0 items-center gap-3">
              {popOutButton}
              {accountSelect}
            </div>
          </header>
        )}

        {/* fields */}
        <div className="flex flex-col">
          {inline && (
            <div className="flex items-baseline gap-1.5 pb-1.5">
              {/* Superhuman-style draft header: green "Draft" + muted recipients. */}
              <span className="shrink-0 whitespace-nowrap text-md font-semibold text-ok">{t("compose:draftLabel")}</span>
              {to.length > 0 && (
                <span className="min-w-0 truncate text-md text-ink-muted">
                  {t("compose:draftTo", { names: to.map(addressName).join(", ") })}
                </span>
              )}
              <div className="grow" />
              {popOutButton}
              {accountSelect}
            </div>
          )}
          <div className="flex items-start gap-2">
            <div className="min-w-0 flex-1">
              <RecipientRow
                pendingRecipients={pendingRecipients}
                onPendingChange={updatePendingRecipient}
                to={to}
                setTo={(v) => {
                  setTo(v);
                  markDirty();
                }}
                cc={cc}
                setCc={(v) => {
                  setCc(v);
                  markDirty();
                }}
                bcc={bcc}
                setBcc={(v) => {
                  setBcc(v);
                  markDirty();
                }}
                showCc={showCc || cc.length > 0}
                showBcc={showBcc || bcc.length > 0}
                revealed={revealed}
                autoFocusTo={state.mode === "new" || state.mode === "forward"}
                suggestAccountId={aiSettings?.contactSuggestAllAccounts ? undefined : accountId}
              />
            </div>
            {!(showCc && showBcc) && (
              <span className="mt-2 flex shrink-0 gap-2">
                {!showCc && cc.length === 0 && (
                  <button className="text-xs text-ink-faint hover:text-accent" tabIndex={-1} onClick={() => reveal("cc")}>
                    {t("compose:cc")}
                  </button>
                )}
                {!showBcc && bcc.length === 0 && (
                  <button className="text-xs text-ink-faint hover:text-accent" tabIndex={-1} onClick={() => reveal("bcc")}>
                    {t("compose:bcc")}
                  </button>
                )}
              </span>
            )}
          </div>

          {/* Replies keep the derived "Re:" subject out of sight (thread title
              already shows it); new messages get the subject as the big title. */}
          {!inline && (
            <input
              value={subject}
              onChange={(e) => {
                setSubject(e.target.value);
                markDirty();
              }}
              placeholder={t("compose:subject")}
              className="co-hairline-b w-full bg-transparent py-3 text-lg font-semibold tracking-tight text-ink outline-none placeholder:font-normal placeholder:text-ink-faint"
              spellCheck={false}
            />
          )}

          {aiOpen && (
            <div data-testid="ai-bar" className="co-fade-in my-2">
              {/* Stacked prompt box (Superhuman "Write a draft"): badge + voice
                  on top, a roomy auto-growing prompt, hints + Generate below. */}
              <AiSurface className="flex flex-col gap-2 px-4 pt-3 pb-2.5 shadow-elev-1">
                <div className="flex items-center justify-between gap-3">
                  <AiBadge
                    className="text-sm"
                    label={
                      isHtmlEmpty(stripSignature(body)) ? t("compose:ai.write") : t("compose:ai.edit")
                    }
                  />
                  <button
                    type="button"
                    onClick={() => setAiVoice(!voiceOn)}
                    title={t("compose:ai.voiceTip")}
                    aria-pressed={voiceOn}
                    className={`shrink-0 rounded-full border px-2.5 py-0.5 text-xs transition-colors ${
                      voiceOn
                        ? "co-ai-fill border-transparent text-ink"
                        : "border-hairline text-ink-faint hover:text-ink-muted"
                    }`}
                  >
                    {t("compose:aiVoice")}
                  </button>
                </div>
                <textarea
                  ref={aiInputRef}
                  rows={2}
                  value={aiInstruction}
                  onChange={(e) => {
                    setAiInstruction(e.target.value);
                    // Auto-grow up to ~6 lines, then scroll.
                    const el = e.currentTarget;
                    el.style.height = "auto";
                    el.style.height = `${Math.min(el.scrollHeight, 160)}px`;
                  }}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && !e.shiftKey) {
                      e.preventDefault();
                      void runAiDraft(aiInstruction);
                    } else if (e.key === "Escape") {
                      e.preventDefault();
                      e.stopPropagation();
                      setAiOpen(false);
                      requestAnimationFrame(() => bodyRef.current?.focus());
                    }
                  }}
                  disabled={aiPending}
                  placeholder={t("compose:aiPlaceholder")}
                  className="min-h-[52px] w-full resize-none bg-transparent text-md leading-relaxed text-ink outline-none placeholder:text-ink-faint disabled:opacity-60"
                />
                <div className="flex items-center justify-between gap-3">
                  <span className="text-xs text-ink-faint">{t("compose:ai.hint")}</span>
                  <Button
                    size="sm"
                    variant="ai"
                    busy={aiPending}
                    disabled={!aiInstruction.trim()}
                    onClick={() => void runAiDraft(aiInstruction)}
                  >
                    {aiPending ? t("compose:drafting") : t("compose:ai.generate")}
                  </Button>
                </div>
              </AiSurface>
            </div>
          )}

          {aiPrevBody != null && !aiOpen && (
            <div
              data-testid="ai-result"
              className="co-fade-in flex flex-wrap items-center gap-1.5 py-1.5 text-xs text-ink-faint"
            >
              <AiSparkle size={12} />
              <span className="mr-1">{t("compose:aiDraftInserted")}</span>
              {aiPending ? (
                <span className="co-ai-icon inline-flex items-center gap-1.5">
                  <Spinner />
                  <span className="text-ink-faint">{t("compose:drafting")}</span>
                </span>
              ) : (
                <>
                  <Button size="sm" variant="secondary" icon="check" onClick={acceptAiResult}>
                    {t("compose:ai.accept")}
                  </Button>
                  {aiLastRun && (
                    <Button
                      size="sm"
                      variant="ghost"
                      icon="repeat"
                      onClick={() => void runAiDraft(aiLastRun.instruction, aiLastRun.base)}
                    >
                      {t("compose:ai.retry")}
                    </Button>
                  )}
                  <Button size="sm" variant="ghost" onClick={() => void runAiDraft(AI_REFINE.shorten)}>
                    {t("compose:ai.shorten")}
                  </Button>
                  <Button size="sm" variant="ghost" onClick={() => void runAiDraft(AI_REFINE.lengthen)}>
                    {t("compose:ai.lengthen")}
                  </Button>
                  <Button size="sm" variant="ghost" onClick={() => void runAiDraft(AI_REFINE.improve)}>
                    {t("compose:ai.improve")}
                  </Button>
                  <Button size="sm" variant="ghost" onClick={restorePreviousBody}>
                    {t("compose:restorePrevious")}
                  </Button>
                </>
              )}
            </div>
          )}

          {aiActions.length > 0 && !aiPending && (
            <div data-testid="ai-actions" className="co-fade-in flex flex-wrap items-center gap-1.5 py-1 text-xs">
              {aiActions.map((action, i) => {
                switch (action.kind) {
                  case "create_event": {
                    const prefill = calendarPrefill(action);
                    if (!prefill) return null;
                    const when = new Date(prefill.startsAt).toLocaleString(dateLocale(), {
                      weekday: "short",
                      month: "short",
                      day: "numeric",
                      ...(action.allDay ? {} : { hour: "numeric", minute: "2-digit" }),
                    });
                    return (
                      <button
                        key={i}
                        type="button"
                        onClick={() => createSuggestedEvent(action)}
                        title={t("compose:ai.addToCalendarTip")}
                        className="co-ai-fill inline-flex items-center gap-1.5 rounded-full px-2.5 py-1 text-ink transition-opacity hover:opacity-90"
                      >
                        <Icon name="calendar" size={12} />
                        <span>{t("compose:ai.addToCalendar")}</span>
                        <span className="text-ink-muted">
                          {action.title} · {when}
                        </span>
                      </button>
                    );
                  }
                }
              })}
              <button
                type="button"
                onClick={() => setAiActions([])}
                className="px-1 text-ink-faint hover:text-ink-muted"
              >
                {t("compose:ai.dismiss")}
              </button>
            </div>
          )}

          {(attachments.length > 0 || offerForwardFiles) && (
            <div data-testid="attachment-chips" className="flex flex-wrap items-center gap-2 py-2">
              {offerForwardFiles && (
                <div className="text-xs [&_.text-base]:text-xs [&_.text-base]:text-ink-muted">
                  <Checkbox
                    checked={includeForwardFiles}
                    onChange={toggleForwardFiles}
                    label={t("compose:forwardIncludeFiles", { count: forwardFileCount })}
                  />
                </div>
              )}
              {includeForwardFiles && forwardPending > 0 && (
                <span className="co-chip text-ink-faint">
                  <Icon name="paperclip" size={11} />
                  {t("compose:forwardAttachingCount", { count: forwardPending })}
                </span>
              )}
              {attachments.map((a) => (
                <span key={a.filePath} className="co-chip" title={a.filePath}>
                  <Icon name="paperclip" size={11} />
                  {a.filename}
                  <button
                    className="ml-0.5 rounded px-0.5 text-ink-faint hover:text-danger"
                    onClick={() => removeAttachment(a.filePath)}
                    aria-label={t("compose:removeNamed", { name: a.filename })}
                  >
                    ×
                  </button>
                </span>
              ))}
            </div>
          )}

          <RichBody
            ref={bodyRef}
            value={body}
            onChange={(html) => {
              setBody(html);
              markDirty();
            }}
            placeholder={t("compose:bodyPlaceholder", { mod: MOD_LABEL })}
            minHeightClass={inline ? "min-h-[140px]" : "min-h-[320px]"}
            expandShortcut={expandShortcut}
            onMention={addMention}
          />

          {(state.mode === "reply" || state.mode === "reply_all") &&
            (quickReplies?.length || quickRepliesFallback) &&
            isHtmlEmpty(stripSignature(body)) && (
              <div
                className="flex flex-wrap items-center gap-2 pb-3"
                data-testid="quick-replies"
              >
                {quickReplies?.length ? <AiSparkle size={13} className="co-chip-pop" /> : null}
                {(
                  quickReplies?.length ? quickReplies : [
                    t("compose:quickReply1"),
                    t("compose:quickReply2"),
                    t("compose:quickReply3"),
                  ]
                ).map((s, i) => (
                  <button
                    key={s}
                    style={{ animationDelay: `${(i + 1) * 60}ms` }}
                    disabled={aiPending}
                    className="co-chip-pop rounded-full border border-hairline bg-bg0 px-3 py-1 text-sm text-ink-muted hover:border-hairline-strong hover:bg-bg2 hover:text-ink"
                    onClick={() => {
                      // An AI option is the gist of a reply: write the full
                      // email (greeting and all) from it. Static chips insert as is.
                      if (quickReplies?.length) {
                        void runAiDraft(`Write the reply. The gist the user picked: "${s}". Turn it into a complete email.`);
                        return;
                      }
                      markDirty();
                      bodyRef.current?.insertText(s);
                    }}
                  >
                    {s}
                  </button>
                ))}
              </div>
            )}

          {init.quote && !quoteRemoved && (
            <div className="pb-3">
              {!quoteOpen ? (
                <button
                  className="rounded-control border border-hairline bg-bg2 px-2.5 pb-1 text-md leading-[10px] tracking-widest text-ink-faint hover:text-ink"
                  title={t("compose:showQuoted")}
                  aria-label={t("compose:showQuoted")}
                  onClick={() => setQuoteOpen(true)}
                >
                  ⋯
                </button>
              ) : (
                <div className="co-fade-in rounded-control border-l-2 border-hairline-strong bg-bg0/60 px-3 py-2">
                  <div className="mb-1 flex items-center gap-3 text-xs text-ink-faint">
                    <span className="font-semibold tracking-wide uppercase">
                      {t("compose:quotedLabel")}
                    </span>
                    <div className="grow" />
                    <button className="hover:text-ink" onClick={() => setQuoteOpen(false)}>
                      {t("compose:hideQuoted")}
                    </button>
                    <button
                      className="hover:text-danger"
                      onClick={() => {
                        setQuoteRemoved(true);
                        markDirty();
                      }}
                    >
                      {t("compose:removeQuoted")}
                    </button>
                  </div>
                  <pre className="max-h-44 overflow-y-auto font-sans text-sm leading-relaxed whitespace-pre-wrap text-ink-faint">
                    {stripQuoteMarkers(init.quote)}
                  </pre>
                </div>
              )}
            </div>
          )}
        </div>

        {/* footer */}
        <div className="mt-1 flex min-w-0 shrink-0 flex-wrap items-center gap-x-1 gap-y-2 border-t border-hairline pt-3">
          <Button variant="primary" className="me-2 px-4" onClick={() => void doSend()} disabled={busy}>
            {planned ? t("compose:schedule") : t("compose:send")}
          </Button>
          <SendLaterButton
            planned={planned}
            disabled={busy}
            title={withShortcut(t("compose:sendLater"), hint("send-later"))}
            onOpen={() => setSendLaterOpen(true)}
            onClear={() => {
              setPlanned(null);
              markDirty();
            }}
          />
          <FollowUpButton
            at={followUpAt}
            disabled={busy}
            onOpen={() => setFollowUpOpen(true)}
            onClear={() => setFollowUpAt(null)}
          />
          {canTrack && (
            <TrackOpensButton on={tracked} disabled={busy} onToggle={toggleTracking} labelClassName="sr-only" />
          )}
          <Button
            variant="ghost"
            icon="paperclip"
            onClick={() => void attachFiles()}
            title={withShortcut(t("compose:attach"), hint("attach-files"))}
          >
            {t("compose:attach")}
          </Button>
          <Button
            variant="ghost"
            icon="sparkle"
            onClick={() => void runProofread()}
            busy={proofPending}
            disabled={isHtmlEmpty(stripSignature(body))}
            title={withShortcut(t("compose:proofread"), hint("ai-proofread"))}
          >
            {t("compose:proofread")}
          </Button>
          {meetingProviders.length > 0 && (
            <Button
              variant="ghost"
              icon="video"
              onClick={() => setMeetingOpen(true)}
              aria-label={meetingLabel}
              title={t("compose:meeting.tip")}
            >
              {/* Makes room for the eye, so Discard stays on this line. */}
              <span className={canTrack ? "sr-only" : undefined}>{meetingLabel}</span>
            </Button>
          )}
          {sendHints && (
            // One line that drops whole hints, never half of one, when the
            // footer runs out of room: inline blocks wrap out of sight onto a
            // hidden second line, and the empty first one lets even the first
            // hint go (a line always keeps at least one item).
            <span className="block h-4 min-w-0 flex-1 basis-0 overflow-hidden pe-1 text-xs leading-4 text-ink-faint" title={sendHints}>
              <span aria-hidden className="inline-block w-0" />
              {sendHints.split(" · ").map((part, i) => (
                <Fragment key={part}>
                  {" "}
                  <span className="inline-block whitespace-nowrap">
                    {i > 0 && "· "}
                    {part}
                  </span>
                </Fragment>
              ))}
            </span>
          )}
          <div className="grow" />
          <SaveStatus dirty={composerDirty} saved={savedAt != null} className="text-xs text-ink-faint" />
          <Button
            variant="ghost"
            icon="trash"
            onClick={() => set({ composerConfirmOpen: true })}
            title={withShortcut(t("compose:discardDraft"), hint("discard-draft"))}
          >
            {t("compose:discard")}
          </Button>
          {!state.initial && accountSigs.length > 0 && (
            <button
              type="button"
              aria-haspopup="menu"
              aria-expanded={signatureMenu != null}
              title={t("compose:signature.label")}
              data-testid="signature-picker"
              onClick={(e) => {
                const r = e.currentTarget.getBoundingClientRect();
                setSignatureMenu(signatureMenu ? null : { x: r.left, y: r.bottom + 4 });
              }}
              className="flex shrink-0 items-center gap-1 rounded-control px-1.5 py-0.5 text-xs whitespace-nowrap text-ink-faint hover:bg-bg2 hover:text-ink-muted"
            >
              {t("compose:signature.trigger", {
                name: activeSig?.name ?? t("compose:signature.none"),
              })}
              <Icon name="chevronDown" size={12} />
            </button>
          )}
          {signatureMenu && (
            <Popover x={signatureMenu.x} y={signatureMenu.y} onClose={() => setSignatureMenu(null)}>
              {accountSigs.map((s) => (
                <MenuItem
                  key={s.id}
                  label={s.name}
                  active={activeSig?.id === s.id}
                  icon={<SigCheck on={activeSig?.id === s.id} />}
                  onClick={() => {
                    setManualSigId(s.id);
                    setSignatureMenu(null);
                    markDirty();
                  }}
                />
              ))}
              <MenuDivider />
              <MenuItem
                label={t("compose:signature.none")}
                active={!activeSig}
                icon={<SigCheck on={!activeSig} />}
                onClick={() => {
                  setManualSigId(null);
                  setSignatureMenu(null);
                  markDirty();
                }}
              />
            </Popover>
          )}
        </div>

        {/* discard / save confirm */}
        {confirmOpen && (
          <div className="co-fade-in absolute inset-0 z-10 flex items-center justify-center rounded-card bg-bg0/70 backdrop-blur-[2px]">
            <div className="flex flex-col items-center gap-3 rounded-card border border-hairline bg-bg1 px-6 py-5 shadow-elev-2">
              <span className="text-base text-ink">{t("compose:keepDraft")}</span>
              <div className="flex gap-2">
                <Button ref={confirmPrimaryRef} variant="primary" onClick={() => void saveAndClose()}>
                  <KeyLabel label={confirmLabels[0]} hotkey={confirmKeys[0]} />
                </Button>
                <Button variant="danger" onClick={() => void discard()}>
                  <KeyLabel label={confirmLabels[1]} hotkey={confirmKeys[1]} />
                </Button>
                <Button onClick={() => set({ composerConfirmOpen: false })}>
                  <KeyLabel label={confirmLabels[2]} hotkey={confirmKeys[2]} />
                </Button>
              </div>
            </div>
          </div>
        )}

        {dragOver && (
          <div className="co-fade-in pointer-events-none absolute inset-0 z-10 flex items-center justify-center rounded-card border-2 border-dashed border-accent bg-accent/10">
            <span className="rounded-control bg-bg1 px-3.5 py-1.5 text-base font-medium text-accent shadow-elev-2">
              {t("compose:dropToAttach")}
            </span>
          </div>
        )}

      {meetingDialog}
      {sendLaterOpen && (
        <TimePopover
          title={t("compose:sendLater")}
          verb={t("compose:send")}
          note={sendLaterNote}
          onClose={() => setSendLaterOpen(false)}
          extra={laterOptions}
          onPick={pickSendLater}
        />
      )}
      {followUpOpen && (
        <TimePopover
          title={t("compose:followUp.title")}
          verb={t("compose:followUp.verb")}
          note={t("compose:followUp.note")}
          onClose={() => setFollowUpOpen(false)}
          onPick={(at) => {
            setFollowUpOpen(false);
            setFollowUpAt(at);
          }}
        />
      )}

      {snippetOpen && (
        <SnippetPicker
          snippets={snippets ?? []}
          onClose={() => setSnippetOpen(false)}
          onPick={insertSnippet}
          onSaveCurrent={isHtmlEmpty(stripSignature(body)) ? undefined : () => void saveAsSnippet()}
        />
      )}

      {availabilityOpen && (
        <AvailabilityPicker
          onClose={() => useUi.getState().set({ availabilityOpen: false })}
          onInsert={(html) => {
            markDirty();
            requestAnimationFrame(() => bodyRef.current?.insertHtml(html));
          }}
        />
      )}
      </div>
    </div>
  );
}

function RecipientRow(props: {
  pendingRecipients: React.RefObject<PendingRecipients>;
  onPendingChange: (slot: RecipientSlot, value: string) => void;
  to: Address[];
  setTo: (v: Address[]) => void;
  cc: Address[];
  setCc: (v: Address[]) => void;
  bcc: Address[];
  setBcc: (v: Address[]) => void;
  showCc: boolean;
  showBcc: boolean;
  /** The field a Cc / Bcc button just revealed; it takes focus. */
  revealed: "cc" | "bcc" | null;
  autoFocusTo: boolean;
  /** Scope contact autocomplete to this account; undefined shows all accounts. */
  suggestAccountId?: number;
}) {
  const { t } = useTranslation();
  const { drag, start } = useRecipientDrag((email, from, to) => {
    const next = moveRecipient({ to: props.to, cc: props.cc, bcc: props.bcc }, email, from, to);
    if (next?.to) props.setTo(next.to);
    if (next?.cc) props.setCc(next.cc);
    if (next?.bcc) props.setBcc(next.bcc);
  });
  const dragProps = (slot: RecipientSlot) => ({
    slot,
    onPendingChange: (value: string) => props.onPendingChange(slot, value),
    registerInput: (node: HTMLInputElement | null) => { props.pendingRecipients.current[slot].input = node; },
    dropTarget: drag?.over === slot,
    dragging: drag?.from === slot ? drag.address.email : null,
    onChipPointerDown: (e: PointerEvent, address: Address) => start(e, address, slot),
  });

  // #188: while you write, the filled fields fold into one line ("To Ana,
  // Ben · Cc Cleo"); clicking it, or tabbing to it, opens them again. A
  // reply starts folded, new mail starts open on To.
  const hasRecipients = props.to.length + props.cc.length + props.bcc.length > 0;
  const [folded, setFolded] = useState(!props.autoFocusTo && hasRecipients);
  const [focusTo, setFocusTo] = useState(false);
  useEffect(() => {
    if (props.revealed) setFolded(false);
  }, [props.revealed]);
  if (folded && hasRecipients && !drag) {
    const part = (label: string, list: Address[]) =>
      list.length > 0 && (
        <span className="flex min-w-0 items-baseline gap-1">
          <span className="shrink-0 text-ink-faint">{label}</span>
          <span className="min-w-0 truncate text-ink">{list.map(addressName).join(", ")}</span>
        </span>
      );
    return (
      <button
        type="button"
        data-testid="recipients-summary"
        data-recipients-summary=""
        className="flex h-[var(--control-height-md,2.25rem)] w-full min-w-0 items-center gap-3 overflow-hidden rounded-control px-2 text-left text-sm hover:bg-bg2"
        title={t("compose:editRecipients")}
        onClick={() => {
          setFocusTo(true);
          setFolded(false);
        }}
        onFocus={() => {
          setFocusTo(true);
          setFolded(false);
        }}
      >
        {part(t("compose:to"), props.to)}
        {part(t("compose:cc"), props.cc)}
        {part(t("compose:bcc"), props.bcc)}
      </button>
    );
  }
  return (
    <div
      className="contents"
      onBlur={(e) => {
        // Fold once focus moves on to another control (the subject, the
        // body): not between fields, and not when the window loses focus.
        const next = e.relatedTarget as Node | null;
        if (next == null || e.currentTarget.contains(next) ||
            Object.values(props.pendingRecipients.current).some((entry) => entry.text.trim())) return;
        setFocusTo(false);
        setFolded(true);
      }}
    >
      <RecipientField {...dragProps("to")} label={t("compose:to")} value={props.to} onChange={props.setTo} autoFocus={props.autoFocusTo || focusTo} accountId={props.suggestAccountId} />
      {/* A drag reveals the hidden fields so they can take the drop. */}
      {(props.showCc || drag) && (
        <RecipientField
          {...dragProps("cc")}
          label={t("compose:cc")}
          value={props.cc}
          onChange={props.setCc}
          autoFocus={props.revealed === "cc"}
          accountId={props.suggestAccountId}
        />
      )}
      {(props.showBcc || drag) && (
        <RecipientField
          {...dragProps("bcc")}
          label={t("compose:bcc")}
          value={props.bcc}
          onChange={props.setBcc}
          autoFocus={props.revealed === "bcc"}
          accountId={props.suggestAccountId}
        />
      )}
      {drag &&
        createPortal(
          <div
            className="pointer-events-none fixed z-50 max-w-60 truncate rounded-control border border-hairline bg-bg1 px-2.5 py-1 text-sm text-ink shadow-elev-2"
            style={{ left: drag.x + 12, top: drag.y + 12 }}
          >
            {addressName(drag.address)}
          </div>,
          document.body,
        )}
    </div>
  );
}

/** The draft's save state ("Unsaved" / "Draft saved"). Both labels share one
 *  grid cell and only the current one is visible, so the slot is always as
 *  wide as the longer label in the active language: the Discard and signature
 *  buttons beside it stay put while autosave flips the text. */
function SaveStatus({ dirty, saved, className }: { dirty: boolean; saved: boolean; className: string }) {
  const { t } = useTranslation();
  const current = dirty ? "unsaved" : saved ? "saved" : null;
  return (
    <span className={`${c.saveSlot} ${className}`} data-testid="save-status">
      <span data-on={current === "unsaved" || undefined}>{t("compose:unsaved")}</span>
      <span data-on={current === "saved" || undefined}>{t("compose:draftSaved")}</span>
    </span>
  );
}

/** Leading check for the current choice in the signature menu; a same-width
 *  blank keeps the labels aligned. */
function SigCheck({ on }: { on: boolean }) {
  return on ? <Icon name="check" size={13} className="text-accent" /> : <span className="w-[13px]" />;
}

function SnippetPicker({
  snippets,
  onClose,
  onPick,
  onSaveCurrent,
}: {
  snippets: Snippet[];
  onClose: () => void;
  onPick: (id: number) => void;
  /** Save the email being written as a new snippet. */
  onSaveCurrent?: () => void;
}) {
  const { t } = useTranslation();
  const [query, setQuery] = useState("");
  const [cursor, setCursor] = useState(0);
  const filtered = snippets.filter(
    (s) =>
      s.name.toLowerCase().includes(query.toLowerCase()) ||
      (s.shortcut ?? "").toLowerCase().includes(query.toLowerCase()),
  );
  const beta = useBetaUi();
  const onKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setCursor((c) => Math.min(filtered.length - 1, c + 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setCursor((c) => Math.max(0, c - 1));
    } else if (e.key === "Enter" && filtered[cursor]) {
      e.preventDefault();
      onPick(filtered[cursor].id);
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onClose();
    }
  };

  if (beta) {
    // BETA: kit menu surface with the kit's search field.
    return (
      <div ref={overlayExit} className="co-overlay flex items-start justify-center pt-[20vh]" onMouseDown={onClose}>
        <div className={`co-pop-in ${c.palette}`} onMouseDown={(e) => e.stopPropagation()}>
          <div className={`${c.paletteSearch} ${c.hideLabel}`}>
            <SearchField
              label={t("compose:insertSnippet")}
              autoFocus
              value={query}
              onValueChange={(v) => {
                setQuery(v);
                setCursor(0);
              }}
              onKeyDown={onKeyDown}
              placeholder={t("compose:insertSnippet")}
            />
          </div>
          <div className={c.list} role="listbox" aria-label={t("compose:insertSnippet")}>
            {filtered.length === 0 && <p className={c.empty}>{t("compose:noSnippets")}</p>}
            {filtered.map((s, i) => (
              <button
                key={s.id}
                type="button"
                role="option"
                aria-selected={i === cursor}
                data-active={i === cursor || undefined}
                className={c.option}
                onMouseMove={() => setCursor(i)}
                onClick={() => onPick(s.id)}
              >
                <span className={c.optionName}>{s.name}</span>
                {s.shortcut && <span className={c.optionCode}>;{s.shortcut}</span>}
                <span className={c.optionMeta}>{s.bodyText.replace(/\s+/g, " ").slice(0, 40)}</span>
              </button>
            ))}
          </div>
          {onSaveCurrent && (
            <button type="button" className={c.option} onClick={onSaveCurrent}>
              <span className={c.optionName}>{t("compose:saveAsSnippet")}</span>
            </button>
          )}
        </div>
      </div>
    );
  }

  return (
    <div ref={overlayExit} className="co-overlay flex items-start justify-center pt-[20vh]" onMouseDown={onClose}>
      <div
        className="co-pop-in w-[440px] rounded-card border border-hairline bg-bg1 p-1 shadow-elev-2"
        onMouseDown={(e) => e.stopPropagation()}
      >
        <input
          autoFocus
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setCursor(0);
          }}
          onKeyDown={onKeyDown}
          placeholder={t("compose:insertSnippet")}
          className="co-hairline-b w-full bg-transparent px-3 py-2 text-md text-ink outline-none placeholder:text-ink-faint"
        />
        <div className="max-h-64 overflow-y-auto pt-1">
          {filtered.length === 0 && (
            <p className="px-3 py-4 text-center text-sm text-ink-faint">{t("compose:noSnippets")}</p>
          )}
          {filtered.map((s, i) => (
            <button
              key={s.id}
              className={`flex w-full items-baseline gap-2 rounded-control px-3 py-2 text-left ${
                i === cursor ? "bg-[var(--selected-bg)]" : "hover:bg-bg2"
              }`}
              onMouseMove={() => setCursor(i)}
              onClick={() => onPick(s.id)}
            >
              <span className="text-base text-ink">{s.name}</span>
              {s.shortcut && <span className="font-mono text-xs text-accent">;{s.shortcut}</span>}
              <span className="ml-auto truncate pl-3 text-xs text-ink-faint">
                {s.bodyText.replace(/\s+/g, " ").slice(0, 40)}
              </span>
            </button>
          ))}
        </div>
        {onSaveCurrent && (
          <button
            type="button"
            className="co-hairline-t flex w-full rounded-control px-3 py-2 text-left text-sm text-ink-muted hover:bg-bg2"
            onClick={onSaveCurrent}
          >
            {t("compose:saveAsSnippet")}
          </button>
        )}
      </div>
    </div>
  );
}

/** An account in the From picker (#173): its picture, found like a sender's
 *  (Gravatar and similar, or the Microsoft 365 directory), over its color,
 *  else its initials on that color. */
function FromAvatar({
  name,
  email,
  color,
  photos,
  className,
}: {
  name: string;
  email: string;
  color: string;
  photos: boolean;
  className?: string;
}) {
  const { data: src } = useSenderAvatar(email, photos);
  return (
    <Avatar
      size="sm"
      name={name}
      src={src ?? undefined}
      className={className}
      style={{
        background: `color-mix(in oklab, ${color} 18%, var(--surface-muted))`,
        borderColor: `color-mix(in oklab, ${color} 32%, var(--border))`,
      }}
    />
  );
}

/** The classic From control: a small picture of the account, else its dot. */
function FromPhotoOrDot({ email, color, photos }: { email: string; color: string; photos: boolean }) {
  const { data: src } = useSenderAvatar(email, photos);
  const [failed, setFailed] = useState<string | null>(null);
  if (src && failed !== src) {
    return (
      <img
        src={src}
        alt=""
        draggable={false}
        className="size-4 shrink-0 rounded-full bg-white object-cover"
        style={{ boxShadow: `0 0 0 1.5px ${color}` }}
        onError={() => setFailed(src)}
        aria-hidden
      />
    );
  }
  return <span className="size-2 shrink-0 rounded-full" style={{ background: color }} aria-hidden />;
}
