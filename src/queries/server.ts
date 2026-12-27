import { useQuery } from "@tanstack/react-query";
import i18n from "../i18n";
import { call } from "../ipc/commands";
import { errorMessage } from "../ipc/errors";
import type { ServerHostStatus, ServerMoveProgress, ServerStatus } from "../ipc/types";
import { oldCopies, thrownErrorKey } from "../lib/server";
import { useUi } from "../stores/ui";
import { queryClient } from "./client";

const statusKey = ["server", "status"] as const;
const moveKey = ["server", "move"] as const;
const hostKey = ["server", "host"] as const;
export const devicesKey = ["server", "devices"] as const;

/** Connection to the person's own server; `server:status` keeps it current. */
export const useServerStatus = () =>
  useQuery({ queryKey: statusKey, queryFn: () => call("server_status", {}), staleTime: 30_000 });

export const useServerMove = () =>
  useQuery({ queryKey: moveKey, queryFn: () => call("server_move_progress", {}), staleTime: 30_000 });

export const useServerHost = () =>
  useQuery({ queryKey: hostKey, queryFn: () => call("server_host_status", {}), staleTime: 5_000 });

export const useServerDevices = (enabled: boolean) =>
  useQuery({ queryKey: devicesKey, queryFn: () => call("server_devices", {}), enabled, staleTime: 5_000 });

/** Whether sent messages can be tracked. Not under "server", so that connecting
 *  or leaving refreshes it with everything else. */
export const useOpenTracking = () =>
  useQuery({ queryKey: ["openTracking"], queryFn: () => call("open_tracking_status", {}), staleTime: 5_000 });

export const setServerHost = (host: ServerHostStatus) => queryClient.setQueryData(hostKey, host);

/** Text for a failed `server_*` command. */
export function serverErrorText(err: unknown): string {
  const key = thrownErrorKey(err);
  return key ? i18n.t(key) : errorMessage(err);
}

export function receiveServerStatus(next: ServerStatus): void {
  const previous = queryClient.getQueryData<ServerStatus>(statusKey);
  queryClient.setQueryData(statusKey, next);
  if (!previous) return;
  // Another side now owns the mail: everything on screen may come from it.
  if (previous.moved !== next.moved || (previous.state === "off") !== (next.state === "off")) {
    void queryClient.invalidateQueries({ predicate: (q) => q.queryKey[0] !== "server" });
    void queryClient.invalidateQueries({ queryKey: devicesKey });
  } else if (previous.state !== next.state) {
    // A scheduled send may have just reached the server.
    void queryClient.invalidateQueries({ queryKey: ["threads"] });
    void queryClient.invalidateQueries({ queryKey: ["thread"] });
  }
  if (previous.state === next.state) return;
  if (next.state !== "certificate_changed" && next.state !== "other_server" && next.state !== "signed_out") return;
  const ui = useUi.getState();
  if (ui.panel === "settings") return;
  ui.pushToast({
    kind: "error",
    message: i18n.t(`server:toast.${next.state}`),
    durationMs: 20_000,
    actionLabel: i18n.t("server:toast.open"),
    onAction: () => useUi.getState().set({ panel: "settings", settingsTab: "sync" }),
  });
}

/** After reconnecting a reinstalled computer: its old sign-in is still valid.
 *  Only a suggestion, since the name alone can't prove it is the same one. */
export async function suggestOldCopies(): Promise<void> {
  if ((await call("server_status", {}).catch(() => null))?.state !== "online") return;
  const devices = await call("server_devices", {}).catch(() => []);
  if (oldCopies(devices).length === 0) return;
  useUi.getState().pushToast({
    kind: "info",
    message: i18n.t("server:devices.oldCopyToast"),
    durationMs: 20_000,
    actionLabel: i18n.t("server:devices.review"),
    onAction: () => useUi.getState().set({ panel: "settings", settingsTab: "sync" }),
  });
}

export const receiveServerMove = (progress: ServerMoveProgress) => {
  queryClient.setQueryData(moveKey, progress);
};
