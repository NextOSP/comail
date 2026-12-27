import { save as saveFileDialog } from "@tauri-apps/plugin-dialog";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { call } from "../../../ipc/commands";
import { MOCK_MODE } from "../../../ipc/mock";
import type { ServerStatus } from "../../../ipc/types";
import { serverErrorText } from "../../../queries/server";
import { useCopyFeedback } from "../../kit/lib/use-copy-feedback";
import { Button } from "../../ui/Button";
import { Checkbox } from "../../ui/Field";
import { Notice, ServerDialog } from "./ServerDialog";

/** Shows the recovery key until the person says they kept it. Closing without
 *  that keeps it available from Settings > Sync. */
export function RecoveryKeyDialog({
  onClose,
  onKept,
}: {
  onClose: () => void;
  onKept: (status: ServerStatus) => void;
}) {
  const { t } = useTranslation();
  const { state, copy } = useCopyFeedback();
  const [key, setKey] = useState<string | null>(null);
  const [kept, setKept] = useState(false);
  const [saved, setSaved] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    void call("server_recovery_key", {}).then(setKey, (err) => setError(serverErrorText(err)));
  }, []);

  async function saveToFile() {
    const fileName = t("server:recovery.fileName");
    try {
      const path = MOCK_MODE ? fileName : await saveFileDialog({ defaultPath: fileName });
      if (!path) return;
      await call("server_recovery_key_save", { path });
      setSaved(true);
    } catch (err) {
      setError(serverErrorText(err));
    }
  }

  async function confirm() {
    setBusy(true);
    try {
      onKept(await call("server_recovery_key_confirm", {}));
    } catch (err) {
      setError(serverErrorText(err));
      setBusy(false);
    }
  }

  return (
    <ServerDialog
      title={t("server:recovery.title")}
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>{t("server:recovery.later")}</Button>
          <Button variant="primary" disabled={!kept || !key} busy={busy} onClick={() => void confirm()}>
            {t("server:recovery.done")}
          </Button>
        </>
      }
    >
      <p className="text-sm text-ink-muted">{t("server:recovery.body")}</p>
      <div className="rounded-control bg-bg2 px-4 py-4 text-center">
        <code className="font-mono text-md leading-7 tracking-wide text-ink select-text" data-recovery-key>
          {key?.split("-").map((group, i, all) => (
            <span key={i} className="inline-block">{group}{i < all.length - 1 ? "-" : ""}</span>
          )) ?? "…"}
        </code>
        <div className="mt-3 flex flex-wrap justify-center gap-2">
          <Button size="sm" disabled={!key} icon={state === "copied" ? "check" : "copy"} onClick={() => key && void copy(key)}>
            {t(state === "copied" ? "server:recovery.copied" : "server:recovery.copy")}
          </Button>
          <Button size="sm" disabled={!key} icon={saved ? "check" : undefined} onClick={() => void saveToFile()}>
            {t(saved ? "server:recovery.saved" : "server:recovery.save")}
          </Button>
        </div>
      </div>
      <p className="text-sm text-ink-muted">{t("server:recovery.once")}</p>
      <Checkbox checked={kept} onChange={setKept} label={t("server:recovery.confirm")} />
      {error && <Notice>{error}</Notice>}
    </ServerDialog>
  );
}
