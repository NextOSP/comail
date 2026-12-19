import { displaySubject } from "../../lib/subject";
import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { CalendarDays, Check, CornerUpLeft, PenLine, Send } from "lucide-react";
import type { ApprovalPreview, AssistantStep } from "../../ipc/types";
import { Button } from "../kit/button/button";
import { motionTokens } from "../kit/lib/motion-tokens";
import { ToolMark } from "../kit/tool-call/tool-call-marks";
import { stepTitles } from "./steps";
import s from "./assistant.module.css";
import { dateLocale } from "../../lib/dateLocale";

function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className={s.previewRow}>
      <dt className={s.previewLabel}>{label}</dt>
      <dd className={s.previewValue}>{children}</dd>
    </div>
  );
}

function fmtTime(iso: string) {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString(dateLocale(), { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
}

/** What the action will do, laid out like the thing it makes. */
function Preview({ preview }: { preview: ApprovalPreview }) {
  const { t } = useTranslation();
  switch (preview.kind) {
    case "draft":
    case "send":
      return (
        <div className={s.mail}>
          <dl className={s.previewList}>
            <Row label={t("common:assistant.approval.to")}>{preview.to.join(", ") || "—"}</Row>
            {preview.cc.length > 0 && <Row label={t("common:assistant.approval.cc")}>{preview.cc.join(", ")}</Row>}
            <Row label={t("common:assistant.approval.subject")}>{preview.subject || t("common:assistant.approval.noSubject")}</Row>
          </dl>
          <pre className={s.mailBody}>{preview.body}</pre>
        </div>
      );
    case "threads": {
      const action = t(`common:assistant.threadAction.${preview.action}`, {
        target: preview.target ?? "",
        until: preview.until ? fmtTime(preview.until) : "",
        defaultValue: preview.action.replace(/_/g, " "),
      });
      return (
        <div className={s.threads}>
          <p className={s.threadsAction}>{action}</p>
          <ul className={s.threadList}>
            {preview.threads.map((th, i) => (
              <li key={i} className={s.threadItem}>
                <span className={s.threadSubject}>{displaySubject(th.subject) || t("common:assistant.approval.noSubject")}</span>
                <span className={s.threadFrom}>{th.from}</span>
              </li>
            ))}
          </ul>
        </div>
      );
    }
    case "event":
      return (
        <dl className={s.previewList}>
          <Row label={t("common:assistant.approval.title")}>{preview.title}</Row>
          <Row label={t("common:assistant.approval.when")}>
            {fmtTime(preview.start)} – {fmtTime(preview.end)}
          </Row>
          {preview.location && <Row label={t("common:assistant.approval.where")}>{preview.location}</Row>}
          {preview.attendees.length > 0 && (
            <Row label={t("common:assistant.approval.invites")}>{preview.attendees.join(", ")}</Row>
          )}
        </dl>
      );
    case "rsvp":
      return (
        <dl className={s.previewList}>
          {preview.title && <Row label={t("common:assistant.approval.title")}>{preview.title}</Row>}
          <Row label={t("common:assistant.approval.response")}>
            {t(`common:assistant.rsvp.${preview.response}`, { defaultValue: preview.response })}
          </Row>
        </dl>
      );
  }
}

function footNote(preview: ApprovalPreview, t: ReturnType<typeof useTranslation>["t"]) {
  switch (preview.kind) {
    case "draft":
      return t("common:assistant.approval.draftNote");
    case "send":
      return t("common:assistant.approval.sendNote", { seconds: preview.undoSeconds });
    case "event":
      return preview.attendees.length > 0 ? t("common:assistant.approval.inviteNote") : null;
    default:
      return null;
  }
}

function HeadIcon({ preview, tool }: { preview: ApprovalPreview; tool: string }) {
  if (preview.kind === "send") return <Send size={16} strokeWidth={1.75} aria-hidden="true" />;
  if (preview.kind === "event" || preview.kind === "rsvp") return <CalendarDays size={16} strokeWidth={1.75} aria-hidden="true" />;
  if (preview.kind === "draft") return <PenLine size={16} strokeWidth={1.75} aria-hidden="true" />;
  return <ToolMark tool={tool} size={16} />;
}

/**
 * The assistant stopped before changing something: what will happen, then
 * Approve, or Send back with an optional note the assistant revises from.
 */
export function ApprovalCard({
  step,
  onDecide,
}: {
  step: AssistantStep;
  onDecide: (approve: boolean, note?: string) => Promise<void>;
}) {
  const { t } = useTranslation();
  const reduced = useReducedMotion() ?? false;
  const headingId = useId();
  const [noting, setNoting] = useState(false);
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const noteRef = useRef<HTMLInputElement>(null);
  const rejectRef = useRef<HTMLButtonElement>(null);
  const approveRef = useRef<HTMLButtonElement>(null);
  const preview = step.approval!.preview;
  const title = stepTitles(step, t).running;
  const foot = footNote(preview, t);

  useEffect(() => {
    if (noting) noteRef.current?.focus();
  }, [noting]);

  const decide = async (approve: boolean, text?: string) => {
    setBusy(true);
    try {
      await onDecide(approve, text);
    } finally {
      setBusy(false);
    }
  };

  const swap = reduced
    ? { initial: { opacity: 0 }, animate: { opacity: 1 }, exit: { opacity: 0 }, transition: { duration: 0 } }
    : {
        initial: { opacity: 0, y: 2 },
        animate: { opacity: 1, y: 0 },
        exit: { opacity: 0, transition: { duration: 0.1 } },
        transition: { duration: 0.16, ease: [...motionTokens.ease.enter] as [number, number, number, number] },
      };

  return (
    <section className={s.approval} aria-labelledby={headingId}>
      <header className={s.approvalHead}>
        <span className={s.approvalIcon}>
          <HeadIcon preview={preview} tool={step.tool} />
        </span>
        <h4 id={headingId} className={s.approvalTitle}>
          {title}
        </h4>
        {preview.kind === "draft" && preview.replyTo && (
          <span className={s.approvalReplyTo} title={preview.replyTo}>
            <CornerUpLeft size={12} strokeWidth={1.75} aria-hidden="true" />
            {preview.replyTo}
          </span>
        )}
      </header>
      <div className={s.approvalBody}>
        <Preview preview={preview} />
      </div>
      <footer className={s.approvalFoot}>
        <AnimatePresence initial={false} mode="popLayout">
          {noting ? (
            <motion.form
              key="note"
              className={s.noteForm}
              {...swap}
              onSubmit={(e) => {
                e.preventDefault();
                void decide(false, note);
              }}
            >
              <input
                ref={noteRef}
                className={s.noteInput}
                value={note}
                onChange={(e) => setNote(e.target.value)}
                placeholder={t("common:assistant.approval.notePlaceholder")}
                aria-label={t("common:assistant.approval.notePlaceholder")}
                onKeyDown={(e) => {
                  if (e.key === "Escape") {
                    e.preventDefault();
                    e.stopPropagation();
                    setNoting(false);
                    requestAnimationFrame(() => rejectRef.current?.focus());
                  }
                }}
              />
              <Button type="button" variant="ghost" size="sm" onClick={() => setNoting(false)} disabled={busy}>
                {t("common:assistant.approval.cancel")}
              </Button>
              <Button type="submit" variant="secondary" size="sm" disabled={busy}>
                {t("common:assistant.approval.sendBack")}
              </Button>
            </motion.form>
          ) : (
            <motion.div key="actions" className={s.approvalActions} {...swap}>
              {foot && <p className={s.approvalNote}>{foot}</p>}
              <Button ref={rejectRef} variant="secondary" size="sm" onClick={() => setNoting(true)} disabled={busy}>
                {t("common:assistant.approval.reject")}
              </Button>
              <Button ref={approveRef} variant="primary" size="sm" onClick={() => void decide(true)} disabled={busy}>
                <Check size={14} strokeWidth={2} aria-hidden="true" />
                {preview.kind === "send" ? t("common:assistant.approval.approveSend") : t("common:assistant.approval.approve")}
              </Button>
            </motion.div>
          )}
        </AnimatePresence>
      </footer>
    </section>
  );
}
