import { useCallback } from "react";
import { useTranslation } from "react-i18next";
import { create } from "zustand";
import { errorMessage } from "../ipc/errors";
import { installUpdate, type UpdateInfo } from "../ipc/updater";
import { useUi } from "../stores/ui";

type InstallStatus =
  | { kind: "installing"; message: string; progress: number | null }
  | { kind: "error"; message: string };

const useInstallation = create<{ status: InstallStatus | null }>(() => ({ status: null }));

export function useUpdateInstallStatus() {
  return useInstallation((state) => state.status);
}

export function clearUpdateInstallError() {
  if (useInstallation.getState().status?.kind === "error") {
    useInstallation.setState({ status: null });
  }
}

/** Keep a single install in progress across the startup and Settings flows. */
export function useInstallUpdate(presentation: "toast" | "inline" = "toast") {
  const { t } = useTranslation();
  const pushToast = useUi((s) => s.pushToast);
  const updateToast = useUi((s) => s.updateToast);
  const dismissToast = useUi((s) => s.dismissToast);

  return useCallback(
    (update: UpdateInfo) => {
      if (useInstallation.getState().status?.kind === "installing") return;
      const message = t("settings:about.preparingUpdate");
      useInstallation.setState({ status: { kind: "installing", message, progress: null } });
      const id = presentation === "toast"
        ? pushToast({ kind: "info", message, progress: null, durationMs: 10 * 60 * 1000 })
        : null;

      void installUpdate(update, ({ fraction }) => {
        const percent = fraction != null ? Math.round(fraction * 100) : null;
        const message = percent == null
          ? t("settings:about.downloadingUnknown")
          : percent >= 100
            ? t("settings:about.installing")
            : t("settings:about.downloading", { percent });
        // Installation itself has no measurable total.
        const progress = percent != null && percent >= 100 ? null : fraction;
        useInstallation.setState({ status: { kind: "installing", message, progress } });
        if (id != null) updateToast(id, { message, progress });
      }).catch((err) => {
        const message = errorMessage(err);
        useInstallation.setState({ status: { kind: "error", message } });
        if (id != null) {
          dismissToast(id);
          pushToast({ kind: "error", message });
        }
      });
    },
    [presentation, t, pushToast, updateToast, dismissToast],
  );
}
