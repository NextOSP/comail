import { useTranslation } from "react-i18next";
import { Button } from "../ui/Button";
import { Notice, ServerDialog } from "../settings/server/ServerDialog";

/** Before a message the server has, or may have, is also sent from this computer.
 *  Going on only opens a copy: the original stays, so it keeps saying who
 *  sends it. */
export function SendHereDialog({ certain, onClose, onCopy }: {
  /** The server confirmed having it, rather than only being told. */
  certain: boolean;
  onClose: () => void;
  onCopy: () => void;
}) {
  const { t } = useTranslation();
  return (
    <ServerDialog
      title={t("server:atServer.confirmTitle")}
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" autoFocus onClick={onClose}>{t("server:move.cancel")}</Button>
          <Button
            variant="danger"
            onClick={() => {
              onClose();
              onCopy();
            }}
          >
            {t("server:atServer.confirm")}
          </Button>
        </>
      }
    >
      <Notice>{t(certain ? "server:atServer.twice" : "server:maySend.twice")}</Notice>
      <p className="text-sm text-ink-muted">{t(certain ? "server:atServer.onlyIf" : "server:maySend.onlyIf")}</p>
    </ServerDialog>
  );
}
