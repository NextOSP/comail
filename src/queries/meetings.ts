import { useQuery } from "@tanstack/react-query";
import i18n from "../i18n";
import { call } from "../ipc/commands";
import type { CalendarEvent, MeetingProvider, StuckChange } from "../ipc/types";
import { useUi } from "../stores/ui";
import { useAccounts } from "./hooks";

export function useZoomStatus() {
  return useQuery({
    queryKey: ["zoomStatus"],
    queryFn: () => call("zoom_status", {}),
    staleTime: 60_000,
  });
}

export function useStuckChanges() {
  return useQuery({
    queryKey: ["stuckChanges"],
    queryFn: () => call("list_stuck_changes", {}),
    staleTime: 60_000,
  });
}

export function stuckChangeText({ service, change, title, error }: StuckChange): string {
  return i18n.t(`calendar:stuck.${service}_${change}`, { title: title || i18n.t("calendar:noTitle"), error });
}

/** Looks up the services an account can create meetings with: Teams on
 *  Microsoft accounts, Zoom on any once it is connected. */
export function useMeetingProviders(): (accountId: number | null) => MeetingProvider[] {
  const { data: accounts } = useAccounts();
  const { data: zoom } = useZoomStatus();
  return (accountId) => {
    const microsoft = accounts?.find((a) => a.id === accountId)?.provider === "microsoft";
    return [...(microsoft ? (["teams"] as const) : []), ...(zoom?.connected ? (["zoom"] as const) : [])];
  };
}

/** Tell the person when a saved event is still missing something: its link,
 *  or the copy on Outlook or Zoom. Returns whether there was anything. */
export function reportEventSync(event: CalendarEvent): boolean {
  const { pushToast } = useUi.getState();
  if (event.syncError) {
    pushToast({ kind: "error", message: i18n.t("calendar:meeting.syncError", { error: event.syncError }) });
    return true;
  }
  if (event.meetingPending) {
    pushToast({ kind: "info", message: i18n.t("calendar:meeting.pendingToast"), durationMs: 6000 });
    return true;
  }
  return false;
}
