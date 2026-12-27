import { useEffect } from "react";
import i18n from "../i18n";
import { call } from "../ipc/commands";
import { onEvent, subscribeEvent } from "../ipc/events";
import { MOCK_MODE } from "../ipc/mock";
import type {
  AccountStateEvent,
  CalendarEvent,
  NewEventInfo,
  Settings,
  SyncProgressEvent,
  SyncStatus,
} from "../ipc/types";
import { openWaitingMailto, receiveMailtos } from "../lib/mailtoQueue";
import { handleNotificationAction, meetingReminderOptions } from "../lib/meetingReminder";
import { extendStartupQuiet, markSoundsReady, playSound } from "../lib/sound";
import { normalizeSyncStatus } from "../lib/syncStatus";
import { describeSendFailure } from "../lib/sendError";
import { useUi } from "../stores/ui";
import { queryClient } from "./client";
import { handlePermanentDeleteState } from "./permanentDelete";
import { stuckChangeText } from "./meetings";
import { receiveServerMove, receiveServerStatus } from "./server";
import { dateLocale } from "../lib/dateLocale";

let notifyPermission: boolean | null = null;

// Sends that auth-paused and already have a "sign in again" warning on screen,
// keyed by action id -> toast id. A stuck send retries every sync cycle, so this
// collapses the repeats into one persistent toast that clears when the send
// finally goes through, fails, or is cancelled.
const pausedSendToasts = new Map<number, number>();

/** Mark mail-derived queries stale and refetch the ones currently on screen. */
async function refreshMailQueries() {
  await Promise.all([
    queryClient.invalidateQueries({ queryKey: ["threads"] }),
    queryClient.invalidateQueries({ queryKey: ["bundles"] }),
    queryClient.invalidateQueries({ queryKey: ["unreadCounts"] }),
    queryClient.invalidateQueries({ queryKey: ["accounts"] }),
    queryClient.invalidateQueries({ queryKey: ["emailStats"] }),
    queryClient.invalidateQueries({ queryKey: ["subscriptions"] }),
  ]);
}

/** Setting + OS-permission gate shared by every desktop notification. */
async function notificationsAllowed(): Promise<boolean> {
  const settings = queryClient.getQueryData<Settings>(["settings"]);
  if (settings && !settings.notificationsEnabled) return false;
  const { isPermissionGranted, requestPermission } = await import(
    "@tauri-apps/plugin-notification"
  );
  if (notifyPermission == null) {
    notifyPermission = await isPermissionGranted();
    if (!notifyPermission) {
      notifyPermission = (await requestPermission()) === "granted";
    }
  }
  return notifyPermission;
}

/** Bring the (possibly tray-hidden) window forward. Best-effort. */
async function focusMainWindow() {
  if (MOCK_MODE) return;
  try {
    await call("focus_main_window", {});
  } catch {
    // best-effort
  }
}

/** Desktop reminder before a meeting starts; clicking it joins the call. */
async function notifyMeetingReminder(event: CalendarEvent, occurrenceStart: number) {
  if (MOCK_MODE) return;
  try {
    if (!(await notificationsAllowed())) return;
    const plugin = await import("@tauri-apps/plugin-notification");

    const time = new Date(occurrenceStart).toLocaleTimeString(dateLocale(), {
      hour: "2-digit",
      minute: "2-digit",
      hour12: false,
    });
    const where = event.location && !event.location.startsWith("http") ? ` · ${event.location}` : "";
    plugin.sendNotification({
      ...meetingReminderOptions(event.joinUrl),
      title: event.summary ?? i18n.t("calendar:noTitle"),
      body: i18n.t("calendar:reminderBody", { time }) + where,
    });
  } catch {
    // notifications are best-effort
  }
}

/** Desktop notification for new calendar events an incremental sync pulled in. */
async function notifyNewEvents(events: NewEventInfo[]) {
  if (MOCK_MODE || events.length === 0) return;
  try {
    if (!(await notificationsAllowed())) return;
    const { sendNotification } = await import("@tauri-apps/plugin-notification");

    if (events.length === 1) {
      const ev = events[0];
      const when = ev.allDay
        ? new Date(ev.startsAt).toLocaleDateString(dateLocale(), {
            month: "short",
            day: "numeric",
          })
        : new Date(ev.startsAt).toLocaleString(dateLocale(), {
            month: "short",
            day: "numeric",
            hour: "2-digit",
            minute: "2-digit",
            hour12: false,
          });
      sendNotification({
        title: ev.summary ?? i18n.t("calendar:noTitle"),
        body: i18n.t("calendar:newEventBody", { when }),
      });
    } else {
      sendNotification({
        title: "Slim Email",
        body: i18n.t("calendar:newEvents", { count: events.length }),
      });
    }
  } catch {
    // notifications are best-effort
  }
}

/** Wire backend push events into targeted query invalidations. Mount once. */
export function useBackendEvents() {
  useEffect(() => {
    let disposed = false;
    let off: (() => void) | undefined;
    let reads = Promise.resolve();
    const receive = () => {
      reads = reads.then(async () => {
        const urls = await call("take_pending_mailtos", {});
        receiveMailtos(urls);
      }).catch(() => {
        // A later notification or window activation can retrieve queued links.
      });
    };
    // Listen first, then read links delivered while the webview was starting.
    void subscribeEvent("deeplink:mailto", receive).then((unsubscribe) => {
      if (disposed) return unsubscribe();
      off = unsubscribe;
      receive();
    }).catch(() => { if (!disposed) receive(); });
    const stopObserving = useUi.subscribe((next, prev) => {
      if (!next.composer && prev.composer) queueMicrotask(openWaitingMailto);
    });
    window.addEventListener("focus", receive);
    return () => {
      disposed = true;
      off?.();
      stopObserving();
      window.removeEventListener("focus", receive);
    };
  }, []);
  // Clicking any desktop notification should bring the app forward - the window
  // is hidden to the tray on close, so macOS activating the process alone shows
  // nothing. Registered once, independent of the backend-event listeners below.
  useEffect(() => {
    if (MOCK_MODE) return;
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void (async () => {
      try {
        const { onAction } = await import("@tauri-apps/plugin-notification");
        if (typeof onAction !== "function") return;
        const listener = await onAction((action) => {
          if (cancelled) return;
          handleNotificationAction(action, focusMainWindow, (url) => {
            void import("@tauri-apps/plugin-opener").then(({ openUrl }) => openUrl(url)).catch(() => {});
          });
        });
        if (cancelled) void listener.unregister();
        else unlisten = () => void listener.unregister();
      } catch {
        // platform without notification actions
      }
    })();
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    const offs = [
      onEvent("mail:new", () => {
        void queryClient.invalidateQueries({ queryKey: ["threads"] });
        void queryClient.invalidateQueries({ queryKey: ["bundles"] });
        void queryClient.invalidateQueries({ queryKey: ["unreadCounts"] });
        void queryClient.invalidateQueries({ queryKey: ["emailStats"] });
        void queryClient.invalidateQueries({ queryKey: ["subscriptions"] });
        // calendar invites arrive by mail
        void queryClient.invalidateQueries({ queryKey: ["events"] });
        playSound("new-email");
      }),
      onEvent("mail:updated", ({ threadIds }) => {
        void queryClient.invalidateQueries({ queryKey: ["threads"] });
        void queryClient.invalidateQueries({ queryKey: ["bundles"] });
        void queryClient.invalidateQueries({ queryKey: ["unreadCounts"] });
        void queryClient.invalidateQueries({ queryKey: ["subscriptions"] });
        for (const id of threadIds) {
          void queryClient.invalidateQueries({ queryKey: ["thread", id] });
        }
      }),
      onEvent("thread:woke", ({ threadId }) => {
        void queryClient.invalidateQueries({ queryKey: ["threads"] });
        void queryClient.invalidateQueries({ queryKey: ["bundles"] });
        void queryClient.invalidateQueries({ queryKey: ["thread", threadId] });
      }),
      onEvent("followup:due", ({ threadId }) => {
        // "Remind me if no reply" came due: the thread is back in the inbox.
        void queryClient.invalidateQueries({ queryKey: ["threads"] });
        void queryClient.invalidateQueries({ queryKey: ["bundles"] });
        void queryClient.invalidateQueries({ queryKey: ["thread", threadId] });
        useUi.getState().pushToast({
          kind: "info",
          message: i18n.t("common:followUp.dueToast"),
          actionLabel: i18n.t("common:followUp.open"),
          onAction: () => useUi.getState().openThread(threadId),
          durationMs: 10_000,
        });
      }),
      onEvent("action:state", ({ actionId, kind, state, error, messageKey }) => {
        const ui = useUi.getState();
        if (kind === "delete_permanently") {
          handlePermanentDeleteState({ actionId, kind, state, error, messageKey });
          return;
        }
        const needsDeliveryReview = state === "unconfirmed" || state === "accepted";
        // Clear the send's undo state once it reaches a terminal (or paused)
        // state, so the "Sending…" badge doesn't linger after the send finished,
        // failed, or stalled waiting on re-authentication.
        if (
          (state === "done" || state === "failed" || state === "paused" || needsDeliveryReview) &&
          ui.lastUndo?.type === "send" &&
          ui.lastUndo.actionId === actionId
        ) {
          ui.set({ lastUndo: null });
        }
        // Once a paused send resolves (sent, gave up, or was cancelled), drop its
        // lingering "sign in again" toast.
        if (state === "done" || state === "failed" || state === "cancelled" || needsDeliveryReview) {
          const toastId = pausedSendToasts.get(actionId);
          if (toastId != null) {
            ui.dismissToast(toastId);
            pausedSendToasts.delete(actionId);
          }
        }
        if (state === "failed" || needsDeliveryReview) {
          const detail = messageKey
            ? i18n.t(`errors:${messageKey}`, { defaultValue: error ?? i18n.t("errors:unknown") })
            : error ?? i18n.t("errors:unknown");
          ui.pushToast({
            kind: "error",
            message: state === "unconfirmed"
              ? i18n.t("thread:sendUnconfirmedTitle")
              : state === "accepted"
                ? i18n.t("thread:sendAcceptedTitle")
                : kind === "send" && !messageKey
                  ? sendFailureText(error)
                  : i18n.t("commands:actionFailed", { detail }),
            ...(kind === "send" && !messageKey && state === "failed" && error && copyDetails(error)),
          });
          void queryClient.invalidateQueries({ queryKey: ["threads"] });
          void queryClient.invalidateQueries({ queryKey: ["bundles"] });
          void queryClient.invalidateQueries({ queryKey: ["thread"] });
        } else if (state === "paused") {
          // The send couldn't authenticate: it's parked in the outbox, not sent.
          // Warn once (retries keep the same action id) with a persistent,
          // actionable toast instead of leaving the message to vanish silently.
          if (!pausedSendToasts.has(actionId)) {
            const failure = describeSendFailure(error);
            const t = (key: string, opts?: Record<string, unknown>) =>
              i18n.t(`thread:sendError.${key}`, opts);
            const toastId = ui.pushToast({
              kind: "error",
              title: t("title"),
              message:
                failure.kind === "adminDisabledSmtp"
                  ? t("smtpDisabledBody")
                  : failure.kind === "other" && failure.reason
                    ? t("pausedReasonBody", { reason: failure.reason })
                    : t("signInBody"),
              durationMs: 60 * 60 * 1000,
              // Signing in again can't fix a setting only an admin can change:
              // point at the provider's how-to instead of Account settings.
              ...(failure.helpUrl
                ? {
                    actionLabel: t("howToFix"),
                    onAction: () => {
                      const url = failure.helpUrl!;
                      void import("@tauri-apps/plugin-opener")
                        .then(({ openUrl }) => openUrl(url))
                        .catch(() => {});
                    },
                  }
                : {
                    actionLabel: t("accountSettings"),
                    onAction: () =>
                      useUi.getState().set({ panel: "settings", settingsTab: "accounts" }),
                  }),
              ...(error && copyDetails(error)),
            });
            pausedSendToasts.set(actionId, toastId);
          }
          void queryClient.invalidateQueries({ queryKey: ["threads"] });
          void queryClient.invalidateQueries({ queryKey: ["bundles"] });
          void queryClient.invalidateQueries({ queryKey: ["thread"] });
        } else if (state === "done") {
          void queryClient.invalidateQueries({ queryKey: ["threads"] });
          void queryClient.invalidateQueries({ queryKey: ["bundles"] });
          void queryClient.invalidateQueries({ queryKey: ["emailStats"] });
        }
      }),
      onEvent("network:state", ({ online }) => {
        useUi.getState().set({ offline: !online });
      }),
      onEvent("calendar:updated", () => {
        void queryClient.invalidateQueries({ queryKey: ["events"] });
        void queryClient.invalidateQueries({ queryKey: ["messageEvents"] });
        void queryClient.invalidateQueries({ queryKey: ["calendars"] });
      }),
      onEvent("contacts:updated", ({ changed }) => {
        void queryClient.invalidateQueries({ queryKey: ["contactServers"] });
        if (changed) {
          // Address-book names replace header names for senders.
          void queryClient.invalidateQueries({ queryKey: ["contactCard"] });
          void queryClient.invalidateQueries({ queryKey: ["threads"] });
          void queryClient.invalidateQueries({ queryKey: ["bundles"] });
          void queryClient.invalidateQueries({ queryKey: ["thread"] });
        }
      }),
      onEvent("calendar:new", ({ events }) => {
        void queryClient.invalidateQueries({ queryKey: ["events"] });
        void notifyNewEvents(events);
      }),
      onEvent("calendar:reminder", ({ event, occurrenceStart }) => {
        void notifyMeetingReminder(event, occurrenceStart);
      }),
      onEvent("calendar:conflict", ({ summary }) => {
        useUi.getState().pushToast({
          kind: "error",
          message: i18n.t("calendar:syncConflict", {
            summary: summary ?? i18n.t("calendar:noTitle"),
          }),
        });
        void queryClient.invalidateQueries({ queryKey: ["events"] });
      }),
      onEvent("calendar:stuck", ({ change }) => {
        void queryClient.invalidateQueries({ queryKey: ["stuckChanges"] });
        if (change) useUi.getState().pushToast({ kind: "error", message: stuckChangeText(change) });
      }),
      onEvent("server:status", receiveServerStatus),
      onEvent("server:move:progress", receiveServerMove),
      onEvent("intent:search", (query) => {
        // Siri / Shortcuts "Search Mail": land on search results for the query.
        const ui = useUi.getState();
        ui.set({ panel: null });
        ui.openSearch({ query, focusList: query.trim() !== "" });
      }),
    ];
    return () => offs.forEach((off) => off());
  }, []);

  useEffect(() => {
    let cancelled = false;
    let subscriptionsReady = false;
    let eventRevision = 0;
    let lastRecoveryAt = 0;
    const unlisteners: Array<() => void> = [];
    const foregroundSeen = new Set<number>();
    const authoritativeAccounts = new Set<number>();

    const observeStatus = (status: SyncStatus, previous: SyncStatus | undefined) => {
      if (status.foregroundPhase === "inbox") {
        foregroundSeen.add(status.accountId);
        // A foreground catch-up may outlast the fixed startup grace period.
        extendStartupQuiet();
        return;
      }

      const hadForegroundWork =
        previous?.foregroundPhase === "inbox" || foregroundSeen.has(status.accountId);
      foregroundSeen.delete(status.accountId);
      if (hadForegroundWork) {
        markSoundsReady();
        void refreshMailQueries();
      }
    };

    const applyStatus = (value: unknown, fromEvent = true) => {
      const status = normalizeSyncStatus(value);
      if (!status || cancelled) return;
      if (fromEvent) eventRevision += 1;
      const previous = useUi.getState().syncStatuses[status.accountId];
      useUi.getState().upsertSyncStatus(status);
      observeStatus(status, previous);
    };

    const applySnapshot = (statuses: SyncStatus[]) => {
      const previous = useUi.getState().syncStatuses;
      useUi.getState().replaceSyncStatuses(statuses);
      for (const status of statuses) observeStatus(status, previous[status.accountId]);

      // The subscribed authoritative snapshot makes an idle startup safe: the
      // backend has already established its no-notification startup baseline.
      if (statuses.every((status) => status.foregroundPhase === "idle")) {
        markSoundsReady();
      }
    };

    const refreshStatusSnapshot = async () => {
      if (!subscriptionsReady || cancelled) return;
      try {
        // If an event lands while the command is in flight, discard that
        // potentially older response and read once more. This preserves the
        // subscribe-then-snapshot ordering guarantee without UI flicker.
        for (let attempt = 0; attempt < 2; attempt += 1) {
          const revisionBefore = eventRevision;
          const rawStatuses = await call("get_sync_status", {});
          const statuses = rawStatuses
            .map(normalizeSyncStatus)
            .filter((status): status is SyncStatus => status != null);
          if (cancelled) return;
          if (revisionBefore === eventRevision) {
            for (const raw of rawStatuses) {
              if (Object.prototype.hasOwnProperty.call(raw, "foregroundPhase")) {
                authoritativeAccounts.add(raw.accountId);
              }
            }
            applySnapshot(statuses);
            return;
          }
        }
      } catch {
        // Transient startup/focus failures are retried on the next recovery.
      }
    };

    const legacyProgress = (progress: SyncProgressEvent): SyncStatus => {
      const previous = useUi.getState().syncStatuses[progress.accountId];
      if (progress.phase === "idle") {
        return {
          accountId: progress.accountId,
          state: "idle",
          foregroundPhase: "idle",
          background: previous?.background ?? null,
        };
      }
      if (progress.phase === "bodies" || progress.phase === "history") {
        return {
          accountId: progress.accountId,
          state: "idle",
          foregroundPhase: "idle",
          background: {
            phase: progress.phase === "bodies" ? "content" : "headers",
            done: progress.done,
            total: progress.total,
            failed: 0,
          },
        };
      }

      // Legacy headers only represent foreground work when they belong to the
      // Inbox. Other folders become passive history progress.
      const inbox = progress.phase === "folders" || progress.folder.toUpperCase() === "INBOX";
      return {
        accountId: progress.accountId,
        state: inbox ? "syncing" : "idle",
        foregroundPhase: inbox ? "inbox" : "idle",
        background: inbox
          ? previous?.background ?? null
          : { phase: "headers", done: progress.done, total: progress.total, failed: 0 },
      };
    };

    const legacyAccountState = ({ accountId, syncState }: AccountStateEvent): SyncStatus => {
      const previous = useUi.getState().syncStatuses[accountId];
      const foregroundPhase = syncState === "syncing" ? "inbox" : "idle";
      return {
        accountId,
        state: syncState,
        foregroundPhase,
        background: previous?.background ?? null,
      };
    };

    void (async () => {
      const installed = await Promise.all([
        subscribeEvent("sync:status", (status) => {
          authoritativeAccounts.add(status.accountId);
          applyStatus(status);
        }),
        subscribeEvent("sync:progress", (progress) => {
          if (!authoritativeAccounts.has(progress.accountId)) {
            applyStatus(legacyProgress(progress));
          }
        }),
        subscribeEvent("account:state", (state) => {
          void queryClient.invalidateQueries({ queryKey: ["accounts"] });
          if (!authoritativeAccounts.has(state.accountId)) {
            applyStatus(legacyAccountState(state));
          }
        }),
      ]);
      if (cancelled) {
        installed.forEach((off) => off());
        return;
      }
      unlisteners.push(...installed);
      subscriptionsReady = true;
      await refreshStatusSnapshot();
    })().catch(() => {
      // A focus recovery will retry the authoritative read if listener setup or
      // the initial IPC request failed during startup.
    });

    const recoverVisibleMail = () => {
      if (document.visibilityState === "hidden") return;
      const now = Date.now();
      if (now - lastRecoveryAt < 250) return;
      lastRecoveryAt = now;
      void refreshMailQueries();
      void refreshStatusSnapshot();
      // Back from sleep: the reconnect backoff timer doesn't advance while the
      // Mac sleeps, so nudge an offline actor to retry right away.
      if (useUi.getState().offline) void call("sync_now", {}).catch(() => {});
    };
    const onVisibility = () => {
      if (document.visibilityState === "visible") recoverVisibleMail();
    };
    window.addEventListener("focus", recoverVisibleMail);
    document.addEventListener("visibilitychange", onVisibility);

    return () => {
      cancelled = true;
      window.removeEventListener("focus", recoverVisibleMail);
      document.removeEventListener("visibilitychange", onVisibility);
      unlisteners.forEach((off) => off());
    };
  }, []);
}

/** One line for a send that failed for good: the server's reason, trimmed. */
function sendFailureText(error: string | null | undefined): string {
  const failure = describeSendFailure(error);
  if (failure.kind === "adminDisabledSmtp") return i18n.t("thread:sendError.smtpDisabled");
  return failure.reason
    ? i18n.t("thread:sendError.failed", { reason: failure.reason })
    : i18n.t("thread:sendError.failedPlain");
}

/** "Copy details": the server's full answer, for an admin or a bug report. */
function copyDetails(error: string) {
  return {
    secondaryLabel: i18n.t("thread:sendError.copyDetails"),
    onSecondary: () => {
      void navigator.clipboard?.writeText(error).then(() =>
        useUi.getState().pushToast({ kind: "info", message: i18n.t("thread:sendError.copied") }),
      );
    },
  };
}
