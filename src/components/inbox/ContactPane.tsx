import { displaySubject } from "../../lib/subject";
import type { TFunction } from "i18next";
import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import type { ContactCard, ThreadSummary } from "../../ipc/types";
import { addressName, primaryCorrespondent, relativeTime } from "../../lib/format";
import {
  flattenThreads,
  useAccounts,
  useContactCard,
  useSettings,
  useThread,
  useThreads,
} from "../../queries/hooks";
import { queryClient } from "../../queries/client";
import { useUi, workspaceScreen } from "../../stores/ui";
import { Icon } from "../ui/Icon";
import { Avatar } from "./Avatar";

/** vCard TYPE values / labels the pane translates; others show as written. */
const KNOWN_KINDS = new Set(["home", "work", "cell", "mobile", "fax", "main", "other", "pager"]);

function kindLabel(kind: string | null, t: TFunction): string | null {
  if (!kind) return null;
  return kind
    .split(",")
    .map((k) => k.trim())
    .filter(Boolean)
    .map((k) => (KNOWN_KINDS.has(k) ? t(`inbox:pane.kinds.${k}`) : k))
    .join(" · ");
}

/**
 * The classic layout's right-hand pane, full window height beside the inbox
 * and the open conversation: who the thread under the cursor (or the open
 * one) is with, and their other conversations in the current list. Reads the
 * list's cached pages, so following J/K costs no fetch.
 */
export function SidePane({ className = "" }: { className?: string }) {
  const screen = useUi(workspaceScreen);
  const openThreadId = useUi((s) => s.openThreadId);
  const selectedThreadId = useUi((s) => s.selectedThreadId);
  const view = useUi((s) => s.view);
  const splitId = useUi((s) => s.splitId);
  const accountFilter = useUi((s) => s.accountFilter);
  const labelFilter = useUi((s) => s.labelFilter);
  const folderFilter = useUi((s) => s.folderFilter);
  const openThread = useUi((s) => s.openThread);
  const { data: accounts } = useAccounts();
  const selfEmails = useMemo(
    () => new Set((accounts ?? []).map((a) => a.email.toLowerCase())),
    [accounts],
  );
  const list = useThreads(view, view === "inbox" ? splitId : null, accountFilter, labelFilter, folderFilter);
  const threads = useMemo(() => flattenThreads(list.data), [list.data]);
  const id = screen === "conversation" ? openThreadId : selectedThreadId;
  // A conversation opened from outside the list (search, a notification)
  // still has its own summary.
  const detail = useThread(screen === "conversation" ? openThreadId : null);
  // Rows from elsewhere on screen (search results, an inline bundle's rows
  // from another tab) aren't in this list: find them in the other caches.
  const cached = useMemo(
    () => (id != null && !threads.some((t) => t.id === id) ? cachedThread(id) : null),
    [id, threads],
  );
  const thread =
    threads.find((t) => t.id === id)
    ?? cached
    ?? (detail.data?.thread.id === id ? detail.data.thread : null);

  const recent = useMemo(() => {
    const primary = thread ? primaryCorrespondent(thread.participants, selfEmails) : null;
    if (!thread || !primary) return [];
    const email = primary.email.toLowerCase();
    return threads
      .filter((t) => t.id !== thread.id && t.participants.some((p) => p.email.toLowerCase() === email))
      .sort((a, b) => b.lastMessageAt - a.lastMessageAt)
      .slice(0, 6);
  }, [threads, thread, selfEmails]);

  return (
    <ContactPane
      thread={thread}
      recent={recent}
      selfEmails={selfEmails}
      onOpen={openThread}
      className={className}
    />
  );
}

/** A thread summary already in the query cache: a list page, a bundle's
 *  first threads, or search results. */
function cachedThread(id: number): ThreadSummary | null {
  for (const key of ["threads", "bundles", "search"]) {
    for (const [, data] of queryClient.getQueriesData<unknown>({ queryKey: [key] })) {
      const d = data as { pages?: { threads?: ThreadSummary[] }[]; threads?: ThreadSummary[] } | undefined;
      const list = d?.pages ? d.pages.flatMap((p) => p.threads ?? []) : d?.threads ?? [];
      const hit = list.find((t) => t.id === id);
      if (hit) return hit;
    }
  }
  return null;
}

/**
 * Contact pane: a name header level with the top bar, the person's picture
 * and address, address-book extras, then their recent mail. The only query
 * is the address-book card, skipped until a CardDAV server is connected.
 */
export function ContactPane({
  thread,
  recent,
  selfEmails,
  onOpen,
  className = "",
}: {
  thread: ThreadSummary | null;
  recent: ThreadSummary[];
  selfEmails: Set<string>;
  onOpen: (id: number) => void;
  className?: string;
}) {
  const { t } = useTranslation();
  const photos = useSettings().data?.showSenderPhotos ?? true;

  const primary = thread ? primaryCorrespondent(thread.participants, selfEmails) : null;
  const { data: card } = useContactCard(primary?.email ?? null);

  if (!thread || !primary) {
    return (
      <aside className={`flex-col ${className}`}>
        <div className="h-12 shrink-0" />
        <p className="px-5 text-sm text-ink-faint">{t("inbox:pane.empty")}</p>
      </aside>
    );
  }

  const subtitle = card && (card.title || card.org) ? [card.title, card.org].filter(Boolean).join(", ") : null;

  return (
    <aside className={`flex-col overflow-y-auto ${className}`}>
      <div className="flex h-12 shrink-0 items-center px-5">
        <span className="truncate text-md font-medium text-ink">{card?.name ?? addressName(primary)}</span>
      </div>

      {/* Identity */}
      <div key={primary.email} className="co-fade-in flex items-center gap-3 px-5 pt-1 pb-5">
        <Avatar address={primary} size={44} photo={photos} className="shrink-0" />
        <div className="min-w-0">
          <div className="truncate text-sm font-semibold text-ink select-text">{primary.email}</div>
          {subtitle && <div className="mt-0.5 truncate text-sm text-ink-muted">{subtitle}</div>}
        </div>
      </div>

      {card && <CardDetails card={card} email={primary.email} />}

      {/* Recent conversations with this person */}
      <section className="px-5 pb-5">
        <div className="mb-1.5 flex items-center gap-2 text-sm font-medium text-ink">
          <Icon name="mail" size={14} className="text-ink-faint" />
          {t("inbox:pane.recent")}
        </div>
        {recent.length === 0 ? (
          <p className="ps-[22px] text-sm text-ink-faint">{t("inbox:pane.noRecent")}</p>
        ) : (
          <div className="-mx-2 flex flex-col">
            {recent.map((r) => (
              <button
                key={r.id}
                className="flex items-baseline gap-2 rounded-control py-1 ps-[30px] pe-2 text-left text-ink-muted hover:bg-bg2 hover:text-ink"
                onClick={() => onOpen(r.id)}
              >
                <span className="min-w-0 flex-1 truncate text-sm">{displaySubject(r.subject) || t("inbox:pane.noSubject")}</span>
                <span className="shrink-0 text-xs text-ink-faint tabular-nums">{relativeTime(r.lastMessageAt)}</span>
              </button>
            ))}
          </div>
        )}
      </section>
    </aside>
  );
}

/** Address-book extras: the person's other addresses and phone numbers. */
function CardDetails({ card, email }: { card: ContactCard; email: string }) {
  const { t } = useTranslation();
  const others = card.emails.filter((e) => e.email.toLowerCase() !== email.toLowerCase());
  if (others.length === 0 && card.phones.length === 0) return null;
  return (
    <div className="px-5 pb-4">
      {others.length > 0 && (
        <CardSection
          label={t("inbox:pane.emails")}
          rows={others.map((e) => ({ value: e.email, kind: kindLabel(e.kind, t) }))}
        />
      )}
      {card.phones.length > 0 && (
        <CardSection
          label={t("inbox:pane.phones")}
          rows={card.phones.map((p) => ({ value: p.number, kind: kindLabel(p.kind, t) }))}
        />
      )}
      {card.addressBook && (
        <p className="mt-1 text-xs text-ink-faint">{t("inbox:pane.fromBook", { book: card.addressBook })}</p>
      )}
    </div>
  );
}

function CardSection({ label, rows }: { label: string; rows: { value: string; kind: string | null }[] }) {
  return (
    <div className="mb-3">
      <div className="mb-1 text-sm font-medium text-ink">{label}</div>
      {rows.map((r) => (
        <div key={r.value} className="flex items-baseline gap-2 py-0.5 text-sm">
          <span className="min-w-0 flex-1 truncate text-ink-muted select-text">{r.value}</span>
          {r.kind && <span className="shrink-0 text-xs text-ink-faint">{r.kind}</span>}
        </div>
      ))}
    </div>
  );
}
