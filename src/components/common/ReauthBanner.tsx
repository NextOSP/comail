import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { call } from "../../ipc/commands";
import { errorMessage } from "../../ipc/errors";
import { queryClient } from "../../queries/client";
import { useAccounts } from "../../queries/hooks";
import { useServerStatus } from "../../queries/server";
import { relativeTime } from "../../lib/format";
import { serverTrouble } from "../../lib/server";
import { useUi } from "../../stores/ui";
import { Button } from "../ui/Button";

/**
 * Inbox-level warning for accounts whose sign-in expired (`needs_reauth`).
 * Shown above the tab bar for every disconnected account regardless of the
 * account filter, with the browser reauth one click away; previously the state
 * was only discoverable inside the account dropdown or Settings.
 * Also says when this device's own server signed it out or stays away.
 */
/** `className` replaces the full-width strip look (Focus shows a card). */
export function ReauthBanner({ className }: { className?: string } = {}) {
  const { t } = useTranslation();
  const pushToast = useUi((s) => s.pushToast);
  const set = useUi((s) => s.set);
  const syncStatuses = useUi((s) => s.syncStatuses);
  const { data: accounts } = useAccounts();
  const [waitingId, setWaitingId] = useState<number | null>(null);

  // Live sync events win over the (possibly stale) accounts query snapshot.
  const needing = (accounts ?? []).filter(
    (a) => (syncStatuses[a.id]?.state ?? a.syncState) === "needs_reauth",
  );
  const { data: server } = useServerStatus();
  const [now, setNow] = useState(Date.now);
  const offline = server?.state === "offline";
  useEffect(() => {
    if (!offline) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 60_000);
    return () => clearInterval(timer);
  }, [offline]);
  const trouble = serverTrouble(server, now);
  if (needing.length === 0 && !trouble) return null;

  const reauth = async (accountId: number, email: string) => {
    if (waitingId === accountId) {
      void call("cancel_oauth", {}).catch(() => {});
      return;
    }
    setWaitingId(accountId);
    try {
      await call("reauth_account", { accountId });
      await queryClient.invalidateQueries({ queryKey: ["accounts"] });
      pushToast({ kind: "info", message: t("settings:sync.reauthDone", { email }) });
    } catch (err) {
      const message = errorMessage(err);
      if (!message.includes("sign-in cancelled")) {
        pushToast({
          kind: "error",
          message: t("settings:sync.reauthFailed", { email, detail: message }),
        });
      }
    } finally {
      setWaitingId(null);
    }
  };

  return (
    <div
      role="status"
      className={`relative z-10 flex shrink-0 flex-col gap-1.5 bg-bg1 px-4 py-2 ${className ?? "border-b border-hairline"}`}
    >
      {trouble && (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
          <span className="size-1.5 shrink-0 rounded-full" style={{ background: trouble === "offline" ? "var(--star)" : "var(--danger)" }} />
          <span className="min-w-0 text-sm text-ink">
            {trouble === "offline"
              ? `${t("server:status.offline")} · ${server?.lastSyncAt == null
                  ? t("server:status.never")
                  : t("server:status.lastSync", { when: relativeTime(server.lastSyncAt) })}`
              : t(`server:toast.${trouble}`)}
          </span>
          <Button size="sm" className="font-medium" onClick={() => set({ panel: "settings", settingsTab: "sync" })}>
            {t(trouble === "signed_out" ? "server:status.signIn" : "server:toast.open")}
          </Button>
        </div>
      )}
      {needing.map((a) => {
        const provider = t(`settings:accounts.provider.${a.provider}`);
        return (
          <div key={a.id} className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <span className="size-1.5 shrink-0 rounded-full bg-danger" />
            <span className="min-w-0 truncate text-sm text-ink">
              {t("common:reauthBanner.message", { email: a.email })}
            </span>
            {a.authKind === "password" ? (
              <Button
                size="sm"
                className="font-medium"
                onClick={() => set({ panel: "settings", settingsTab: "accounts" })}
              >
                {t("common:reauthBanner.openSettings")}
              </Button>
            ) : (
              <Button
                size="sm"
                className="font-medium"
                disabled={waitingId != null && waitingId !== a.id}
                onClick={() => void reauth(a.id, a.email)}
              >
                {waitingId === a.id
                  ? t("common:reauthBanner.waiting", { provider })
                  : t("common:reauthBanner.action", { provider })}
              </Button>
            )}
          </div>
        );
      })}
    </div>
  );
}
