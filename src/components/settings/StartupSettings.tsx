import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { call } from "../../ipc/commands";
import { errorMessage } from "../../ipc/errors";
import type { Settings } from "../../ipc/types";
import { IS_MAC } from "../../lib/format";
import { queryClient } from "../../queries/client";
import { updateSettings } from "../../queries/settings";
import { useUi } from "../../stores/ui";
import { SettingRow, SettingsGroup, Toggle } from "./panelKit";

const AUTOSTART_KEY = ["autostart"];

/**
 * Startup: start comail when the user signs in (an OS login item the backend
 * registers), and whether such a launch keeps the window hidden in the tray.
 */
export function StartupSection({ settings }: { settings: Settings }) {
  const { t } = useTranslation();
  const pushToast = useUi((s) => s.pushToast);
  const [busy, setBusy] = useState(false);
  // The login item lives in the OS (a user may also remove it there), so ask
  // rather than keeping a copy in settings.
  const { data: autostart } = useQuery({
    queryKey: AUTOSTART_KEY,
    queryFn: () => call("autostart_enabled", {}),
    staleTime: 0,
  });

  const setAutostart = async (enabled: boolean) => {
    setBusy(true);
    try {
      queryClient.setQueryData(AUTOSTART_KEY, await call("set_autostart", { enabled }));
    } catch (err) {
      pushToast({ kind: "error", message: t("settings:startup.autostartFailed", { detail: errorMessage(err) }) });
      void queryClient.invalidateQueries({ queryKey: AUTOSTART_KEY });
    } finally {
      setBusy(false);
    }
  };

  return (
    <SettingsGroup title={t("settings:groups.startup")}>
      <SettingRow label={t("settings:startup.autostartLabel")} hint={t("settings:startup.autostartHint")}>
        <Toggle
          label={t("settings:startup.autostartLabel")}
          checked={autostart === true}
          disabled={autostart === undefined || busy}
          onChange={(enabled) => void setAutostart(enabled)}
        />
      </SettingRow>
      <SettingRow
        label={t("settings:startup.minimizedLabel")}
        hint={IS_MAC ? t("settings:startup.minimizedHintMac") : t("settings:startup.minimizedHint")}
      >
        <Toggle
          label={t("settings:startup.minimizedLabel")}
          checked={settings.startMinimized}
          onChange={(startMinimized) => void updateSettings({ startMinimized })}
        />
      </SettingRow>
    </SettingsGroup>
  );
}
