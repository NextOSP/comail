import { Download, RotateCw } from "lucide-react";
import type { CSSProperties } from "react";
import { useTranslation } from "react-i18next";
import { useAvailableUpdate } from "../../lib/availableUpdate";
import { advanceUpdate, updateStatusText, useUpdateInstallStatus } from "../../lib/useInstallUpdate";
import { Button } from "../ui/Button";
import styles from "./UpdateAvailableButton.module.css";

/** All mail layouts share the same update offer and install progress. */
export function UpdateAvailableButton({ className, reader = false }: { className?: string; reader?: boolean }) {
  const { t } = useTranslation();
  const version = useAvailableUpdate();
  const status = useUpdateInstallStatus((s) => s.status);

  if (!version && !status) return null;
  const downloading = status?.kind === "preparing" || status?.kind === "downloading";
  const ready = status?.kind === "ready" || (status?.kind === "error" && status.retry === "restart");
  const installing = status?.kind === "installing";
  const busy = downloading || installing;
  const label = status?.kind === "error"
    ? t(ready ? "settings:about.restartInstall" : "settings:about.retryDownload")
    : status ? updateStatusText(status, t) : t("settings:about.updateReady");
  const title = status?.kind === "error" ? status.message
    : status?.kind === "ready" ? `${t("settings:about.updateAvailable", { version: status.version })} ${label}`
    : version && !status ? `${t("settings:about.updateAvailable", { version })} ${t("settings:about.downloadUpdate")}`
    : label;
  const percent = status?.kind === "downloading" ? status.percent : null;
  const progress = busy ? (percent == null ? "indeterminate" : "measured") : undefined;
  const Glyph = ready || installing ? RotateCw : Download;
  const button = (
    <>
      <Button
        variant="secondary"
        size="sm"
        className={`${styles.button} ${className ?? ""}`}
        aria-label={status ? label : t("settings:about.downloadUpdateLabel")}
        aria-busy={busy || undefined}
        title={title}
        disabled={busy}
        data-progress={progress}
        style={percent == null ? undefined : { "--update-progress": `${percent}%` } as CSSProperties}
        onClick={() => void advanceUpdate()}
      >
        <span className={styles.content}>
          <Glyph size={16} strokeWidth={1.75} aria-hidden="true" />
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
