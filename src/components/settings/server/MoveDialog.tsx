import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { call } from "../../../ipc/commands";
import type { ServerMovePreview, ServerMoveProgress, ServerMoveSend, ServerStatus } from "../../../ipc/types";
import { dateLocale } from "../../../lib/dateLocale";
import { formatSize } from "../../../lib/format";
import { MOVE_STEPS, moveOnHold, moveRunning, moveStepState, serverErrorKey } from "../../../lib/server";
import { serverErrorText, useServerMove } from "../../../queries/server";
import { Button } from "../../ui/Button";
import { Icon } from "../../ui/Icon";
import { Spinner } from "../../ui/Spinner";
import { CopyLine, Notice, Part, ServerDialog } from "./ServerDialog";

const sendTime = (at: number) =>
  new Date(at).toLocaleString(dateLocale(), {
    weekday: "short", month: "short", day: "numeric", hour: "numeric", minute: "2-digit",
  });

function SendList({ sends }: { sends: ServerMoveSend[] }) {
  const { t } = useTranslation();
  return (
    <ul className="flex flex-col gap-1 text-sm">
      {sends.map((send) => (
        <li key={send.draftId} className="flex justify-between gap-4">
          <span className="min-w-0 truncate text-ink">{send.subject || t("inbox:pane.noSubject")}</span>
          <span className="shrink-0 text-ink-faint tabular-nums">{sendTime(send.sendAt)}</span>
        </li>
      ))}
    </ul>
  );
}

/** What moves, what stays and what needs the person, before anything starts. */
function Review({ preview }: { preview: ServerMovePreview }) {
  const { t } = useTranslation();
  return (
    <>
      <Part title={t("server:move.what")}>
        <dl className="grid grid-cols-2 gap-x-8 gap-y-1 text-sm">
          {preview.counts.filter((c) => c.count > 0).map(({ kind, count }) => (
            <div key={kind} className="flex justify-between gap-3">
              <dt className="text-ink-muted">{t(`server:move.kind.${kind}`)}</dt>
              <dd className="text-ink tabular-nums">{count.toLocaleString(dateLocale())}</dd>
            </div>
          ))}
        </dl>
      </Part>
      {preview.signInAgain.length > 0 && (
        <Part title={t("server:move.signIn")}>
          <ul className="text-sm text-ink">
            {preview.signInAgain.map((a) => <li key={a.accountId} className="truncate">{a.email}</li>)}
          </ul>
          <p className="mt-1 text-xs text-ink-faint">{t("server:move.signInHint", { count: preview.signInAgain.length })}</p>
        </Part>
      )}
      <Part title={t("server:move.stays")}>
        <p className="text-sm text-ink-muted">{t("server:move.staysList")}</p>
      </Part>
      {preview.dueSoon.length > 0 && (
        <Notice tone="plain">{t("server:move.dueSoon", { count: preview.dueSoon.length })}</Notice>
      )}
      <p className="text-xs text-ink-faint">
        {t("server:move.backup", { size: formatSize(preview.backupBytes) })}{" "}
        <span className="font-mono break-all">{preview.backupPath}</span>
      </p>
    </>
  );
}

function Steps({ progress, cancelling }: { progress: ServerMoveProgress; cancelling: boolean }) {
  const { t } = useTranslation();
  const percent = progress.total > 0 ? Math.min(100, (progress.done / progress.total) * 100) : 0;
  return (
    <>
      <ol className="flex flex-col gap-3" aria-live="polite">
        {MOVE_STEPS.map((step) => {
          const state = moveStepState(progress.phase, step);
          return (
            <li key={step} className="flex gap-3 text-base" aria-current={state === "current" ? "step" : undefined}>
              <span className="flex size-5 shrink-0 items-center justify-center">
                {state === "done" ? <Icon name="check" size={15} className="text-ok" />
                  : state === "current" ? <Spinner />
                  : <span className="size-1.5 rounded-full bg-bg4" />}
              </span>
              <div className="min-w-0 flex-1">
                <div className="flex justify-between gap-3">
                  <span className={state === "todo" ? "text-ink-faint" : "text-ink"}>{t(`server:move.step.${step}`)}</span>
                  {state === "current" && progress.total > 0 && (
                    <span className="shrink-0 text-sm text-ink-muted tabular-nums">
                      {t("server:move.count", {
                        done: progress.done.toLocaleString(dateLocale()),
                        total: progress.total.toLocaleString(dateLocale()),
                      })}
                    </span>
                  )}
                </div>
                {state === "current" && progress.total > 0 && (
                  <div
                    className="mt-2 h-1.5 overflow-hidden rounded-full bg-bg3"
                    role="progressbar"
                    aria-label={t(`server:move.step.${step}`)}
                    aria-valuemin={0}
                    aria-valuemax={progress.total}
                    aria-valuenow={progress.done}
                  >
                    <div className="h-full rounded-full bg-accent transition-[width] duration-200" style={{ width: `${percent}%` }} />
                  </div>
                )}
              </div>
            </li>
          );
        })}
      </ol>
      <p className="text-xs text-ink-faint">
        {t(cancelling ? "server:move.cancelling" : progress.canCancel ? "server:move.background" : "server:move.noCancel")}
      </p>
    </>
  );
}

/** The whole move: review, progress, and how it ended. It can be closed and
 *  opened again at any point; the engine keeps going. */
export function MoveDialog({
  status,
  onClose,
}: {
  status: ServerStatus;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const { data: progress } = useServerMove();
  // An earlier result isn't what someone opening this for a new move wants.
  const [fresh, setFresh] = useState(() => progress != null && !moveRunning(progress));
  const [preview, setPreview] = useState<ServerMovePreview | null>(null);
  const [busy, setBusy] = useState(false);
  const [givingUp, setGivingUp] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const phase = fresh ? "idle" : progress?.phase ?? "idle";
  const onHold = !fresh && moveOnHold(progress);

  useEffect(() => {
    if (phase !== "idle" || status.moved) return;
    void call("server_move_preview", {}).then(setPreview, (err) => setError(serverErrorText(err)));
  }, [phase, status.moved]);

  // Each phase starts without the last one's waiting button or confirmation.
  useEffect(() => {
    setBusy(false);
    setGivingUp(false);
  }, [phase, onHold]);

  async function run(action: () => Promise<void>) {
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (err) {
      setError(serverErrorText(err));
      setBusy(false);
    }
  }

  const start = () => run(async () => {
    await call("server_move_start", {});
    setFresh(false);
  });
  const cancel = () => run(() => call("server_move_cancel", {}));
  const giveUp = () => run(() => call("server_move_give_up", {}));

  const close = <Button variant="ghost" onClick={onClose}>{t("server:move.close")}</Button>;
  const failure = error && <Notice>{error}</Notice>;

  if (onHold && progress) {
    return givingUp ? (
      <ServerDialog
        title={t("server:move.giveUpTitle")}
        onClose={() => setGivingUp(false)}
        footer={
          <>
            <Button variant="ghost" onClick={() => setGivingUp(false)}>{t("server:move.keepWaiting")}</Button>
            <Button variant="danger" busy={busy} onClick={() => void giveUp()}>{t("server:move.giveUpConfirm")}</Button>
          </>
        }
      >
        <p className="text-sm text-ink-muted">{t("server:move.giveUpBody")}</p>
        {progress.held.length > 0 && <SendList sends={progress.held} />}
        <Notice>{t("server:move.giveUpRisk")}</Notice>
        {failure}
      </ServerDialog>
    ) : (
      <ServerDialog
        title={t("server:move.heldTitle")}
        onClose={onClose}
        footer={
          <>
            <Button variant="ghost" onClick={() => setGivingUp(true)}>{t("server:move.giveUp")}</Button>
            <Button variant="primary" onClick={onClose}>{t("server:move.close")}</Button>
          </>
        }
      >
        <p className="text-sm text-ink-muted">{t("server:move.heldBody")}</p>
        {progress.held.length > 0 && (
          <Part title={t("server:move.heldList")}><SendList sends={progress.held} /></Part>
        )}
        <Notice tone="plain">{t("server:move.heldKeeps")}</Notice>
      </ServerDialog>
    );
  }

  if (progress && phase !== "idle" && moveRunning(progress)) {
    return (
      <ServerDialog
        title={t("server:move.title")}
        onClose={onClose}
        footer={
          <>
            {(progress.canCancel || busy) && (
              <Button variant="ghost" busy={busy} onClick={() => void cancel()}>{t("server:move.cancel")}</Button>
            )}
            <Button onClick={onClose}>{t("server:move.close")}</Button>
          </>
        }
      >
        <Steps progress={progress} cancelling={busy} />
        {failure}
      </ServerDialog>
    );
  }

  if (progress && phase === "done") {
    return (
      <ServerDialog
        title={t("server:move.doneTitle")}
        onClose={onClose}
        footer={<Button variant="primary" onClick={onClose}>{t("server:move.close")}</Button>}
      >
        <p className="text-sm text-ink-muted">
          {t(status.hostedHere ? "server:move.doneBodyHere" : "server:move.doneBody")}
        </p>
        {preview && preview.signInAgain.length > 0 && (
          <Part title={t("server:move.doneSignIn")}>
            <ul className="text-sm text-ink">
              {preview.signInAgain.map((a) => <li key={a.accountId} className="truncate">{a.email}</li>)}
            </ul>
          </Part>
        )}
        {progress.backupPath && (
          <Part title={t("server:move.doneBackup")}><CopyLine text={progress.backupPath} /></Part>
        )}
      </ServerDialog>
    );
  }

  if (progress && (phase === "failed" || phase === "cancelled")) {
    const gaveUp = progress.error?.code === "gave_up";
    const reason = progress.error && !gaveUp ? serverErrorKey(progress.error.code) : null;
    return (
      <ServerDialog
        title={t(gaveUp ? "server:move.gaveUpTitle" : phase === "failed" ? "server:move.failedTitle" : "server:move.cancelledTitle")}
        onClose={onClose}
        footer={
          <>
            {close}
            <Button variant="primary" onClick={() => setFresh(true)}>{t("server:move.retry")}</Button>
          </>
        }
      >
        {phase === "failed" && !gaveUp && progress.error && (
          <Notice>{reason ? t(reason) : progress.error.message}</Notice>
        )}
        <p className="text-sm text-ink">{t(gaveUp ? "server:move.gaveUpBody" : "server:move.unchanged")}</p>
      </ServerDialog>
    );
  }

  return (
    <ServerDialog
      title={t("server:move.ask")}
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>{t("server:move.notNow")}</Button>
          <Button variant="primary" busy={busy} disabled={!preview} onClick={() => void start()}>
            {t("server:move.now")}
          </Button>
        </>
      }
    >
      <p className="text-sm text-ink">{t("server:move.why")}</p>
      {preview ? <Review preview={preview} /> : !error && <div className="flex justify-center py-8"><Spinner /></div>}
      {failure}
    </ServerDialog>
  );
}
