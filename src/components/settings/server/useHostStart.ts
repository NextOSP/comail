import { useState } from "react";
import { call } from "../../../ipc/commands";
import type { ServerStatus } from "../../../ipc/types";
import { serverErrorText, setServerHost } from "../../../queries/server";
import { useUi } from "../../../stores/ui";

/** Start the server on this computer (or go back to the one already here) and
 *  connect to it. */
export function useHostStart(onHosted: (status: ServerStatus) => void) {
  const [starting, setStarting] = useState(false);
  const start = async (startAtSignIn: boolean) => {
    setStarting(true);
    try {
      const host = await call("server_host_start", { startAtSignIn });
      setServerHost(host);
      if (host.state === "running") onHosted(await call("server_status", {}));
    } catch (err) {
      useUi.getState().pushToast({ kind: "error", message: serverErrorText(err) });
    } finally {
      setStarting(false);
    }
  };
  return { starting, start };
}
