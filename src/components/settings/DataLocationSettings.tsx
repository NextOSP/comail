import type { TFunction } from "i18next";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { call } from "../../ipc/commands";
import { errorMessage } from "../../ipc/errors";
import { MOCK_MODE } from "../../ipc/mock";
import type { DataLocationNotice, DataLocationReport, DataTargetCheck } from "../../ipc/types";
import { formatSize } from "../../lib/format";
import { useUi } from "../../stores/ui";
import { Button } from "../ui/Button";
import { Toggle } from "../ui/Field";
import { SettingRow, SettingsGroup } from "./panelKit";

/** Restart into the next launch, which carries out a scheduled move. */
async function restartApp(): Promise<void> {
  if (MOCK_MODE) return;
  const { relaunch } = await import("@tauri-apps/plugin-process");
  await relaunch();
}

/** Text for what happened to the data folder at this launch. */
export function dataNoticeText(
  t: TFunction,
  notice: DataLocationNotice,
  current: string,
): string {
  switch (notice.kind) {
    case "moved": {
      const old = notice.oldRemoved
        ? t("settings:storage.notice.oldRemoved")
        : notice.cleanupError
          ? t("settings:storage.notice.oldNotRemoved", { from: notice.from, error: notice.cleanupError })
          : t("settings:storage.notice.oldKept", { from: notice.from });
      return `${t("settings:storage.notice.moved", { to: notice.to })} ${old}`;
    }
    case "switched_to_existing":
      return t("settings:storage.notice.switched", { to: notice.to, from: notice.from });
    case "move_failed":
      return t("settings:storage.notice.moveFailed", { to: notice.to, error: notice.error, current });
    case "unavailable":
      return t("settings:storage.notice.unavailable", {
        configured: notice.configured,
        reason: notice.reason,
      });
    case "pointer_unreadable":
      return t("settings:storage.notice.pointerUnreadable", { reason: notice.reason });
  }
}

const pathCls = "select-text break-all font-mono text-xs leading-5 text-ink";
const pathBoxCls = "rounded-control border border-hairline bg-bg2 px-3 py-2";

/**
 * Settings > Storage: show where comail keeps its data and move it to another
 * folder (e.g. a larger drive). The move itself happens at the next launch,
 * before the database opens: copy, verify, switch, then remove the old copy.
 */
export function DataLocationSettings() {
  const { t } = useTranslation();
  const pushToast = useUi((s) => s.pushToast);
  const [report, setReport] = useState<DataLocationReport | null>(null);
  const [usage, setUsage] = useState<number | null>(null);
  const [plan, setPlan] = useState<DataTargetCheck | null>(null);
  const [deleteOld, setDeleteOld] = useState(true);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    void call("data_location_status", {}).then(setReport, (err) =>
      pushToast({ kind: "error", message: errorMessage(err) }),
    );
    void call("data_location_usage", {}).then(setUsage, () => setUsage(null));
  }, [pushToast]);

  async function run(action: () => Promise<void>) {
    setBusy(true);
    try {
      await action();
    } catch (err) {
      pushToast({ kind: "error", message: errorMessage(err) });
    } finally {
      setBusy(false);
    }
  }

  const onPick = () =>
    run(async () => {
      const picked = MOCK_MODE
        ? "/Volumes/Data"
        : await openDialog({
            directory: true,
            multiple: false,
            title: t("settings:storage.pickTitle"),
          });
      if (typeof picked !== "string") return;
      setDeleteOld(true);
      setPlan(await call("data_location_check", { path: picked }));
    });

  const onReset = () =>
    run(async () => {
      setDeleteOld(true);
      setPlan(await call("data_location_check", { path: null }));
    });

  const onConfirm = () =>
    run(async () => {
      if (!plan) return;
      const next = await call("data_location_schedule", {
        path: plan.isDefault ? null : plan.target,
        deleteOld: plan.mode === "copy" && deleteOld,
      });
      setReport(next);
      setPlan(null);
      if (MOCK_MODE) {
        pushToast({ kind: "info", message: t("settings:storage.demoScheduled") });
        return;
      }
      await restartApp();
    });

  const onCancelPending = () =>
    run(async () => {
      setReport(await call("data_location_cancel", {}));
    });

  const onForget = () =>
    run(async () => {
      setReport(await call("data_location_forget", {}));
    });

  const onReveal = () => run(() => call("open_data_dir", {}));

  if (!report) return null;

  const isDefault = report.dataDir === report.defaultDir;
  const fellBack =
    report.notice?.kind === "unavailable" || report.notice?.kind === "pointer_unreadable";
  const pending = report.pendingMove;
  const noticeIsError =
    report.notice != null && report.notice.kind !== "moved" && report.notice.kind !== "switched_to_existing";

  return (
    <SettingsGroup
      title={t("settings:storage.folderLabel")}
      description={t("settings:storage.description")}
    >
      {report.notice && (
        <div
          role={noticeIsError ? "alert" : "status"}
          className={`rounded-card border px-4 py-3 text-sm ${
            noticeIsError
              ? "border-danger/25 bg-danger/5 text-danger"
              : "border-hairline bg-bg1 text-ink"
          }`}
        >
          <p className="break-words">{dataNoticeText(t, report.notice, report.dataDir)}</p>
          {fellBack && (
            <div className="mt-3 flex flex-wrap justify-end gap-2">
              <Button size="sm" disabled={busy} onClick={() => void run(restartApp)}>
                {t("settings:storage.retry")}
              </Button>
              <Button size="sm" busy={busy} onClick={() => void onForget()}>
                {t("settings:storage.useDefault")}
              </Button>
            </div>
          )}
        </div>
      )}

      {!plan && (
        <SettingRow
          label={t("settings:storage.current")}
          hint={
            <>
              {t(isDefault ? "settings:storage.isDefault" : "settings:storage.isCustom")}
              {usage != null && ` · ${t("settings:storage.usage", { size: formatSize(usage) })}`}
            </>
          }
          stacked
        >
          <div className="flex items-center gap-3">
            <div className={`${pathBoxCls} min-w-0 flex-1`}>
              <span className={pathCls}>{report.dataDir}</span>
            </div>
            <Button size="sm" onClick={() => void onReveal()}>
              {t("settings:storage.reveal")}
            </Button>
          </div>
        </SettingRow>
      )}

      {pending ? (
        <SettingRow
          label={t("settings:storage.pendingLabel")}
          hint={t(
            pending.mode === "copy"
              ? "settings:storage.pendingCopyHint"
              : "settings:storage.pendingExistingHint",
            { to: pending.to ?? report.defaultDir },
          )}
          stacked
        >
          <div className="flex flex-wrap justify-end gap-2">
            <Button size="sm" variant="ghost" disabled={busy} onClick={() => void onCancelPending()}>
              {t("settings:storage.cancelMove")}
            </Button>
            <Button size="sm" variant="primary" busy={busy} onClick={() => void run(restartApp)}>
              {t("settings:storage.restartNow")}
            </Button>
          </div>
        </SettingRow>
      ) : (
        !fellBack &&
        !plan && (
          <>
            <SettingRow label={t("settings:storage.moveLabel")} hint={t("settings:storage.moveHint")}>
              <Button size="sm" busy={busy} onClick={() => void onPick()}>
                {t("settings:storage.move")}
              </Button>
            </SettingRow>
            {!isDefault && (
              <SettingRow
                label={t("settings:storage.reset")}
                hint={t("settings:storage.resetHint", { path: report.defaultDir })}
              >
                <Button size="sm" busy={busy} onClick={() => void onReset()}>
                  {t("settings:storage.resetButton")}
                </Button>
              </SettingRow>
            )}
          </>
        )
      )}

      {plan && !pending && (
        <SettingRow
          label={t(plan.isDefault ? "settings:storage.confirmResetTitle" : "settings:storage.confirmTitle")}
          hint={
            plan.mode === "copy" ? t("settings:storage.confirmCopy") : t("settings:storage.confirmExisting")
          }
          stacked
        >
          <div className="flex flex-col gap-4">
            <dl
              className={`${pathBoxCls} grid grid-cols-[auto_minmax(0,1fr)] items-baseline gap-x-4 gap-y-1.5`}
            >
              <dt className="text-xs text-ink-faint">{t("settings:storage.from")}</dt>
              <dd className={`${pathCls} text-ink-muted`}>{report.dataDir}</dd>
              <dt className="text-xs text-ink-faint">{t("settings:storage.to")}</dt>
              <dd className={pathCls}>{plan.target}</dd>
            </dl>
            {plan.mode === "copy" && (
              <SettingRow
                label={t("settings:storage.deleteOld")}
                hint={t(deleteOld ? "settings:storage.deleteOldOn" : "settings:storage.deleteOldOff")}
              >
                <Toggle checked={deleteOld} onChange={setDeleteOld} label={t("settings:storage.deleteOld")} />
              </SettingRow>
            )}
            <div className="flex justify-end gap-2">
              <Button size="sm" variant="ghost" disabled={busy} onClick={() => setPlan(null)}>
                {t("settings:storage.cancel")}
              </Button>
              <Button size="sm" variant="primary" busy={busy} onClick={() => void onConfirm()}>
                {t(plan.mode === "copy" ? "settings:storage.confirmMove" : "settings:storage.confirmUse")}
              </Button>
            </div>
          </div>
        </SettingRow>
      )}
    </SettingsGroup>
  );
}
