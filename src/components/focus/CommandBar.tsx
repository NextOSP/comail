import { AnimatePresence, motion, useReducedMotion, type Transition } from "motion/react";
import { Search } from "lucide-react";
import { useTranslation } from "react-i18next";
import { buildCommandContext } from "../../keyboard/context";
import { getCommands, useShortcutHint } from "../../keyboard/registry";
import { useUi, type Screen } from "../../stores/ui";
import { Kbd } from "../kit/kbd/kbd";
import { motionTokens } from "../kit/motion-tokens";
import s from "./focus.module.css";

type Hint = { id: string; labelKey: string };

/** The shortcuts worth seeing in each context, most frequent first. */
const HINTS: Record<string, Hint[]> = {
  list: [
    { id: "mark-done", labelKey: "common:focus.done" },
    { id: "snooze", labelKey: "common:focus.later" },
    { id: "compose", labelKey: "common:focus.compose" },
  ],
  reader: [
    { id: "reply", labelKey: "common:focus.reply" },
    { id: "reply-all", labelKey: "common:focus.replyAll" },
    { id: "forward", labelKey: "common:focus.forward" },
    { id: "mark-done", labelKey: "common:focus.done" },
    { id: "snooze", labelKey: "common:focus.later" },
  ],
  selection: [
    { id: "mark-done", labelKey: "common:focus.done" },
    { id: "snooze", labelKey: "common:focus.later" },
    { id: "star", labelKey: "common:focus.star" },
    { id: "trash", labelKey: "common:focus.trash" },
  ],
  calendar: [
    { id: "create-event", labelKey: "common:focus.newEvent" },
    { id: "calendar-jump-today", labelKey: "common:focus.today" },
    { id: "calendar-back-inbox", labelKey: "common:focus.backToMail" },
  ],
  compose: [],
};

function runCommand(id: string) {
  const cmd = getCommands().find((c) => c.id === id);
  if (cmd) cmd.run(buildCommandContext());
}

/**
 * Floating command bar (the Focus UI's only chrome at the bottom): the way in
 * to ⌘K, plus the three to five shortcuts that matter right now. The hints
 * crossfade when the context changes (list → reader → selection); clicking a
 * hint runs the same command its key would.
 */
export function CommandBar({ screen }: { screen: Screen }) {
  const { t } = useTranslation();
  const reduce = useReducedMotion();
  const hint = useShortcutHint();
  const selection = useUi((st) => st.selection);
  const set = useUi((st) => st.set);
  const clearSelection = useUi((st) => st.clearSelection);

  const context =
    selection.length > 0 && (screen === "inbox" || screen === "search")
      ? "selection"
      : screen === "conversation"
        ? "reader"
        : screen === "calendar"
          ? "calendar"
          : screen === "compose"
            ? "compose"
            : "list";
  if (context === "compose") return null;

  const hints = HINTS[context].filter((h) => hint(h.id));
  const fade = reduce
    ? { initial: false as const, animate: { opacity: 1 }, exit: { opacity: 0, transition: { duration: 0 } } }
    : {
        initial: { opacity: 0, filter: `blur(${motionTokens.blur.subtle}px)` },
        animate: { opacity: 1, filter: "blur(0px)" },
        exit: { opacity: 0, transition: { duration: motionTokens.duration.exit } },
        transition: { duration: motionTokens.duration.fast, ease: [...motionTokens.ease.enter] } as Transition,
      };

  return (
    <div className={s.bar} role="toolbar" aria-label={t("common:focus.commandBar")}>
      <button type="button" className={s.barSearch} onClick={() => set({ paletteOpen: true })}>
        <Search size={16} strokeWidth={1.75} aria-hidden="true" />
        <span className={s.barSearchText}>{t("common:focus.searchOrCommand")}</span>
        <Kbd keys="mod+k" size="sm" />
      </button>
      <AnimatePresence mode="popLayout" initial={false}>
        <motion.div key={context} className={s.barHints} {...fade}>
          {context === "selection" && (
            <span className={s.selCount}>{t("common:selectedCount", { count: selection.length })}</span>
          )}
          {hints.map((h) => (
            <button key={h.id} type="button" className={s.hint} onClick={() => runCommand(h.id)}>
              {t(h.labelKey)}
              <Kbd size="sm">{hint(h.id)}</Kbd>
            </button>
          ))}
          {context === "selection" && (
            <button type="button" className={s.hint} onClick={clearSelection}>
              {t("common:action.clear")}
              <Kbd size="sm">Esc</Kbd>
            </button>
          )}
        </motion.div>
      </AnimatePresence>
    </div>
  );
}
