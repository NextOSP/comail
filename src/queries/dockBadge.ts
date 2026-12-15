import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import i18n from "../i18n";
import { call } from "../ipc/commands";
import { MOCK_MODE } from "../ipc/mock";
import { useSettings, useUnreadCounts } from "./hooks";

/**
 * Mirror the unread count onto the app icon (macOS Dock badge) and the tray
 * icon (drawn on Windows and Linux, plus its tooltip everywhere). Each has
 * its own switch; both count what the badge source picks. Mount once.
 */
export function useDockBadge() {
  const { t } = useTranslation();
  const { data: settings } = useSettings();
  const dock = !MOCK_MODE && (settings?.dockBadgeEnabled ?? true);
  const tray = !MOCK_MODE && (settings?.trayBadgeEnabled ?? true);
  // null account = unread across all accounts; kept fresh by the
  // ["unreadCounts"] invalidations on mail:new / mail:updated.
  const { data: counts } = useUnreadCounts(null, dock || tray);
  const unread = settings?.dockBadgeSource === "important" ? counts?.important : counts?.inbox;
  const dockCount = dock ? unread : 0;
  const trayCount = tray ? unread : 0;

  useEffect(() => {
    if (MOCK_MODE) return;
    if (dockCount === undefined) return; // still loading: keep the current badge
    void import("@tauri-apps/api/window")
      .then(({ getCurrentWindow }) =>
        // undefined clears the badge; badges aren't supported everywhere.
        getCurrentWindow().setBadgeCount(dockCount > 0 ? dockCount : undefined),
      )
      .catch(() => {});
  }, [dockCount]);

  const tooltip =
    trayCount && trayCount > 0
      ? t("common:tray.unread", { count: trayCount, n: trayCount.toLocaleString(i18n.language) })
      : "Slim Email";
  useEffect(() => {
    if (MOCK_MODE) return;
    if (trayCount === undefined) return; // still loading
    void call("set_tray_unread", { count: Math.max(0, trayCount), tooltip }).catch(() => {});
  }, [trayCount, tooltip]);
}
