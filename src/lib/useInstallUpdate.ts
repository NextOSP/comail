import type { TFunction } from "i18next";
import { create } from "zustand";
import { errorMessage } from "../ipc/errors";
import { checkForUpdate, relaunchAfterUpdate, type UpdateInfo } from "../ipc/updater";
import { setAvailableUpdate } from "./availableUpdate";

type InstallStatus =
  | { kind: "preparing" }
  | { kind: "downloading"; percent: number | null }
  | { kind: "ready"; version: string }
  | { kind: "installing" }
  | { kind: "error"; message: string; retry: "download" | "restart" };

export const useUpdateInstallStatus = create<{ status: InstallStatus | null }>(() => ({ status: null }));
const setStatus = (status: InstallStatus | null) => useUpdateInstallStatus.setState({ status });

// The updater holds the verified download in a native resource. Keep it
// across layout changes and periodic checks until the user chooses to install.
let staged: UpdateInfo | null = null;

export function updateStatusText(status: InstallStatus | null, t: TFunction): string {
  switch (status?.kind) {
    case "preparing": return t("settings:about.preparingUpdate");
    case "downloading": return status.percent == null
      ? t("settings:about.downloadingUnknown")
      : t("settings:about.downloading", { percent: status.percent });
    case "ready": return t("settings:about.restartInstall");
    case "installing": return t("settings:about.installing");
    case "error": return status.message;
    default: return "";
  }
}

/** Automatic downloads never advance an existing download or restart the app. */
export async function downloadAvailableUpdateAutomatically(): Promise<void> {
  if (useUpdateInstallStatus.getState().status === null) await advanceUpdate();
}

/** First click downloads. A separate click installs and restarts. */
export async function advanceUpdate(): Promise<void> {
  const status = useUpdateInstallStatus.getState().status;
  if (status?.kind === "preparing" || status?.kind === "downloading" || status?.kind === "installing") return;

  if (status?.kind === "ready" || (status?.kind === "error" && status.retry === "restart")) {
    setStatus({ kind: "installing" });
    let installed = status.kind === "error";
    const update = staged;
    staged = null;
    try {
      if (update) {
        try {
          await update.install();
          installed = true;
        } finally {
          await update.close().catch(() => {});
        }
      }
      await relaunchAfterUpdate();
      setAvailableUpdate(null);
      setStatus(null);
    } catch (err) {
      setStatus({ kind: "error", message: errorMessage(err), retry: installed ? "restart" : "download" });
    }
    return;
  }

  setStatus({ kind: "preparing" });
  let update: UpdateInfo | null = null;
  try {
    update = await checkForUpdate();
    setAvailableUpdate(update?.version ?? null);
    if (!update) {
      setStatus(null);
      return;
    }
    setStatus({ kind: "downloading", percent: null });
    await update.download(({ fraction }) => {
      // The final event can precede verification and resource creation.
      const percent = fraction == null ? null : Math.max(0, Math.min(99, Math.floor(fraction * 100)));
      const previous = useUpdateInstallStatus.getState().status;
      if (previous?.kind === "downloading" && previous.percent !== percent) {
        setStatus({ kind: "downloading", percent });
      }
    });
    staged = update;
    setStatus({ kind: "ready", version: update.version });
  } catch (err) {
    await update?.close().catch(() => {});
    setStatus({ kind: "error", message: errorMessage(err), retry: "download" });
  }
}
