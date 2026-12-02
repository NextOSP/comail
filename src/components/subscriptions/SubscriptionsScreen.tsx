import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { SubscriptionSender } from "../../ipc/types";
import { useBetaUi } from "../../lib/betaUi";
import { relativeTime } from "../../lib/format";
import { unsubscribeMessageId } from "../../lib/unsubscribe";
import { useSettings, useSubscriptions } from "../../queries/hooks";
import { useUi } from "../../stores/ui";
import { Avatar } from "../inbox/Avatar";
import focus from "../focus/focus.module.css";

/** Every bulk sender in one place: who mails the most, and who was let go. */
export function SubscriptionsScreen() {
  const { t } = useTranslation();
  const beta = useBetaUi();
  const accountFilter = useUi((s) => s.accountFilter);
  const { data, isLoading } = useSubscriptions(accountFilter);
  const { data: settings } = useSettings();
  const photos = settings?.showSenderPhotos ?? true;
  const [pending, setPending] = useState<ReadonlySet<number>>(new Set());

  const active = (data ?? []).filter((s) => !s.unsubscribed);
  const unsubscribed = (data ?? []).filter((s) => s.unsubscribed);
  const emails = active.reduce((n, s) => n + s.monthCount, 0);

  const unsubscribe = async (sender: SubscriptionSender) => {
    const id = sender.latestMessageId;
    setPending((p) => new Set(p).add(id));
    await unsubscribeMessageId(id);
    setPending((p) => {
      const next = new Set(p);
      next.delete(id);
      return next;
    });
  };

  const group = (label: string) =>
    beta ? (
      <div className={focus.group} style={{ height: 32 }}>{label}</div>
    ) : (
      <div className="pt-4 pb-1.5 pl-16 text-sm text-ink-faint">{label}</div>
    );

  return (
    <div className={`flex min-h-0 min-w-0 flex-1 flex-col overflow-y-auto ${beta ? "" : "py-4"}`}>
      <div className={beta ? focus.listHead : "flex items-baseline gap-2 px-6 pb-2"}>
        <h1 className={beta ? focus.listTitle : "text-xl font-semibold tracking-tight text-ink"}>
          {t("inbox:subscriptions.title")}
        </h1>
        {active.length > 0 && (
          <span className={beta ? focus.listCount : "text-sm text-ink-faint tabular-nums"}>
            {t("inbox:subscriptions.senders", { count: active.length })}
            {" · "}
            {t("inbox:subscriptions.emailsThisMonth", { count: emails })}
          </span>
        )}
      </div>

      {!isLoading && data?.length === 0 && (
        <p className={`${beta ? "px-3" : "px-6"} pt-2 text-base text-ink-faint`}>
          {t("inbox:subscriptions.empty")}
        </p>
      )}

      {active.length > 0 && group(t("inbox:subscriptions.mostThisMonth"))}
      {active.map((s) => (
        <Row key={`${s.accountId}:${s.address}`} sender={s} photos={photos} beta={beta}>
          <span
            className="w-10 shrink-0 text-right text-sm text-ink-muted tabular-nums"
            title={t("inbox:subscriptions.monthCount", { count: s.monthCount })}
          >
            {s.monthCount}
          </span>
          <button
            type="button"
            className="shrink-0 rounded-md px-1.5 py-0.5 text-sm text-accent hover:bg-accent/10 disabled:opacity-50"
            disabled={pending.has(s.latestMessageId)}
            onClick={() => void unsubscribe(s)}
          >
            {t("inbox:subscriptions.unsubscribe")}
          </button>
        </Row>
      ))}

      {unsubscribed.length > 0 && group(t("inbox:subscriptions.unsubscribed"))}
      {unsubscribed.map((s) => {
        const record = s.unsubscribed!;
        return (
          <Row key={`${s.accountId}:${s.address}`} sender={s} photos={photos} beta={beta} dimmed>
            {record.stillSending ? (
              <span className="shrink-0 rounded-full bg-danger/10 px-2 text-xs leading-5 text-danger">
                {t("inbox:subscriptions.stillSending")}
              </span>
            ) : record.method === "browser" ? (
              <span className="shrink-0 text-sm text-ink-faint">{t("inbox:subscriptions.finishedInBrowser")}</span>
            ) : null}
            <span className="w-14 shrink-0 text-right text-sm text-ink-faint tabular-nums">
              {relativeTime(record.at)}
            </span>
          </Row>
        );
      })}
    </div>
  );
}

function Row({
  sender,
  photos,
  beta,
  dimmed = false,
  children,
}: {
  sender: SubscriptionSender;
  photos: boolean;
  beta: boolean;
  dimmed?: boolean;
  children: ReactNode;
}) {
  const name = sender.name || sender.address;
  // Same search as "View all from sender".
  const viewAll = () =>
    useUi.getState().openSearch({ query: `from:${sender.address}`, focusList: true });

  return (
    <div className={`co-row flex h-11 shrink-0 items-center gap-3 rounded-lg ${beta ? "px-3" : "px-6"}`}>
      <button
        type="button"
        className="flex min-w-0 flex-1 cursor-default items-center gap-3 self-stretch text-left"
        onClick={viewAll}
      >
        <span className={dimmed ? "opacity-55" : undefined}>
          <Avatar address={{ name, email: sender.address }} size={28} photo={photos} />
        </span>
        <span
          className={`w-48 shrink-0 truncate text-base font-medium text-ink ${dimmed ? "opacity-55" : ""}`}
        >
          {name}
        </span>
        <span className="min-w-0 flex-1 truncate text-base text-ink-faint">{sender.latestSubject}</span>
      </button>
      {children}
    </div>
  );
}
