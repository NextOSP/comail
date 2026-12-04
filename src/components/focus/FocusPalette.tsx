import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { useQuery } from "@tanstack/react-query";
import { CalendarPlus, PenLine, Search, Sparkles } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import i18n from "../../i18n";
import { buildCommandContext } from "../../keyboard/context";
import { getCommands, runAvailableCommand, shortcutFor, type Command } from "../../keyboard/registry";
import {
  describeIntent,
  intentRowKind,
  looksLikeInstruction,
  parseAiCommand,
  runAiCommand,
  runAiIntent,
} from "../../lib/aiCommand";
import { folderLeafName, isUserFolder } from "../../lib/folders";
import { useAiStatus, useFolders } from "../../queries/hooks";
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

/** How long typing must pause before the AI reads an instruction. */
const UNDERSTAND_DELAY_MS = 450;

/**
 * What the AI makes of an instruction-like query ("create meeting tmr 8pm
 * with Hoang"), read once typing pauses, so the palette can show it before
 * Enter and act on it without a second round trip. Nothing for plain search
 * terms, or with no AI set up.
 */
function useUnderstood(q: string) {
  const { data: status } = useAiStatus();
  const instruction = looksLikeInstruction(q);
  const [settled, setSettled] = useState("");
  useEffect(() => {
    const id = window.setTimeout(() => setSettled(q), UNDERSTAND_DELAY_MS);
    return () => window.clearTimeout(id);
  }, [q]);
  const enabled = instruction && settled === q && status?.configured === true;
  const { data, isFetching } = useQuery({
    queryKey: ["aiIntent", q],
    queryFn: () => parseAiCommand(q),
    enabled,
    staleTime: 5 * 60_000,
    retry: false,
  });
  return {
    instruction,
    intent: enabled ? data : undefined,
    // Typing, or the AI still reading it.
    pending: instruction && status?.configured === true && (settled !== q || isFetching),
  };
}

const INTENT_ICON = {
  event: <CalendarPlus size={16} strokeWidth={1.75} aria-hidden="true" />,
  email: <PenLine size={16} strokeWidth={1.75} aria-hidden="true" />,
  other: <Sparkles size={16} strokeWidth={1.75} aria-hidden="true" />,
};

function PaletteBody({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  const [query, setQuery] = useState("");
  const { data: folders } = useFolders(null);
  const understood = useUnderstood(query.trim());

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
      // An instruction ("create meeting tmr 8pm with Hoang") puts the AI row
      // first, named for what it will do and, once read, what the AI
      // understood ("Create event: Meeting with Hoang" / "Tomorrow, 8:00 PM");
      // plain terms keep search first. Every row matches through `keywords`,
      // and the boost keeps the AI row above search's closer label match.
      const fallback = t("common:focus.fallbackGroup");
      const search: CommandItem = {
        id: SEARCH_ID,
        label: t("common:focus.searchMail", { q }),
        group: fallback,
        keywords: [q],
        icon: <Search size={16} strokeWidth={1.75} aria-hidden="true" />,
      };
      if (understood.instruction) {
        const kind = intentRowKind(understood.intent, q);
        const read = understood.intent ? describeIntent(understood.intent) : null;
        out.push(
          {
            id: AI_ID,
            label: t(`common:focus.intent.${kind}`, { q: read?.title ?? `“${q}”` }),
            description: understood.pending ? t("common:focus.understanding") : (read?.detail ?? undefined),
            group: fallback,
            keywords: [q],
            icon: INTENT_ICON[kind],
            boost: 1000,
          },
          search,
        );
      } else {
        out.push(search);
        if (q.length >= 3)
          out.push({
            id: AI_ID,
            label: t("common:focus.askAi", { q }),
            group: fallback,
            keywords: [q],
            icon: INTENT_ICON.other,
          });
      }
    }
    return out;
  }, [commands, folders, query, t, understood.instruction, understood.intent, understood.pending]);

  const onSelect = (item: CommandItem) => {
    const q = query.trim();
    if (item.id === SEARCH_ID) {
      useUi.getState().openSearch({ query: q });
      return;
    }
    if (item.id === AI_ID) {
      // Already understood while typing: act on it at once.
      if (understood.intent) {
        runAiIntent(understood.intent, q);
        useUi.getState().set({ paletteOpen: false });
        return;
      }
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
    if (runAvailableCommand(cmd)) bumpUsage(cmd.id);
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
