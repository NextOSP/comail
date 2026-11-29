import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { performPermanentDelete } from "../../queries/actions";
import { useBetaUi } from "../../lib/betaUi";
import { useUi } from "../../stores/ui";
import { Button as KitButton } from "../kit/button/button";
import { Modal } from "../ui/Modal";
import s from "./overlays.module.css";

export function PermanentDeleteDialog() {
  const { t } = useTranslation();
  const targets = useUi((s) => s.permanentDeleteTarget);
  const submitting = useRef(false);
  const [busy, setBusy] = useState(false);
  const beta = useBetaUi();
  if (!targets) return null;
  const close = () => {
    if (!submitting.current) useUi.getState().set({ permanentDeleteTarget: null });
  };
  const confirm = async () => {
    if (submitting.current) return;
    submitting.current = true;
    setBusy(true);
    try {
      const accepted = await performPermanentDelete(targets);
      if (accepted && useUi.getState().permanentDeleteTarget === targets) {
        useUi.getState().set({ permanentDeleteTarget: null });
      }
    } finally {
      submitting.current = false;
      setBusy(false);
    }
  };
  if (beta) {
    return (
      <Modal onClose={close} closeOnEsc title={t("common:permanentDelete.title")}>
        <p className={s.confirmText}>{t("common:permanentDelete.confirm", { count: targets.length })}</p>
        <div className={s.actions}>
          <KitButton autoFocus variant="secondary" disabled={busy} onClick={close}>
            {t("common:action.cancel")}
          </KitButton>
          <KitButton variant="danger" loading={busy} onClick={() => void confirm()}>
            {t("common:permanentDelete.title")}
          </KitButton>
        </div>
      </Modal>
    );
  }
  return (
    <Modal onClose={close} closeOnEsc labelledBy="permanent-delete-title" className="p-5">
      <h2 id="permanent-delete-title" className="text-lg font-semibold text-ink">
        {t("common:permanentDelete.title")}
      </h2>
      <p className="mt-3 text-base text-ink-muted">
        {t("common:permanentDelete.confirm", { count: targets.length })}
      </p>
      <div className="mt-5 flex justify-end gap-3">
        <button autoFocus disabled={busy} className="rounded-control border border-hairline px-4 py-2 text-ink" onClick={close}>
          {t("common:action.cancel")}
        </button>
        <button disabled={busy} aria-busy={busy} className="rounded-control bg-red-600 px-4 py-2 text-white hover:bg-red-700 disabled:opacity-50" onClick={() => void confirm()}>
          {t("common:permanentDelete.title")}
        </button>
      </div>
    </Modal>
  );
}
