import { Download } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useAvailableUpdate } from "../../lib/availableUpdate";
import { useInstallUpdate, useUpdateInstallStatus } from "../../lib/useInstallUpdate";
import { Button } from "../ui/Button";
import styles from "./UpdateAvailableButton.module.css";

/** All mail layouts share the same update offer and install progress. */
export function UpdateAvailableButton({ className, reader = false }: { className?: string; reader?: boolean }) {
  const { t } = useTranslation();
  const version = useAvailableUpdate();
  const install = useInstallUpdate();
  const status = useUpdateInstallStatus();

  if (!version) return null;
  const installing = status?.kind === "installing";
  const description = t("settings:about.updateAvailable", { version });
  const button = (
    <Button
      variant="secondary"
      size="sm"
      className={`${styles.button} ${className ?? ""}`}
      aria-label={t("settings:about.downloadUpdateLabel")}
      title={installing ? status.message : `${description} ${t("settings:about.downloadRestart")}`}
      busy={installing}
      onClick={install}
    >
      <Download size={16} strokeWidth={1.75} aria-hidden="true" />
      <span className={styles.label}>{t("settings:about.updateReady")}</span>
    </Button>
  );
  // Classic hides its toolbar in a conversation. Keep the action above the
  // reader, rather than making people return to the inbox or scroll to find it.
  return reader ? <div className="flex shrink-0 justify-end bg-bg1 px-4 pt-2">{button}</div> : button;
}
