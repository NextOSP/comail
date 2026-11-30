import i18n from "../i18n";
import { errorMessage } from "../ipc/errors";
import { useUi } from "../stores/ui";

/** Keep the original event until Undo expires. Navigation leaves the timer
 * running, and closing the app during the grace period leaves the event intact. */
export function scheduleCalendarDelete(eventId: number, message: string, commit: () => Promise<unknown>) {
  const ui = useUi.getState();
  if (ui.pendingCalendarDeletes.includes(eventId)) return;
  const durationMs = 6000;
  let pending = true;
  const finish = () => {
    const state = useUi.getState();
    state.set({ pendingCalendarDeletes: state.pendingCalendarDeletes.filter((id) => id !== eventId) });
  };
  const endUndo = () => {
    const state = useUi.getState();
    state.dismissToast(toastId);
    if (state.lastUndo?.type === "calendarDelete" && state.lastUndo.undo === undo) state.set({ lastUndo: null });
  };
  const undo = () => {
    if (!pending) return;
    pending = false;
    clearTimeout(timer);
    endUndo();
    finish();
  };
  const toastId = ui.pushToast({
    kind: "info",
    message,
    actionLabel: i18n.t("common:action.undo"),
    durationMs,
    onAction: undo,
  });
  const timer = setTimeout(async () => {
    pending = false;
    endUndo();
    try {
      await commit();
    } catch (err) {
      useUi.getState().pushToast({ kind: "error", message: errorMessage(err) });
    } finally {
      finish();
    }
  }, durationMs);
  ui.set({ pendingCalendarDeletes: [...ui.pendingCalendarDeletes, eventId], lastUndo: { type: "calendarDelete", undo } });
}
