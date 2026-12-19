import { displaySubject } from "../../lib/subject";
import { memo, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { ArrowUp, CircleAlert, CircleCheck, CircleStop, Hand, MessageSquarePlus, PenLine, RotateCcw, Square, Trash2 } from "lucide-react";
import type { AskCitation, AssistantStep, AssistantTurn } from "../../ipc/types";
import { useAssistantChats, useAssistantEvents } from "../../queries/hooks";
import { call } from "../../ipc/commands";
import { queryClient } from "../../queries/client";
import { assistantChatsKey, isBusy, useAssistant } from "../../stores/assistant";
import { Button } from "../kit/button/button";
import { CopyButton } from "../kit/copy-button/copy-button";
import { Kbd } from "../kit/kbd/kbd";
import { motionTokens } from "../kit/lib/motion-tokens";
import { TextShimmer } from "../kit/text-shimmer/text-shimmer";
import { ToolCallGroup } from "../kit/tool-call/tool-call";
import { Markdown } from "../common/Markdown";
import { openConversationDraft } from "../thread/ConversationScreen";
import { AiSparkle } from "../ui/Ai";
import { ApprovalCard } from "./ApprovalCard";
import { citedNumbers, formatElapsed, stepTitles, stepsSummary, toToolCall } from "./steps";
import s from "./assistant.module.css";
import { dateLocale } from "../../lib/dateLocale";

const SUGGESTIONS = ["s1", "s2", "s3", "s4"] as const;

/** Ticks while a turn works, so the timer moves between events. */
function useNow(active: boolean) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    const id = window.setInterval(() => setNow(Date.now()), 100);
    return () => window.clearInterval(id);
  }, [active]);
  return now;
}

function StatusWord({ turn }: { turn: AssistantTurn }) {
  const { t } = useTranslation();
  const reduced = useReducedMotion() ?? false;
  const working = turn.status === "working";
  const now = useNow(working);
  // While working the timer runs from the start; the backend's elapsed (work only) settles it.
  const elapsed = working ? Math.max(turn.elapsedMs, now - turn.startedAt) : turn.elapsedMs;
  const icon: Record<AssistantTurn["status"], ReactNode> = {
    working: <AiSparkle size={13} className="co-ai-icon" />,
    waiting: <Hand size={13} strokeWidth={1.75} aria-hidden="true" />,
    done: <CircleCheck size={13} strokeWidth={1.75} aria-hidden="true" />,
    stopped: <CircleStop size={13} strokeWidth={1.75} aria-hidden="true" />,
    error: <CircleAlert size={13} strokeWidth={1.75} aria-hidden="true" />,
  };
  return (
    <span className={s.status} data-status={turn.status}>
      <AnimatePresence initial={false} mode="popLayout">
        <motion.span
          key={turn.status}
          className={s.statusWord}
          initial={reduced ? { opacity: 0 } : { opacity: 0, y: 2 }}
          animate={{ opacity: 1, y: 0 }}
          exit={{ opacity: 0, transition: { duration: reduced ? 0 : 0.1 } }}
          transition={{ duration: reduced ? 0 : 0.16 }}
        >
          {icon[turn.status]}
          <TextShimmer active={working}>{t(`common:assistant.status.${turn.status}`)}</TextShimmer>
        </motion.span>
      </AnimatePresence>
      {turn.status !== "waiting" && (turn.status !== "error" || elapsed > 0) && (
        <span className={s.timer}>{formatElapsed(elapsed)}</span>
      )}
      {turn.model && <span className={s.model}>{turn.model.split("/").pop()}</span>}
    </span>
  );
}

function CiteChip({ n, citation, onOpen }: { n: number; citation?: AskCitation; onOpen: (c: AskCitation) => void }) {
  if (!citation || !citation.threadId) return <span className={s.citeDead}>[{n}]</span>;
  return (
    <button
      type="button"
      className={s.cite}
      title={`${citation.subject} · ${citation.from}`}
      aria-label={`${n}: ${citation.subject}`}
      onClick={() => onOpen(citation)}
    >
      {n}
    </button>
  );
}

const TurnView = memo(function TurnView({
  turn,
  citations,
  reasoning,
  last,
  onOpenSource,
  onRetry,
}: {
  turn: AssistantTurn;
  citations: AskCitation[];
  reasoning?: string;
  last: boolean;
  onOpenSource: (c: AskCitation) => void;
  onRetry: (question: string) => void;
}) {
  const { t } = useTranslation();
  const decide = useAssistant((st) => st.decide);
  const busy = isBusy(turn);
  const waiting = turn.steps.filter((st) => st.status === "waiting" && st.approval);
  const shown = turn.steps.filter((st) => st.status !== "waiting");
  const calls = shown.map((st) => toToolCall(st, t));
  const summary = turn.steps.length > 0 ? stepsSummary(turn, t) : undefined;
  // While a step runs, the folded header names it (and shimmers).
  const running = shown.find((st) => st.status === "running");
  const cited = citedNumbers(turn.answer);
  const drafts = turn.steps.filter(
    (st: AssistantStep) => st.status === "done" && st.draftId != null && st.tool !== "send_draft",
  );
  const reasonLines = reasoning?.split("\n").filter((l) => l.trim()) ?? [];
  const lastReasoning = reasonLines[reasonLines.length - 1];

  return (
    <article className={s.turn} aria-busy={busy || undefined}>
      <div className={s.question}>
        <p className={s.questionText}>{turn.question}</p>
      </div>

      <div className={s.reply}>
        <StatusWord turn={turn} />

        {calls.length > 0 && (
          <ToolCallGroup
            calls={calls}
            active={turn.status === "working"}
            heading={running ? stepTitles(running, t).running : summary}
            headingMeta={busy ? undefined : formatElapsed(turn.elapsedMs)}
            className={s.steps}
          />
        )}

        {turn.status === "working" && calls.length === 0 && !turn.answer && (
          <TextShimmer className={s.thinking}>{lastReasoning || t("common:assistant.thinking")}</TextShimmer>
        )}

        {waiting.map((st) => (
          <ApprovalCard
            key={st.id}
            step={st}
            onDecide={(approve, note) => decide(turn.id, st.id, approve, note)}
          />
        ))}

        {turn.answer && (
          <div className={s.answer}>
            <Markdown
              text={turn.answer}
              cite={(n, key) => <CiteChip key={key} n={n} citation={citations[n - 1]} onOpen={onOpenSource} />}
            />
            {turn.status === "working" && <span className={s.caret} aria-hidden="true" />}
          </div>
        )}

        {turn.status === "error" && (
          <p role="alert" className={s.error}>
            {turn.error || t("common:assistant.failed")}
          </p>
        )}

        {cited.length > 0 && !busy && (
          <div className={s.sources} aria-label={t("common:assistant.sources")}>
            {cited.map((n) => {
              const c = citations[n - 1];
              if (!c?.threadId) return null;
              return (
                <button key={n} type="button" className={s.source} onClick={() => onOpenSource(c)} title={c.subject}>
                  <span className={s.sourceIndex}>{n}</span>
                  <span className={s.sourceSubject}>{displaySubject(c.subject) || "—"}</span>
                  <span className={s.sourceFrom}>{c.from}</span>
                </button>
              );
            })}
          </div>
        )}

        {!busy && (turn.answer || drafts.length > 0 || last) && (
          <div className={s.actions}>
            {drafts.map((st) => (
              <Button
                key={st.id}
                variant="secondary"
                size="sm"
                onClick={() => openConversationDraft({ draftId: st.draftId!, copy: false, messages: [], threadId: st.threadId })}
              >
                <PenLine size={14} strokeWidth={1.75} aria-hidden="true" />
                {t("common:assistant.openDraft")}
              </Button>
            ))}
            {turn.answer && (
              <CopyButton value={turn.answer} variant="plain" label={t("common:assistant.copy")} />
            )}
            {last && (
              <Button variant="ghost" size="sm" onClick={() => onRetry(turn.question)}>
                <RotateCcw size={14} strokeWidth={1.75} aria-hidden="true" />
                {t("common:assistant.retry")}
              </Button>
            )}
          </div>
        )}
      </div>
    </article>
  );
});

function Composer({
  value,
  onChange,
  onSend,
  onStop,
  busy,
  followUp,
  onToggleMode,
  autoFocus,
}: {
  value: string;
  onChange: (v: string) => void;
  onSend: () => void;
  onStop: () => void;
  busy: boolean;
  followUp: boolean;
  onToggleMode?: () => void;
  autoFocus?: boolean;
}) {
  const { t } = useTranslation();
  const ref = useRef<HTMLTextAreaElement>(null);
  // Grow with the text up to a few lines, then scroll.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 200)}px`;
  }, [value]);
  useEffect(() => {
    if (autoFocus) ref.current?.focus();
  }, [autoFocus]);
  const canSend = value.trim() !== "" && !busy;
  return (
    <form
      className={s.composer}
      onSubmit={(e) => {
        e.preventDefault();
        if (canSend) onSend();
      }}
    >
      <textarea
        ref={ref}
        className={s.composerInput}
        rows={1}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        placeholder={followUp ? t("common:assistant.placeholderFollowUp") : t("common:assistant.placeholder")}
        aria-label={t("common:assistant.placeholder")}
        spellCheck
        onKeyDown={(e) => {
          if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "j" && onToggleMode) {
            e.preventDefault();
            e.stopPropagation();
            onToggleMode();
            return;
          }
          if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
            e.preventDefault();
            if (canSend) onSend();
          }
        }}
      />
      <div className={s.composerSide}>
        {!busy && <Kbd keys="enter" size="sm" />}
        {busy ? (
          <Button type="button" variant="secondary" size="sm" className={s.sendButton} onClick={onStop} aria-label={t("common:assistant.stop")}>
            <Square size={12} strokeWidth={2.5} fill="currentColor" aria-hidden="true" />
          </Button>
        ) : (
          <Button type="submit" variant="primary" size="sm" className={s.sendButton} disabled={!canSend} aria-label={t("common:assistant.send")}>
            <ArrowUp size={16} strokeWidth={2} aria-hidden="true" />
          </Button>
        )}
      </div>
    </form>
  );
}

function relativeTime(ms: number) {
  const d = new Date(ms);
  const now = new Date();
  if (d.toDateString() === now.toDateString()) {
    return d.toLocaleTimeString(dateLocale(), { hour: "2-digit", minute: "2-digit" });
  }
  return d.toLocaleDateString(dateLocale(), { day: "numeric", month: "short" });
}

function ChatList({ activeId, onOpen }: { activeId: string | null; onOpen: (id: string | null) => void }) {
  const { t } = useTranslation();
  const { data: chats } = useAssistantChats();
  const [renaming, setRenaming] = useState<string | null>(null);
  const [title, setTitle] = useState("");
  const refresh = () => queryClient.invalidateQueries({ queryKey: assistantChatsKey });

  const rename = async (id: string) => {
    setRenaming(null);
    if (title.trim()) await call("assistant_rename", { chatId: id, title: title.trim() }).catch(() => {});
    void refresh();
  };
  const remove = async (id: string) => {
    await call("assistant_delete", { chatId: id }).catch(() => {});
    if (id === activeId) onOpen(null);
    void refresh();
  };

  return (
    <nav className={s.rail} aria-label={t("common:assistant.chats")}>
      <Button variant="secondary" size="sm" className={s.newChat} onClick={() => onOpen(null)}>
        <MessageSquarePlus size={14} strokeWidth={1.75} aria-hidden="true" />
        {t("common:assistant.newChat")}
      </Button>
      <ul className={s.chatList}>
        {(chats ?? []).map((c) => (
          <li key={c.id} className={s.chatItem} data-active={c.id === activeId || undefined}>
            {renaming === c.id ? (
              <input
                className={s.renameInput}
                value={title}
                autoFocus
                onChange={(e) => setTitle(e.target.value)}
                onBlur={() => void rename(c.id)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void rename(c.id);
                  if (e.key === "Escape") {
                    e.stopPropagation();
                    setRenaming(null);
                  }
                }}
                aria-label={t("common:assistant.rename")}
              />
            ) : (
              <button
                type="button"
                className={s.chatButton}
                aria-current={c.id === activeId ? "true" : undefined}
                onClick={() => onOpen(c.id)}
                onDoubleClick={() => {
                  setTitle(c.title);
                  setRenaming(c.id);
                }}
                title={c.title}
              >
                <span className={s.chatTitle}>{c.title}</span>
                <span className={s.chatDate}>{relativeTime(c.updatedAt)}</span>
              </button>
            )}
            {renaming !== c.id && (
              <button
                type="button"
                className={s.chatDelete}
                aria-label={t("common:assistant.deleteChat")}
                title={t("common:assistant.deleteChat")}
                onClick={() => void remove(c.id)}
              >
                <Trash2 size={13} strokeWidth={1.75} aria-hidden="true" />
              </button>
            )}
          </li>
        ))}
        {chats?.length === 0 && <li className={s.noChats}>{t("common:assistant.noChats")}</li>}
      </ul>
    </nav>
  );
}

/**
 * The assistant: saved chats on the left, the conversation in the middle and
 * the composer at the bottom. Each answer shows its steps as they stream,
 * folds them when done, and stops on an approval card before changing mail.
 */
export function AssistantChat({
  accountId,
  draft,
  onDraftChange,
  onOpenSource,
  onToggleMode,
}: {
  accountId: number | null;
  /** Text carried over from the search field. */
  draft: string;
  onDraftChange: (v: string) => void;
  onOpenSource: (threadId: number) => void;
  onToggleMode?: () => void;
}) {
  const { t } = useTranslation();
  const reduced = useReducedMotion() ?? false;
  useAssistantEvents();
  const { chatId, turns, citations, reasoning, loading, sendError, open, send, stop } = useAssistant();
  const lastTurn = turns[turns.length - 1];
  const busy = isBusy(lastTurn);
  const scrollRef = useRef<HTMLDivElement>(null);
  const stick = useRef(true);

  // The chat belongs to one mailbox; another account filter starts afresh.
  const firstAccount = useRef(accountId);
  useEffect(() => {
    if (firstAccount.current === accountId) return;
    firstAccount.current = accountId;
    void open(null);
  }, [accountId, open]);

  // Refresh a reopened chat: a turn may have moved on while the screen was away.
  useEffect(() => {
    const current = useAssistant.getState().chatId;
    if (current) void open(current);
  }, [open]);

  // Follow the stream while the reader stays at the bottom.
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  });

  const submit = (text: string) => {
    if (!text.trim() || busy) return;
    stick.current = true;
    void send(text, accountId);
    onDraftChange("");
  };

  const empty = turns.length === 0 && !loading;

  return (
    <div className={s.root}>
      <ChatList
        activeId={chatId}
        onOpen={(id) => {
          stick.current = true;
          void open(id);
        }}
      />
      <div className={s.main}>
        <div
          ref={scrollRef}
          className={s.scroll}
          onScroll={(e) => {
            const el = e.currentTarget;
            stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
          }}
        >
          <div className={s.column}>
            {empty ? (
              <motion.div
                className={s.intro}
                initial={reduced ? false : { opacity: 0, y: 6 }}
                animate={{ opacity: 1, y: 0 }}
                transition={reduced ? { duration: 0 } : motionTokens.spring.smooth}
              >
                <span className={s.introMark}>
                  <AiSparkle size={18} className="co-ai-icon" />
                </span>
                <h2 className={s.introTitle}>{t("common:assistant.introTitle")}</h2>
                <p className={s.introText}>{t("common:assistant.intro")}</p>
                <div className={s.suggestions}>
                  {SUGGESTIONS.map((k) => (
                    <button key={k} type="button" className={s.suggestion} onClick={() => submit(t(`common:assistant.suggestions.${k}`))}>
                      {t(`common:assistant.suggestions.${k}`)}
                    </button>
                  ))}
                </div>
              </motion.div>
            ) : (
              turns.map((turn, i) => (
                <TurnView
                  key={turn.id.startsWith("local:") ? `local-${i}` : turn.id}
                  turn={turn}
                  citations={citations}
                  reasoning={reasoning[turn.id]}
                  last={i === turns.length - 1}
                  onOpenSource={(c) => onOpenSource(c.threadId)}
                  onRetry={submit}
                />
              ))
            )}
            {sendError && (
              <p role="alert" className={s.error}>
                {sendError}
              </p>
            )}
          </div>
        </div>
        <div className={s.composerDock}>
          <Composer
            value={draft}
            onChange={onDraftChange}
            onSend={() => submit(draft)}
            onStop={() => void stop()}
            busy={busy}
            followUp={turns.length > 0}
            onToggleMode={onToggleMode}
            autoFocus
          />
          <p className={s.disclaimer}>{t("common:assistant.disclaimer")}</p>
        </div>
      </div>
      <span className={s.srOnly} role="status" aria-live="polite">
        {lastTurn ? t(`common:assistant.status.${lastTurn.status}`) : ""}
      </span>
    </div>
  );
}

/** The open chat's title (or "New chat"), shown where the search field sits in Ask mode. */
export function AssistantTitle({ className }: { className?: string }) {
  const { t } = useTranslation();
  const chatId = useAssistant((st) => st.chatId);
  const question = useAssistant((st) => st.turns[0]?.question);
  const { data: chats } = useAssistantChats();
  const title = chats?.find((c) => c.id === chatId)?.title ?? question ?? t("common:assistant.newChat");
  return (
    <h2 className={className} title={title}>
      {title}
    </h2>
  );
}
