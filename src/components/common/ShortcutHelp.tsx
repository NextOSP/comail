import { useState } from "react";
import { useTranslation } from "react-i18next";
import { commandKeys, getCommands, shortcutFor } from "../../keyboard/registry";
import { SHORTCUT_SECTIONS } from "../../keyboard/shortcuts";
import { useBetaUi } from "../../lib/betaUi";
import { useUi } from "../../stores/ui";
import { Button as KitButton } from "../kit/button/button";
import { Kbd } from "../kit/kbd/kbd";
import { SearchField } from "../kit/search-field/search-field";
import { Button } from "../ui/Button";
import { inputCls, SectionLabel } from "../ui/Field";
import { Modal } from "../ui/Modal";
import st from "./overlays.module.css";

const AI_HERE_KEY = "mod+j";

export function ShortcutHelp() {
  const { t } = useTranslation();
  const open = useUi((s) => s.helpOpen);
  const set = useUi((s) => s.set);
  const beta = useBetaUi();
  const [query, setQuery] = useState("");
  if (!open) {
    // Closed (Esc goes through the global esc-stack): start fresh next time.
    if (query) setQuery("");
    return null;
  }

  // Matches the title, hint, section name, the keys themselves ("⌘K",
  // "mod+k") and the command's aliases ("hamburger" finds the menu).
  const q = query.trim().toLowerCase();
  const matches = (...parts: (string | undefined)[]) =>
    !q || parts.some((p) => p != null && p.toLowerCase().includes(q));

  const bySection = new Map<string, { title: string; hint?: string; shortcut: string }[]>();
  for (const cmd of getCommands()) {
    const sc = shortcutFor(cmd);
    if (!sc) continue;
    // ⌘J is contextual (write in compose, summary in a thread, Ask in
    // search), so its per-context commands collapse into one "AI here" row.
    const aiHere = commandKeys(cmd).includes(AI_HERE_KEY);
    const title = aiHere
      ? t("commands:aiHere.title")
      : cmd.title
        ? cmd.title()
        : t(cmd.titleKey, cmd.titleParams);
    const hint = aiHere ? t("commands:aiHere.hint") : undefined;
    if (
      !matches(
        title,
        hint,
        sc,
        t(`commands:section.${cmd.section}`),
        ...commandKeys(cmd),
        ...(cmd.aliases ?? []),
      )
    )
      continue;
    const list = bySection.get(cmd.section) ?? [];
    if (!list.some((x) => x.title === title)) {
      list.push({ title, hint, shortcut: sc });
    }
    bySection.set(cmd.section, list);
  }

  const sections = SHORTCUT_SECTIONS.filter((s) => bySection.has(s));
  const customize = () => set({ helpOpen: false, panel: "settings", settingsTab: "shortcuts" });
  const close = () => {
    setQuery("");
    set({ helpOpen: false });
  };
  const empty = sections.length === 0 && <p className="py-6 text-center text-sm text-ink-faint">{t("common:shortcutHelp.noResults")}</p>;

  if (beta) {
    return (
      <Modal onClose={close} center width={720} className={st.help} title={t("common:shortcutHelp.title")}>
        <SearchField
          label={t("common:shortcutHelp.search")}
          placeholder={t("common:shortcutHelp.search")}
          value={query}
          onValueChange={setQuery}
          autoFocus
        />
        <div className={st.helpBar}>
          <span>{t("common:shortcutHelp.escToClose")}</span>
          <KitButton size="sm" variant="secondary" onClick={customize}>
            {t("common:shortcutHelp.customize")}
          </KitButton>
        </div>
        <div className={st.helpGrid}>
          {sections.map((section) => (
            <section key={section}>
              <h3 className={st.helpSection}>{t(`commands:section.${section}`)}</h3>
              <ul className={st.helpList}>
                {bySection.get(section)!.map((c) => (
                  <li key={c.title} className={st.helpRow}>
                    <span className={st.helpName}>
                      <span>{c.title}</span>
                      {c.hint && <span className={st.helpHint}>{c.hint}</span>}
                    </span>
                    <span className={st.helpKeys} data-keep-shortcuts>
                      {c.shortcut.split(" then ").map((part, i, arr) => (
                        <span key={i} className={st.helpKeys}>
                          <Kbd size="sm">{part}</Kbd>
                          {i < arr.length - 1 && <span className={st.helpThen}>{t("common:shortcutHelp.then")}</span>}
                        </span>
                      ))}
                    </span>
                  </li>
                ))}
              </ul>
            </section>
          ))}
        </div>
        {empty}
      </Modal>
    );
  }

  return (
    <Modal
      onClose={close}
      center
      width={720}
      className="max-h-[80vh] overflow-y-auto p-6"
    >
        <div className="mb-4 flex items-baseline justify-between">
          <h2 className="text-md font-semibold text-ink">{t("common:shortcutHelp.title")}</h2>
          <span className="flex items-baseline gap-3">
            <Button
              size="sm"
              variant="ghost"
              onClick={customize}
            >
              {t("common:shortcutHelp.customize")}
            </Button>
            <span className="text-sm text-ink-faint">{t("common:shortcutHelp.escToClose")}</span>
          </span>
        </div>
        <input
          type="text"
          autoFocus
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder={t("common:shortcutHelp.search")}
          aria-label={t("common:shortcutHelp.search")}
          className={`${inputCls} mb-4`}
        />
        {empty}
        <div className="grid grid-cols-2 gap-x-10 gap-y-5">
          {sections.map((section) => (
            <div key={section}>
              <SectionLabel>{t(`commands:section.${section}`)}</SectionLabel>
              <ul className="flex flex-col gap-1">
                {bySection.get(section)!.map((c) => (
                  <li key={c.title} className="flex items-center justify-between gap-4 py-0.5">
                    <span className="flex min-w-0 flex-col">
                      <span className="text-base text-ink-muted">{c.title}</span>
                      {c.hint && <span className="text-xs text-ink-faint">{c.hint}</span>}
                    </span>
                    <span className="flex shrink-0 gap-1" data-keep-shortcuts>
                      {c.shortcut.split(" then ").map((part, i, arr) => (
                        <span key={i} className="flex items-center gap-1">
                          <kbd className="co-kbd">{part}</kbd>
                          {i < arr.length - 1 && (
                            <span className="text-xs text-ink-faint">{t("common:shortcutHelp.then")}</span>
                          )}
                        </span>
                      ))}
                    </span>
                  </li>
                ))}
              </ul>
            </div>
          ))}
        </div>
    </Modal>
  );
}
