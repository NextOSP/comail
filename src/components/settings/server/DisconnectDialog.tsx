import { useState } from "react";
import { useTranslation } from "react-i18next";
import { call } from "../../../ipc/commands";
import type { ServerStatus } from "../../../ipc/types";
import { serverErrorText } from "../../../queries/server";
import { useUi } from "../../../stores/ui";
import { Button } from "../../ui/Button";
import { FxButton, fx } from "../betaKit";
import { Notice, ServerDialog } from "./ServerDialog";

export function DisconnectDialog({ status, onClose }: { status: ServerStatus; onClose: () => void }) {
  const { t } = useTranslation();
  const [keepCopy, setKeepCopy] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function disconnect() {
    setBusy(true);
    setError(null);
    try {
      await call("server_disconnect", { keepCopy });
      useUi.getState().pushToast({ kind: "info", message: t("server:disconnect.done") });
      onClose();
    } catch (err) {
      setError(serverErrorText(err));
      setBusy(false);
    }
  }

  return (
    <ServerDialog
      title={t("server:disconnect.title")}
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>{t("server:move.cancel")}</Button>
          <Button variant="danger" busy={busy} onClick={() => void disconnect()}>
            {t(keepCopy ? "server:disconnect.confirm" : "server:disconnect.confirmRemove")}
          </Button>
        </>
      }
    >
      {status.moved ? (
        <div className="flex flex-col gap-2">
          {[true, false].map((keep) => (
            <FxButton
              key={String(keep)}
              fx={fx.tile}
              aria-pressed={keepCopy === keep}
              className={`rounded-control border px-3 py-2.5 text-left ${
                keepCopy === keep ? "border-accent bg-accent/8" : "border-hairline hover:bg-bg2"
              }`}
              onClick={() => setKeepCopy(keep)}
            >
              <span className="block text-base font-medium text-ink">
                {t(keep ? "server:disconnect.keep" : "server:disconnect.remove")}
              </span>
              <span className="block text-sm text-ink-muted">
                {t(keep ? "server:disconnect.keepHint" : "server:disconnect.removeHint")}
              </span>
            </FxButton>
          ))}
        </div>
      ) : (
        <p className="text-sm text-ink-muted">{t("server:disconnect.notMoved")}</p>
      )}
      {status.moved && <p className="text-sm text-ink-muted">{t("server:disconnect.scheduled")}</p>}
      {status.hostedHere && <p className="text-sm text-ink-muted">{t("server:disconnect.hosted")}</p>}
      {status.waitingChanges > 0 && (
        <Notice>{t(keepCopy ? "server:disconnect.waitingKept" : "server:disconnect.waiting", { count: status.waitingChanges })}</Notice>
      )}
      {error && <Notice>{error}</Notice>}
    </ServerDialog>
  );
}
