import { useEffect } from "react";
import i18n from "../../i18n";
import { errorMessage } from "../../ipc/errors";
import { onEvent } from "../../ipc/events";
import type { Settings } from "../../ipc/types";
import { canPopOut, openComposeWindow } from "../../lib/composeWindow";
import { queryClient } from "../../queries/client";
import { setComposerRouter, useUi } from "../../stores/ui";
import { afterQueued } from "./Composer";

/**
 * Main-window side of pop-out compose windows:
 * - with Settings > "Open new messages and replies in a separate window" on,
 *   every composer the app opens goes to its own window instead;
 * - when a compose window finishes, this window refreshes and shows the
 *   result (Undo Send, Send & done, "Draft saved") where the user is.
 */
export function useComposeWindows() {
  useEffect(() => {
    if (!canPopOut()) return;
    const unroute = setComposerRouter((next) => {
      const settings = queryClient.getQueryData<Settings>(["settings"]);
      if (!settings?.composeInWindow) return false;
      void openComposeWindow(next).catch((err: unknown) => {
        const ui = useUi.getState();
        ui.pushToast({ kind: "error", message: i18n.t("compose:windowFailed", { detail: errorMessage(err) }) });
        // Don't lose what the user was about to write: open it here instead.
        ui.openComposer(next, { here: true });
      });
      return true;
    });
    const unlisten = onEvent("compose:window", (event) => {
      if (event.kind === "sent") {
        afterQueued(event.send);
        return;
      }
      void queryClient.invalidateQueries({ queryKey: ["threads"] });
      void queryClient.invalidateQueries({ queryKey: ["thread"] });
      if (event.kind === "saved") {
        useUi.getState().pushToast({ kind: "info", message: i18n.t("compose:draftSaved"), durationMs: 2500 });
      }
    });
    return () => {
      unroute();
      unlisten();
    };
  }, []);
}
