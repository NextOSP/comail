import type { ServerStatus } from "../../../ipc/types";
import { nextStep } from "../../../lib/server";
import { receiveServerStatus } from "../../../queries/server";
import { ConnectDialog, type ConnectPurpose } from "./ConnectDialog";
import { DisconnectDialog } from "./DisconnectDialog";
import { MoveDialog } from "./MoveDialog";
import { PairDialog } from "./PairDialog";
import { RecoveryKeyDialog } from "./RecoveryKeyDialog";

export type OpenDialog = ConnectPurpose | "recovery" | "move" | "pair" | "disconnect";

/** After connecting, one thing follows another: the recovery key, then the
 *  move, then nothing. */
export function afterConnecting(
  next: ServerStatus,
  setDialog: (dialog: OpenDialog | null) => void,
  onSettled?: () => void,
): void {
  receiveServerStatus(next);
  const step = nextStep(next);
  setDialog(step);
  if (!step) onSettled?.();
}

/** The server dialogs, for Settings and for the first start. */
export function ServerDialogs({
  status,
  dialog,
  setDialog,
  onSettled,
}: {
  status: ServerStatus;
  dialog: OpenDialog | null;
  setDialog: (dialog: OpenDialog | null) => void;
  /** Connected, with nothing left to do. */
  onSettled?: () => void;
}) {
  const close = () => setDialog(null);
  const goOn = (next: ServerStatus) => afterConnecting(next, setDialog, onSettled);
  switch (dialog) {
    case null:
      return null;
    case "recovery":
      // Putting the key off doesn't put off the question about the move.
      return <RecoveryKeyDialog onClose={() => setDialog(status.moved ? null : "move")} onKept={goOn} />;
    case "move":
      return (
        <MoveDialog
          status={status}
          onClose={() => {
            close();
            if (status.moved) onSettled?.();
          }}
        />
      );
    case "pair":
      return <PairDialog hostedHere={status.hostedHere} onClose={close} />;
    case "disconnect":
      return <DisconnectDialog status={status} onClose={close} />;
    default:
      return (
        <ConnectDialog
          purpose={dialog}
          status={status}
          onClose={close}
          onConnected={goOn}
          onDisconnect={() => setDialog("disconnect")}
        />
      );
  }
}
