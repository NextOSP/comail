import { useEffect, useMemo, useReducer, useState } from "react";
import { useTranslation } from "react-i18next";
import type { Label } from "../../ipc/types";
import { call } from "../../ipc/commands";
import { commandScore } from "../../keyboard/commandScore";
import { findCachedSummary, performThreadAction } from "../../queries/actions";
import { queryClient } from "../../queries/client";
import { useLabels } from "../../queries/hooks";
import { nextLabelColor } from "../../lib/labelColors";
import { useBetaUi } from "../../lib/betaUi";
import { useUi } from "../../stores/ui";
import { Input as KitInput } from "../kit/input/input";
import { Icon } from "../ui/Icon";
import { Modal } from "../ui/Modal";
import s from "./overlays.module.css";

/** Global label popover, opened by L (targets stored in the ui store). */
export function LabelPopover() {
  const target = useUi((s) => s.labelTarget);
  return target ? <LabelPicker key={target.join(",")} target={target} /> : null;
}

function LabelPicker({ target }: { target: number[] }) {
  const { t } = useTranslation();
  const set = useUi((s) => s.set);
  const { data: labels } = useLabels();
  const beta = useBetaUi();
  const [query, setQuery] = useState("");
  const [cursor, setCursor] = useState(0);
  const [saving, setSaving] = useState(false);
  // A category change can move a thread out of every cached list. Remember
  // its last confirmed toggle until its summary is available again.
  const [confirmed, setConfirmed] = useState<Record<number, boolean>>({});
  const [revision, refresh] = useReducer((n: number) => n + 1, 0);
  useEffect(() => {
    const unsubscribe = queryClient.getQueryCache().subscribe(({ type, query }) => {
      const group = query.queryKey[0];
      if (type === "updated" && (group === "threads" || group === "thread" || group === "search")) refresh();
    });
    refresh();
    return unsubscribe;
  }, []);
  const applied = useMemo(() => {
    const summaries = target.map(findCachedSummary);
    if (!summaries.length || summaries.some((thread) => !thread)) return null;
    return new Set(summaries[0]?.labels.filter((id) =>
      summaries.every((thread) => thread?.labels.includes(id))));
  }, [target, revision]);

  const isApplied = (id: number) => applied?.has(id) ?? confirmed[id] ?? false;

  const filtered = useMemo(() => {
    const all = labels ?? [];
    const q = query.trim();
    if (!q) return all;
    return all
      .map((l) => ({ l, score: commandScore(l.name, q) }))
      .filter((r) => r.score > 0.01)
      .sort((a, b) => b.score - a.score)
      .map((r) => r.l);
  }, [labels, query]);

  const exactMatch = useMemo(
    () => (labels ?? []).some((l) => l.name.toLowerCase() === query.trim().toLowerCase()),
    [labels, query],
  );
  const canCreate = query.trim().length > 0 && !exactMatch;
  const rowCount = filtered.length + (canCreate ? 1 : 0);

  const close = () => set({ labelTarget: null });

  const toggle = async (label: Label) => {
    if (saving) return;
    const applied = isApplied(label.id);
    setSaving(true);
    try {
      const saved = await performThreadAction(applied ? "remove_label" : "add_label",
        target, { labelId: label.id });
      setConfirmed((o) => ({ ...o, [label.id]: saved ? !applied : applied }));
    } finally {
      setSaving(false);
    }
  };

  const create = async () => {
    const name = query.trim();
    if (saving || !name) return;
    setSaving(true);
    const color = nextLabelColor(labels?.length ?? 0);
    try {
      const label = await call("save_label", {
        label: { id: null, name, color, position: labels?.length ?? 0 },
      });
      await queryClient.invalidateQueries({ queryKey: ["labels"] });
      const applied = await performThreadAction("add_label", target, { labelId: label.id });
      setConfirmed((o) => ({ ...o, [label.id]: applied }));
      setQuery((current) => current.trim() === name ? "" : current);
      setCursor(0);
    } catch {
      useUi.getState().pushToast({ kind: "error", message: t("common:label.createFailed") });
    } finally {
      setSaving(false);
    }
  };

  const sel = Math.min(cursor, Math.max(0, rowCount - 1));
  const activate = (i: number) => {
    if (i < filtered.length) toggle(filtered[i]);
    else if (canCreate) void create();
  };

  const onQueryChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    setQuery(e.target.value);
    setCursor(0);
  };
  const onQueryKey = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setCursor((c) => Math.min(rowCount - 1, c + 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setCursor((c) => Math.max(0, c - 1));
    } else if (e.key === "Enter") {
      e.preventDefault();
      activate(sel);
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
          label={t("common:label.title")}
          value={query}
          onChange={onQueryChange}
          onKeyDown={onQueryKey}
          placeholder={t("common:label.placeholder")}
          spellCheck={false}
        />
        <div className={s.list}>
          {rowCount === 0 && (
            <p className={s.empty}>{labels ? t("common:label.none") : t("common:move.loading")}</p>
          )}
          {filtered.map((l, i) => (
            <button
              key={l.id}
              disabled={saving}
              type="button"
              className={s.item}
              data-active={i === sel || undefined}
              aria-pressed={isApplied(l.id)}
              onMouseMove={() => setCursor(i)}
              onClick={() => toggle(l)}
            >
              <span className={s.dot} style={{ background: l.color }} />
              <span className={s.itemLabel}>{l.name}</span>
              <span className={s.itemCheck} data-on={isApplied(l.id) || undefined}>
                <Icon name="check" size={12} />
              </span>
            </button>
          ))}
          {canCreate && (
            <button
              type="button"
              className={s.item}
              data-active={sel === filtered.length || undefined}
              onMouseMove={() => setCursor(filtered.length)}
              disabled={saving}
              onClick={() => void create()}
            >
              <span className={s.itemIcon}>
                <Icon name="plus" size={12} />
              </span>
              <span className={s.itemLabel}>{t("common:label.create", { name: query.trim() })}</span>
            </button>
          )}
        </div>
      </Modal>
    );
  }

  return (
    <Modal onClose={close} width={380} className="p-3">
      <div className="px-1 pb-2 text-sm font-semibold tracking-wide text-ink-faint uppercase">
        {t("common:label.title")}
      </div>
      <input
        autoFocus
        value={query}
        onChange={onQueryChange}
        onKeyDown={onQueryKey}
        placeholder={t("common:label.placeholder")}
        className="w-full rounded-control border border-hairline bg-bg0 px-3 py-2 text-md text-ink outline-none placeholder:text-ink-faint focus:border-accent/60"
      />
      <div className="mt-1.5 flex max-h-64 flex-col gap-0.5 overflow-y-auto">
        {rowCount === 0 && (
          <p className="px-3 py-4 text-center text-sm text-ink-faint">
            {labels ? t("common:label.none") : t("common:move.loading")}
          </p>
        )}
        {filtered.map((l, i) => (
          <button
            key={l.id}
            disabled={saving}
            aria-pressed={isApplied(l.id)}
            className={`flex items-center gap-2.5 rounded-control px-3 py-1.5 text-left text-base text-ink ${
              i === sel ? "bg-[var(--selected-bg)]" : "hover:bg-bg2"
            }`}
            onMouseMove={() => setCursor(i)}
            onClick={() => toggle(l)}
          >
            <span className="size-2.5 shrink-0 rounded-full" style={{ background: l.color }} />
            <span className="min-w-0 flex-1 truncate">{l.name}</span>
            <Icon
              name="check"
              size={12}
              className={`shrink-0 ${isApplied(l.id) ? "text-accent" : "text-transparent"}`}
            />
          </button>
        ))}
        {canCreate && (
          <button
            disabled={saving}
            className={`flex items-center gap-2.5 rounded-control px-3 py-1.5 text-left text-base text-ink ${
              sel === filtered.length ? "bg-[var(--selected-bg)]" : "hover:bg-bg2"
            }`}
            onMouseMove={() => setCursor(filtered.length)}
            onClick={() => void create()}
          >
            <Icon name="plus" size={12} className="text-ink-faint" />
            <span className="min-w-0 flex-1 truncate">
              {t("common:label.create", { name: query.trim() })}
            </span>
          </button>
        )}
      </div>
    </Modal>
  );
}
