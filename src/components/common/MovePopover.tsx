import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import type { FolderInfo, View } from "../../ipc/types";
import { commandScore } from "../../keyboard/commandScore";
import { buildCommandContext } from "../../keyboard/context";
import { withUndoHint } from "../../keyboard/registry";
import { findCachedSummary, performThreadAction } from "../../queries/actions";
import { useFolders } from "../../queries/hooks";
import { useBetaUi } from "../../lib/betaUi";
import { sharedMoveFolders } from "../../lib/moveFolders";
import { activeMailView, useUi } from "../../stores/ui";
import { Input as KitInput } from "../kit/input/input";
import { Modal } from "../ui/Modal";
import s from "./overlays.module.css";

/** Folder role the current view corresponds to (threads there are filtered out). */
const VIEW_ROLE: Partial<Record<View, string>> = {
  inbox: "inbox",
  done: "archive",
  sent: "sent",
  drafts: "drafts",
  trash: "trash",
  spam: "spam",
};

function folderLabel(f: FolderInfo): string {
  return f.displayName.replace(/^\[Gmail\]\//, "");
}

/** Global move-to-folder popover, opened by V (targets stored in the ui store). */
export function MovePopover() {
  const { t } = useTranslation();
  const target = useUi((s) => s.moveTarget);
  const view = useUi(activeMailView);
  const set = useUi((s) => s.set);
  const beta = useBetaUi();
  const [query, setQuery] = useState("");
  const [cursor, setCursor] = useState(0);

  const { data: folders } = useFolders(null);

  const candidates = useMemo(() => {
    if (!folders || !target?.length) return [];
    const currentRole = view == null ? undefined : VIEW_ROLE[view];
    return sharedMoveFolders(folders, target.map((id) => findCachedSummary(id)?.accountId)).filter(
      (f) => f.role !== "drafts" && (currentRole == null || f.role !== currentRole),
    );
  }, [folders, view, target]);

  const filtered = useMemo(() => {
    const q = query.trim();
    if (!q) return candidates;
    return candidates
      .map((f) => ({ f, score: commandScore(folderLabel(f), q) }))
      .filter((r) => r.score > 0.01)
      .sort((a, b) => b.score - a.score)
      .map((r) => r.f);
  }, [candidates, query]);

  if (!target) return null;

  const close = () => {
    set({ moveTarget: null });
    setQuery("");
    setCursor(0);
  };

  const pick = (f: FolderInfo) => {
    const ids = target;
    const label = t("common:move.movedTo", { folder: folderLabel(f) });
    close();
    // Route through the shared context so auto-advance + undo toast apply.
    const ctx = buildCommandContext();
    if (ctx.targets.length === ids.length && ids.every((id) => ctx.targets.includes(id))) {
      ctx.act("move", { targetFolderId: f.id }, label);
    } else {
      void performThreadAction("move", ids, { targetFolderId: f.id }).then((accepted) => {
        if (!accepted) return;
        useUi.getState().set({ lastUndo: { type: "action", label } });
        useUi.getState().pushToast({ kind: "info", message: withUndoHint(label) });
      });
    }
  };

  const sel = Math.min(cursor, Math.max(0, filtered.length - 1));

  const onQueryChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    setQuery(e.target.value);
    setCursor(0);
  };
  const onQueryKey = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setCursor((c) => Math.min(filtered.length - 1, c + 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setCursor((c) => Math.max(0, c - 1));
    } else if (e.key === "Enter" && filtered[sel]) {
      e.preventDefault();
      pick(filtered[sel]);
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      close();
    }
  };

  if (beta) {
    return (
      <Modal onClose={close} width={380} className={s.picker}>
        <KitInput
          autoFocus
          label={t("common:move.title")}
          value={query}
          onChange={onQueryChange}
          onKeyDown={onQueryKey}
          placeholder={t("common:move.placeholder")}
          spellCheck={false}
        />
        <div className={s.list}>
          {filtered.length === 0 && (
            <p className={s.empty}>{folders ? t("common:move.noMatches") : t("common:move.loading")}</p>
          )}
          {filtered.map((f, i) => (
            <button
              key={f.id}
              type="button"
              className={s.item}
              data-active={i === sel || undefined}
              onMouseMove={() => setCursor(i)}
              onClick={() => pick(f)}
            >
              <span className={s.itemLabel}>{folderLabel(f)}</span>
              {f.role && <span className={s.itemMeta}>{f.role.charAt(0).toUpperCase() + f.role.slice(1)}</span>}
            </button>
          ))}
        </div>
      </Modal>
    );
  }

  return (
    <Modal onClose={close} width={380} className="p-3">
      <div className="px-1 pb-2 text-sm font-semibold tracking-wide text-ink-faint uppercase">
        {t("common:move.title")}
      </div>
      <input
        autoFocus
        value={query}
        onChange={onQueryChange}
        onKeyDown={onQueryKey}
        placeholder={t("common:move.placeholder")}
        className="w-full rounded-control border border-hairline bg-bg0 px-3 py-2 text-md text-ink outline-none placeholder:text-ink-faint focus:border-accent/60"
      />
      <div className="mt-1.5 flex max-h-64 flex-col gap-0.5 overflow-y-auto">
        {filtered.length === 0 && (
          <p className="px-3 py-4 text-center text-sm text-ink-faint">
            {folders ? t("common:move.noMatches") : t("common:move.loading")}
          </p>
        )}
        {filtered.map((f, i) => (
          <button
            key={f.id}
            className={`flex items-center justify-between rounded-control px-3 py-1.5 text-left text-base text-ink ${
              i === sel ? "bg-[var(--selected-bg)]" : "hover:bg-bg2"
            }`}
            onMouseMove={() => setCursor(i)}
            onClick={() => pick(f)}
          >
            <span>{folderLabel(f)}</span>
            {f.role && <span className="text-xs text-ink-faint uppercase">{f.role}</span>}
          </button>
        ))}
      </div>
    </Modal>
  );
}
