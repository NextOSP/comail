import { AlertCircle, ArrowDownToLine, RotateCw } from "lucide-react";
import type { CSSProperties } from "react";
import { useTranslation } from "react-i18next";
import { useAvailableUpdate } from "../../lib/availableUpdate";
import { advanceUpdate, updateStatusText, useUpdateInstallStatus } from "../../lib/useInstallUpdate";
import { Button } from "../ui/Button";
import styles from "./UpdateAvailableButton.module.css";

type Stage = "available" | "downloading" | "ready" | "installing" | "error";

/** All mail layouts share the same update offer and install progress:
 *  offer → downloading (fills as it goes) → restart (solid, the one thing
 *  left to do) → installing. A failure says why in its tooltip and retries. */
export function UpdateAvailableButton({ className, reader = false }: { className?: string; reader?: boolean }) {
  const { t } = useTranslation();
  const version = useAvailableUpdate();
  const status = useUpdateInstallStatus((s) => s.status);

  if (!version && !status) return null;
  const stage: Stage =
    status?.kind === "preparing" || status?.kind === "downloading" ? "downloading"
    : status?.kind === "ready" || (status?.kind === "error" && status.retry === "restart") ? "ready"
    : status?.kind === "installing" ? "installing"
    : status?.kind === "error" ? "error"
    : "available";
  const percent = status?.kind === "downloading" ? status.percent : null;
  const offered = status?.kind === "ready" ? status.version : version;

  const label =
    stage === "downloading" ? (percent == null ? t("settings:about.barDownloadingUnknown") : t("settings:about.barDownloading", { percent }))
    : stage === "ready" ? t("settings:about.barRestart")
    : stage === "installing" ? t("settings:about.barInstalling")
    : stage === "error" ? t("settings:about.barRetry")
    : offered ? t("settings:about.barUpdate", { version: offered }) : t("settings:about.barUpdateShort");
  const title =
    status?.kind === "error" ? updateStatusText(status, t)
    : stage === "available" && offered ? `${t("settings:about.updateAvailable", { version: offered })} ${t("settings:about.downloadUpdate")}`
    : stage === "ready" && offered ? `${t("settings:about.updateAvailable", { version: offered })} ${t("settings:about.restartInstall")}`
    : status ? updateStatusText(status, t) : label;
  const busy = stage === "downloading" || stage === "installing";
  const Glyph = stage === "error" ? AlertCircle : stage === "ready" || stage === "installing" ? RotateCw : ArrowDownToLine;

  const button = (
    <>
      <Button
        variant="secondary"
        size="sm"
        className={`${styles.button} ${className ?? ""}`}
        data-stage={stage}
        data-progress={busy ? (percent == null ? "indeterminate" : "measured") : undefined}
        aria-label={stage === "available" ? t("settings:about.downloadUpdateLabel") : label}
        aria-busy={busy || undefined}
        title={title}
        disabled={busy}
        style={percent == null ? undefined : ({ "--update-fraction": String(percent / 100) } as CSSProperties)}
        onClick={() => void advanceUpdate()}
      >
        <span className={styles.content}>
          <Glyph size={15} strokeWidth={1.9} aria-hidden="true" className={stage === "installing" ? styles.spin : undefined} />
          <span className={styles.label}>{label}</span>
        </span>
      </Button>
      <span className="sr-only" role="status" aria-atomic="true">{status ? updateStatusText(status, t) : ""}</span>
    </>
  );
  // Classic hides its toolbar in a conversation. Keep the action above the
  // reader, rather than making people return to the inbox or scroll to find it.
  return reader ? <div className="flex shrink-0 justify-end bg-bg1 px-4 pt-2">{button}</div> : button;
}
