import { useState } from "react";
import { useTranslation } from "react-i18next";
import { call } from "../../ipc/commands";
import { errorMessage } from "../../ipc/errors";
import type { FolderInfo } from "../../ipc/types";
import { performUndoableAction } from "../../keyboard/context";
import { useBetaUi } from "../../lib/betaUi";
import { queryClient } from "../../queries/client";
import { useAccounts, useFolders } from "../../queries/hooks";
import { useUi } from "../../stores/ui";
import { Button as KitButton } from "../kit/button/button";
import { Modal } from "../ui/Modal";
import s from "./overlays.module.css";

/** The accounts with nowhere to archive to: no Archive and no All Mail folder,
 *  the same test the backend makes before it rejects an archive. */
export function accountsWithoutArchive(accountIds: number[], folders: FolderInfo[]): number[] {
  return accountIds.filter(
    (id) => !folders.some((f) => f.accountId === id && (f.role === "archive" || f.role === "all")),
  );
}

/** Offered when archiving fails because an account has no Archive folder:
 *  create one on the server, then archive the threads. */
export function ArchiveFolderDialog() {
  const { t, i18n } = useTranslation();
  const prompt = useUi((st) => st.archiveFolderPrompt);
  const { data: folders } = useFolders(null, prompt != null);
  const { data: accounts } = useAccounts();
  const [busy, setBusy] = useState(false);
  const beta = useBetaUi();
  if (!prompt) return null;

  // Prefer the accounts the folder list confirms lack one; the backend skips
  // any account that already has one, so a stale list only costs a no-op.
  const lacking = accountsWithoutArchive(prompt.accountIds, folders ?? []);
  const targets = lacking.length > 0 ? lacking : prompt.accountIds;
  const names = targets.map((id) => accounts?.find((a) => a.id === id)?.email ?? `#${id}`);
  const body = t("common:archiveFolder.body", {
    count: names.length,
    accounts: names.join(", "),
  });

  const close = () => {
    if (!busy) useUi.getState().set({ archiveFolderPrompt: null });
  };
  const confirm = async () => {
    if (busy) return;
    setBusy(true);
    try {
      for (const accountId of targets) {
        await call("create_archive_folder", { accountId, language: i18n.language });
      }
      void queryClient.invalidateQueries({ queryKey: ["folders"] });
      // Archive only if the dialog is still the one the user agreed to.
      if (useUi.getState().archiveFolderPrompt === prompt) {
        useUi.getState().set({ archiveFolderPrompt: null });
        performUndoableAction("archive", prompt.threadIds);
      }
    } catch (err) {
      useUi.getState().set({ archiveFolderPrompt: null });
      useUi.getState().pushToast({
        kind: "error",
        message: t("commands:actionFailed", { detail: errorMessage(err) }),
      });
    } finally {
      setBusy(false);
    }
  };

  if (beta) {
    return (
      <Modal onClose={close} closeOnEsc title={t("common:archiveFolder.title")}>
        <p className={s.confirmText}>{body}</p>
        <div className={s.actions}>
          <KitButton variant="secondary" disabled={busy} onClick={close}>
            {t("common:action.cancel")}
          </KitButton>
          <KitButton autoFocus loading={busy} onClick={() => void confirm()}>
            {t("common:archiveFolder.create")}
          </KitButton>
        </div>
      </Modal>
    );
  }
  return (
    <Modal onClose={close} closeOnEsc labelledBy="archive-folder-title" className="p-5">
      <h2 id="archive-folder-title" className="text-lg font-semibold text-ink">
        {t("common:archiveFolder.title")}
      </h2>
      <p className="mt-3 text-base text-ink-muted">{body}</p>
      <div className="mt-5 flex justify-end gap-3">
        <button disabled={busy} className="rounded-control border border-hairline px-4 py-2 text-ink" onClick={close}>
          {t("common:action.cancel")}
        </button>
        <button
          autoFocus
          disabled={busy}
          aria-busy={busy}
          className="rounded-control bg-accent px-4 py-2 text-white hover:opacity-90 disabled:opacity-50"
          onClick={() => void confirm()}
        >
          {t("common:archiveFolder.create")}
        </button>
      </div>
    </Modal>
  );
}
