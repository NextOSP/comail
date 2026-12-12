import type { InfiniteData } from "@tanstack/react-query";
import i18n from "../i18n";
import { call } from "../ipc/commands";
import { errorMessage, parseError } from "../ipc/errors";
import type {
  ActionKind,
  Label,
  SearchResults,
  Settings,
  ThreadDetail,
  ThreadPage,
  ThreadSummary,
} from "../ipc/types";
import { activeMailView, useUi } from "../stores/ui";
import { queryClient } from "./client";
import { notifyPermanentDeleteQueued, refreshPermanentDeleteQueries } from "./permanentDelete";

/** Action kinds that remove the thread from most views. */
const REMOVAL_KINDS: ActionKind[] = ["archive", "unarchive", "trash", "spam", "not_spam", "snooze", "unsnooze", "move"];

function patchSummary(
  s: ThreadSummary,
  kind: ActionKind,
  params?: { wakeAt?: number; labelId?: number },
): ThreadSummary {
  switch (kind) {
    case "star":
      return { ...s, isStarred: true };
    case "unstar":
      return { ...s, isStarred: false };
    case "mark_read":
      return { ...s, unreadCount: 0 };
    case "mark_unread":
      return { ...s, unreadCount: Math.max(1, s.unreadCount) };
    case "snooze":
      return { ...s, snoozedUntil: params?.wakeAt ?? null };
    case "unsnooze":
      return { ...s, snoozedUntil: null };
    case "add_label":
      return params?.labelId != null && !s.labels.includes(params.labelId)
        ? { ...s, labels: [...s.labels, params.labelId] }
        : s;
    case "remove_label":
      return params?.labelId != null
        ? { ...s, labels: s.labels.filter((id) => id !== params.labelId) }
        : s;
    default:
      return s;
  }
}

/** Ids of the categories (auto labels): the labels that are inbox tabs. */
function categoryIds(): Set<number> {
  const labels = queryClient.getQueryData<Label[]>(["labels"]) ?? [];
  return new Set(labels.filter((l) => l.isAuto).map((l) => l.id));
}

/** The tab a label action moves threads into or out of: the label itself when
 *  it is a category and category tabs are on. Such a label is its tab, so
 *  adding it files the conversation there and removing it takes it out. */
function labelTab(kind: ActionKind, labelId: number | undefined): number | null {
  if ((kind !== "add_label" && kind !== "remove_label") || labelId == null) return null;
  if (queryClient.getQueryData<Settings>(["settings"])?.autoLabelsEnabled === false) return null;
  return categoryIds().has(labelId) ? labelId : null;
}

/** Whether a cached thread list is an inbox tab the threads leave when filed
 *  under category `tab` (add) or taken out of it (remove). Keys follow
 *  threadsKey: ["threads", view, splitId, accountId, labelId, folderId]. */
function leavesTab(key: readonly unknown[], kind: ActionKind, tab: number, categories: Set<number>) {
  if (key[1] !== "inbox") return false;
  const labelId = key[4] as number | null | undefined;
  if (kind === "remove_label") return labelId === tab;
  const isTab = key[2] != null || (labelId != null && categories.has(labelId));
  return isTab && labelId !== tab;
}

/** Optimistically update every cached thread list + thread detail. */
export function applyOptimistic(
  kind: ActionKind,
  threadIds: number[],
  params?: { wakeAt?: number; labelId?: number },
) {
  const ids = new Set(threadIds);
  // Spam may leave reply drafts (including local-only drafts); Move may keep
  // the thread in this view or target an already cached destination. Membership
  // cannot be inferred from summaries. Reconcile these actions from the backend
  // rather than optimistically removing rows and making them bounce back.
  const removes = REMOVAL_KINDS.includes(kind) && kind !== "spam" && kind !== "move";
  const tab = labelTab(kind, params?.labelId);
  const categories = categoryIds();
  // A thread is in one category at a time: filing it drops the other chip.
  const patch = (s: ThreadSummary) => {
    const next = patchSummary(s, kind, params);
    return tab != null && kind === "add_label"
      ? { ...next, labels: next.labels.filter((id) => id === tab || !categories.has(id)) }
      : next;
  };

  for (const [key] of queryClient.getQueriesData({ queryKey: ["threads"] })) {
    // Destination lists must not animate an existing item out and back in.
    const removesFromView =
      (removes && !(kind === "trash" && key[1] === "trash")) ||
      (tab != null && leavesTab(key, kind, tab, categories));
    queryClient.setQueryData<InfiniteData<ThreadPage>>(key, (data) => {
      if (!data) return data;
      return {
        ...data,
        pages: data.pages.map((p) => ({
          ...p,
          threads: removesFromView
            ? p.threads.filter((t) => !ids.has(t.id))
            : p.threads.map((t) => (ids.has(t.id) ? patch(t) : t)),
        })),
      };
    });
  }

  // Preserve search metadata and keep hits aligned with threads when an action
  // removes results. Read/star changes update summaries until the next refetch.
  queryClient.setQueriesData<SearchResults>({ queryKey: ["search"] }, (data) => {
    if (!data) return data;
    return {
      ...data,
      threads: removes
        ? data.threads.filter((t) => !ids.has(t.id))
        : data.threads.map((t) => (ids.has(t.id) ? patch(t) : t)),
      hits: removes ? data.hits.filter((h) => !ids.has(h.threadId)) : data.hits,
    };
  });

  for (const id of ids) {
    queryClient.setQueryData<ThreadDetail>(["thread", id], (d) => {
      if (!d) return d;
      const thread = patch(d.thread);
      const messages =
        kind === "mark_read"
          ? d.messages.map((m) => ({ ...m, isRead: true }))
          : d.messages;
      return { ...d, thread, messages };
    });
  }
}

function refetchLists() {
  void queryClient.invalidateQueries({ queryKey: ["threads"] });
  void queryClient.invalidateQueries({ queryKey: ["bundles"] });
  void queryClient.invalidateQueries({ queryKey: ["unreadCounts"] });
  void queryClient.invalidateQueries({ queryKey: ["search"] });
  void queryClient.invalidateQueries({ queryKey: ["subscriptions"] });
}

/**
 * Optimistic thread action: cache updates immediately, network follows.
 * Resolves true when the backend accepts the action.
 */
export function performThreadAction(
  kind: ActionKind,
  threadIds: number[],
  params?: { wakeAt?: number; targetFolderId?: number; labelId?: number },
): Promise<boolean> {
  if (kind === "delete_permanently") {
    useUi.getState().set({ permanentDeleteTarget: [...threadIds] });
    return Promise.resolve(false);
  }
  // A category label moves threads between inbox tabs.
  const movesTab = labelTab(kind, params?.labelId) != null;
  const ids = new Set(threadIds);
  const cached = queryClient.getQueriesData({
    predicate: ({ queryKey: [group, id] }) =>
      group === "threads" || group === "search" ||
      (group === "thread" && typeof id === "number" && ids.has(id)),
  });
  applyOptimistic(kind, threadIds, params);
  const patches = cached.map(([key, before]) => ({ key, before, optimistic: queryClient.getQueryData(key) }));
  return call("perform_action", { args: { kind, threadIds, params } })
    .then(() => {
      // reconcile in the background: labels/counts may have shifted, and
      // operator filters (is:unread, in:...) must re-apply on the backend
      if (REMOVAL_KINDS.includes(kind) || movesTab) {
        refetchLists();
      } else {
        void queryClient.invalidateQueries({ queryKey: ["unreadCounts"] });
        void queryClient.invalidateQueries({ queryKey: ["search"] });
      }
      return true;
    })
    .catch((err: unknown) => {
      for (const { key, before, optimistic } of patches) {
        // Restore immediately when this is still our patch, even if the read
        // also fails. A newer action or arriving mail keeps its cache entry.
        if (before !== optimistic && queryClient.getQueryData(key) === optimistic) {
          queryClient.setQueryData(key, before);
        }
      }
      // An account with nowhere to archive to: offer to create the folder.
      const accountIds =
        kind === "archive" && parseError(err).messageKey === "no_archive_folder"
          ? [...new Set(threadIds.map((id) => findCachedSummary(id)?.accountId))].filter(
              (id): id is number => id != null,
            )
          : [];
      if (accountIds.length > 0) {
        useUi.getState().set({ archiveFolderPrompt: { threadIds: [...threadIds], accountIds } });
      } else {
        useUi.getState().pushToast({
          kind: "error",
          message: i18n.t("commands:actionFailed", { detail: errorMessage(err) }),
        });
      }
      refetchLists();
      for (const id of ids) void queryClient.invalidateQueries({ queryKey: ["thread", id], exact: true });
      return false;
    });
}

const submittingPermanentDeletes = new Map<string, Promise<boolean>>();

/** Await only durable enqueue, never remote IMAP completion. No undo is offered. */
export function performPermanentDelete(threadIds: number[]): Promise<boolean> {
  const targets = [...new Set(threadIds)].sort((a, b) => a - b);
  if (!targets.length) return Promise.resolve(false);
  const key = targets.join(",");
  const existing = submittingPermanentDeletes.get(key);
  if (existing) return existing;
  const submission = (async () => {
    try {
      const { actionIds } = await call("perform_action", {
        args: { kind: "delete_permanently", threadIds: targets },
      });
      const ui = useUi.getState();
      // Do not clear a new selection or close a different thread if navigation
      // changed while the local enqueue request was in flight.
      ui.set({ selection: ui.selection.filter((id) => !targets.includes(id)), selectAnchorId: null });
      if (activeMailView(ui) === "trash" && ui.openThreadId != null && targets.includes(ui.openThreadId)) {
        ui.openThread(null);
      }
      notifyPermanentDeleteQueued(actionIds);
      return true;
    } catch (err) {
      useUi.getState().pushToast({ kind: "error", message: i18n.t("common:permanentDelete.failed", { detail: errorMessage(err) }) });
      return false;
    } finally {
      void refreshPermanentDeleteQueries();
    }
  })();
  submittingPermanentDeletes.set(key, submission);
  void submission.finally(() => submittingPermanentDeletes.delete(key));
  return submission;
}

/** Undo the most recent backend action and refetch. */
export async function undoLastAction(): Promise<boolean> {
  try {
    const { undone } = await call("undo_last", {});
    refetchLists();
    void queryClient.invalidateQueries({ queryKey: ["thread"] });
    return undone;
  } catch {
    refetchLists();
    return false;
  }
}

/**
 * Delete drafts by message id. Only the drafts go: the rest of each thread
 * (the mail being replied to) stays where it is. Throws on the first failure.
 */
export async function deleteDrafts(draftIds: number[]): Promise<void> {
  if (draftIds.length === 0) return;
  const gone = new Set<number>();
  try {
    for (const draftId of draftIds) {
      await call("delete_draft", { draftId });
      gone.add(draftId);
    }
  } finally {
    queryClient.setQueriesData<ThreadDetail>({ queryKey: ["thread"] }, (detail) =>
      detail
        ? { ...detail, messages: detail.messages.filter((m) => !gone.has(m.id)) }
        : detail,
    );
    refetchLists();
    void queryClient.invalidateQueries({ queryKey: ["thread"] });
  }
}

/** Delete every draft in the given threads (the Drafts view's trash). */
export async function deleteThreadDrafts(threadIds: number[]): Promise<number> {
  const details = await Promise.all(
    threadIds.map(
      (threadId) =>
        queryClient.getQueryData<ThreadDetail>(["thread", threadId]) ??
        call("get_thread", { threadId }),
    ),
  );
  const draftIds = details.flatMap((d) => d.messages.filter((m) => m.isDraft).map((m) => m.id));
  await deleteDrafts(draftIds);
  return draftIds.length;
}

/** Look up a thread summary anywhere in the cache. */
export function findCachedSummary(threadId: number): ThreadSummary | undefined {
  const detail = queryClient.getQueryData<ThreadDetail>(["thread", threadId]);
  if (detail) return detail.thread;
  const lists = queryClient.getQueriesData<InfiniteData<ThreadPage>>({ queryKey: ["threads"] });
  for (const [, data] of lists) {
    const hit = data?.pages.flatMap((p) => p.threads).find((t) => t.id === threadId);
    if (hit) return hit;
  }
  const searches = queryClient.getQueriesData<SearchResults>({ queryKey: ["search"] });
  for (const [, data] of searches) {
    const hit = data?.threads.find((t) => t.id === threadId);
    if (hit) return hit;
  }
  return undefined;
}
