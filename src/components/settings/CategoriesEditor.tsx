import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { call } from "../../ipc/commands";
import { errorMessage } from "../../ipc/errors";
import type { Label, Settings } from "../../ipc/types";
import { LABEL_COLORS } from "../../lib/labelColors";
import { queryClient } from "../../queries/client";
import { useLabels } from "../../queries/hooks";
import { useUi } from "../../stores/ui";
import { Icon } from "../ui/Icon";
import { Button } from "./panelKit";

const BUILTIN = new Set([
  "ComailAutoMarketing",
  "ComailAutoNews",
  "ComailAutoSocial",
  "ComailAutoPitch",
]);

function invalidate() {
  void queryClient.invalidateQueries({ queryKey: ["labels"] });
  void queryClient.invalidateQueries({ queryKey: ["threads"] });
  void queryClient.invalidateQueries({ queryKey: ["unreadCounts"] });
}

/** The categories the AI sorts into (auto labels): rename, describe for the
 *  model, add custom ones, remove. Built-ins also work with no AI (header
 *  heuristic); custom ones need a decision or chat model. */
export function CategoriesEditor({
  settings,
  update,
}: {
  settings: Settings;
  update: (patch: Partial<Settings>) => void;
}) {
  const { t } = useTranslation();
  const pushToast = useUi((s) => s.pushToast);
  const { data: labels } = useLabels();
  const categories = (labels ?? [])
    .filter((l) => l.isAuto)
    .sort((a, b) => a.position - b.position);
  const [adding, setAdding] = useState(false);
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [busy, setBusy] = useState(false);

  const setDescriptionFor = (keyword: string, text: string) => {
    const next = { ...settings.aiCategoryDescriptions };
    if (text.trim()) next[keyword] = text.trim();
    else delete next[keyword];
    update({ aiCategoryDescriptions: next });
  };

  const create = async () => {
    if (!name.trim() || busy) return;
    setBusy(true);
    try {
      await call("create_category", {
        name: name.trim(),
        color: LABEL_COLORS[(categories.length + 4) % LABEL_COLORS.length],
        description: description.trim(),
      });
      void queryClient.invalidateQueries({ queryKey: ["settings"] });
      invalidate();
      setName("");
      setDescription("");
      setAdding(false);
    } catch (err) {
      pushToast({ kind: "error", message: errorMessage(err) });
    } finally {
      setBusy(false);
    }
  };

  const remove = async (label: Label) => {
    try {
      await call("delete_label", { labelId: label.id });
      if (settings.aiCategoryDescriptions[label.keyword] != null) {
        setDescriptionFor(label.keyword, "");
      }
    } catch (err) {
      pushToast({ kind: "error", message: errorMessage(err) });
    } finally {
      invalidate();
    }
  };

  return (
    <div className="divide-y divide-hairline">
      {categories.map((c) => (
        <CategoryRow
          key={c.id}
          label={c}
          builtin={BUILTIN.has(c.keyword)}
          description={settings.aiCategoryDescriptions[c.keyword] ?? ""}
          onDescription={(text) => setDescriptionFor(c.keyword, text)}
          onRemove={() => void remove(c)}
        />
      ))}
      {adding ? (
        <form
          className="flex flex-col gap-2 bg-bg0/60 px-4 py-3"
          onSubmit={(e) => {
            e.preventDefault();
            void create();
          }}
        >
          <div className="flex items-center gap-3">
            <span
              className="size-2.5 shrink-0 rounded-full"
              style={{ background: LABEL_COLORS[(categories.length + 4) % LABEL_COLORS.length] }}
              aria-hidden
            />
            <input
              className="min-w-0 flex-1 bg-transparent text-sm font-medium text-ink outline-none placeholder:font-normal placeholder:text-ink-faint"
              aria-label={t("settings:categories.namePlaceholder")}
              value={name}
              onChange={(e) => setName(e.target.value)}
              onKeyDown={(e) => e.key === "Escape" && setAdding(false)}
              placeholder={t("settings:categories.namePlaceholder")}
              autoFocus
              spellCheck={false}
            />
          </div>
          <AutoText
            value={description}
            onChange={setDescription}
            placeholder={t("settings:categories.descriptionPlaceholder")}
            ariaLabel={t("settings:categories.descriptionPlaceholder")}
          />
          <div className="flex items-center gap-2 pl-5.5">
            <Button type="submit" variant="primary" size="sm" busy={busy} disabled={!name.trim()}>
              {t("settings:categories.create")}
            </Button>
            <Button variant="ghost" size="sm" onClick={() => setAdding(false)}>
              {t("settings:labels.cancel")}
            </Button>
            <span className="ml-auto text-xs text-ink-faint">{t("settings:categories.needsAi")}</span>
          </div>
        </form>
      ) : (
        <button
          type="button"
          onClick={() => setAdding(true)}
          className="flex w-full items-center gap-3 px-4 py-3 text-left text-sm text-ink-muted transition-colors hover:bg-bg2 hover:text-ink focus-visible:outline focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent"
        >
          <Icon name="plus" size={14} className="shrink-0" />
          {t("settings:categories.add")}
        </button>
      )}
    </div>
  );
}

/** Borderless text that grows with its content and reads as part of the row
 *  until hovered or focused, so a long description is never cut off. */
function AutoText({
  value,
  onChange,
  onBlur,
  placeholder,
  ariaLabel,
}: {
  value: string;
  onChange: (text: string) => void;
  onBlur?: () => void;
  placeholder: string;
  ariaLabel: string;
}) {
  const ref = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight}px`;
  }, [value, placeholder]);
  return (
    <textarea
      ref={ref}
      rows={1}
      value={value}
      onChange={(e) => onChange(e.target.value)}
      onBlur={onBlur}
      placeholder={placeholder}
      aria-label={ariaLabel}
      spellCheck
      className="-mx-2 -my-1 block w-[calc(100%+1rem)] resize-none overflow-hidden rounded-control border border-transparent bg-transparent px-2 py-1 text-sm leading-relaxed text-ink-muted transition-colors outline-none placeholder:text-ink-faint hover:bg-bg2 focus:border-hairline-strong focus:bg-bg1 focus:text-ink"
    />
  );
}

function CategoryRow({
  label,
  builtin,
  description,
  onDescription,
  onRemove,
}: {
  label: Label;
  builtin: boolean;
  description: string;
  onDescription: (text: string) => void;
  onRemove: () => void;
}) {
  const { t } = useTranslation();
  const [text, setText] = useState(description);
  useEffect(() => setText(description), [description]);
  const [armed, setArmed] = useState(false);
  useEffect(() => {
    if (!armed) return;
    const id = setTimeout(() => setArmed(false), 3000);
    return () => clearTimeout(id);
  }, [armed]);
  const edited = builtin && description.trim() !== "";
  return (
    <div className="group flex items-start gap-3 px-4 py-3">
      <span className="mt-[7px] size-2.5 shrink-0 rounded-full" style={{ background: label.color }} aria-hidden />
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <div className="flex min-h-6 items-center gap-2">
          <span className="min-w-0 truncate text-sm font-medium text-ink">{label.name}</span>
          {!builtin && (
            <span className="rounded-full bg-bg2 px-1.5 py-px text-2xs text-ink-faint">
              {t("settings:categories.custom")}
            </span>
          )}
          {edited && (
            <button
              type="button"
              className="text-2xs text-ink-faint underline-offset-2 opacity-0 transition-opacity group-hover:opacity-100 hover:text-ink hover:underline focus-visible:opacity-100"
              onClick={() => onDescription("")}
            >
              {t("settings:categories.useDefault")}
            </button>
          )}
        </div>
        <AutoText
          value={text}
          onChange={setText}
          onBlur={() => text.trim() !== description && onDescription(text)}
          placeholder={
            builtin
              ? t(`settings:categories.builtin.${label.keyword}`)
              : t("settings:categories.descriptionPlaceholder")
          }
          ariaLabel={t("settings:categories.descriptionLabel", { name: label.name })}
        />
      </div>
      {armed ? (
        <Button variant="danger" size="sm" onClick={onRemove}>
          {t("settings:labels.reallyDelete")}
        </Button>
      ) : (
        <button
          type="button"
          onClick={() => setArmed(true)}
          aria-label={t("settings:categories.deleteNamed", { name: label.name })}
          title={t("settings:labels.delete")}
          className="flex size-7 shrink-0 items-center justify-center rounded-control text-ink-faint opacity-0 transition-opacity group-hover:opacity-100 hover:bg-bg2 hover:text-danger focus-visible:opacity-100"
        >
          <Icon name="trash" size={14} />
        </button>
      )}
    </div>
  );
}
