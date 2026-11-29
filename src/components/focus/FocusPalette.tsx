import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { Search, Sparkles } from "lucide-react";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import i18n from "../../i18n";
import { buildCommandContext } from "../../keyboard/context";
import { getCommands, shortcutFor, type Command } from "../../keyboard/registry";
import { runAiCommand } from "../../lib/aiCommand";
import { folderLeafName, isUserFolder } from "../../lib/folders";
import { useFolders } from "../../queries/hooks";
import { useUi } from "../../stores/ui";
import { CommandPalette, type CommandItem } from "../kit/command-palette/command-palette";
import { motionTokens } from "../kit/motion-tokens";
import s from "./focus.module.css";

const USAGE_KEY = "comail:cmd-usage";
function loadUsage(): Record<string, number> {
  try {
    return JSON.parse(localStorage.getItem(USAGE_KEY) ?? "{}") as Record<string, number>;
  } catch {
    return {};
  }
}
function bumpUsage(id: string) {
  const usage = loadUsage();
  usage[id] = (usage[id] ?? 0) + 1;
  try {
    localStorage.setItem(USAGE_KEY, JSON.stringify(usage));
  } catch {
    /* storage blocked */
  }
}

const SEARCH_ID = "__search";
const AI_ID = "__ai";

/**
 * ⌘K in the Focus UI: the kit's command palette over every comail command that
 * applies right now, the user's folders, and two fallbacks that always match
 * what was typed: search mail for it, or hand it to the AI.
 */
export function FocusPalette() {
  const open = useUi((st) => st.paletteOpen);
  const set = useUi((st) => st.set);
  const reduce = useReducedMotion();
  const close = () => set({ paletteOpen: false });
  return (
    <AnimatePresence>
      {open && (
        <div className={s.paletteLayer}>
          <motion.div
            className={s.paletteScrim}
            onMouseDown={close}
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0, transition: { duration: motionTokens.duration.exit } }}
            transition={{ duration: reduce ? 0 : motionTokens.duration.fast }}
          />
          <motion.div
            className={s.paletteBox}
            initial={reduce ? { opacity: 0 } : { opacity: 0, scale: 0.98, y: -6 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, scale: reduce ? 1 : 0.99, transition: { duration: motionTokens.duration.exit, ease: [...motionTokens.ease.exit] } }}
            transition={reduce ? { duration: 0 } : motionTokens.spring.smooth}
          >
            <PaletteBody onClose={close} />
          </motion.div>
        </div>
      )}
    </AnimatePresence>
  );
}

function PaletteBody({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  const [query, setQuery] = useState("");
  const { data: folders } = useFolders(null);

  const commands = useMemo(() => {
    // Availability as if the palette were closed: the command runs after it closes.
    const ctx = { ...buildCommandContext(), paletteOpen: false };
    const usage = loadUsage();
    return getCommands()
      .filter((c) => !c.hiddenInPalette && (!c.when || c.when(ctx)))
      .sort((a, b) => (usage[b.id] ?? 0) - (usage[a.id] ?? 0));
  }, []);
  const byId = useMemo(() => new Map(commands.map((c) => [c.id, c])), [commands]);

  const items = useMemo<CommandItem[]>(() => {
    const out: CommandItem[] = commands.map((c: Command) => ({
      id: c.id,
      label: c.title ? c.title() : t(c.titleKey, c.titleParams),
      group: c.section,
      keywords: c.aliases,
      shortcut: shortcutFor(c) || undefined,
    }));
    for (const f of (folders ?? []).filter(isUserFolder)) {
      const leaf = folderLeafName(f);
      out.push({
        id: `folder:${f.id}`,
        label: i18n.t("commands:title.goToFolder", { name: leaf }),
        group: "Go to",
        keywords: [leaf, f.imapName, `folder ${leaf}`],
      });
    }
    const q = query.trim();
    if (q) {
      // Always match the query itself, so Enter on anything typed does something.
      const fallback = t("common:focus.fallbackGroup");
      out.push({
        id: SEARCH_ID,
        label: t("common:focus.searchMail", { q }),
        group: fallback,
        keywords: [q],
        icon: <Search size={16} strokeWidth={1.75} aria-hidden="true" />,
      });
      if (q.length >= 3)
        out.push({
          id: AI_ID,
          label: t("common:focus.askAi", { q }),
          group: fallback,
          keywords: [q],
          icon: <Sparkles size={16} strokeWidth={1.75} aria-hidden="true" />,
        });
    }
    return out;
  }, [commands, folders, query, t]);

  const onSelect = (item: CommandItem) => {
    const q = query.trim();
    if (item.id === SEARCH_ID) {
      useUi.getState().set({ paletteOpen: false, searchOpen: true, searchQuery: q, openThreadId: null });
      return;
    }
    if (item.id === AI_ID) {
      void runAiCommand(q).finally(() => useUi.getState().set({ paletteOpen: false }));
      return;
    }
    if (item.id.startsWith("folder:")) {
      onClose();
      useUi.getState().selectFolder(Number(item.id.slice(7)));
      return;
    }
    const cmd = byId.get(item.id);
    if (!cmd) return;
    onClose();
    bumpUsage(cmd.id);
    cmd.run(buildCommandContext());
  };

  return (
    // the kit's palette keeps its query private; listen to the field's input
    // events from outside to add the search and AI fallbacks.
    <div onInput={(e) => setQuery((e.target as HTMLInputElement).value ?? "")}>
      <CommandPalette
        items={items}
        placeholder={t("common:focus.searchOrCommand")}
        label={t("common:focus.commandBar")}
        onSelect={onSelect}
        onClose={onClose}
        autoFocus
      />
    </div>
  );
}
