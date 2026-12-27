import { AnimatePresence, motion, useReducedMotion, type Transition } from "motion/react";
import { Search } from "lucide-react";
import { useTranslation } from "react-i18next";
import { mailboxAction } from "../../keyboard/context";
import { getCommands, runAvailableCommand, useShortcutHint } from "../../keyboard/registry";
import { useFocusCommandBar } from "../../lib/betaUi";
import { activeMailView, useUi, type Screen } from "../../stores/ui";
import { Kbd } from "../kit/kbd/kbd";
import { motionTokens } from "../kit/motion-tokens";
import s from "./focus.module.css";

type Hint = { id: string; labelKey: string };

/** The shortcuts worth seeing in each context, most frequent first. */
const HINTS: Record<string, Hint[]> = {
  list: [
    { id: "reply", labelKey: "common:focus.reply" },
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
    { id: "reply", labelKey: "common:focus.reply" },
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
  searchEmpty: [{ id: "compose", labelKey: "common:focus.compose" }],
  subscriptions: [{ id: "compose", labelKey: "common:focus.compose" }],
};

function runCommand(id: string) {
  const cmd = getCommands().find((c) => c.id === id);
  if (cmd) runAvailableCommand(cmd);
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
  const view = useUi(activeMailView);
  const selectedCount = useUi((st) => screen === "search"
    ? st.selection.filter((id) => st.visibleThreadIds.includes(id)).length
    : st.selection.length);
  const hasSearchRows = useUi((st) => st.searchMode === "search" && st.searchQuery.trim() !== "" && st.visibleThreadIds.length > 0);
  const set = useUi((st) => st.set);
  const clearSelection = useUi((st) => st.clearSelection);
  // An inline reply brings its own Send/Attach row; the bar would cover it.
  const replying = useUi((st) => st.composer?.replyTo != null);
  // The assistant chat has its own composer in the bar's place.
  const chatting = useUi((st) => st.searchMode === "ask");
  // Settings › Appearance › Command bar.
  const mode = useFocusCommandBar();
  const compact = mode === "compact";

  if (mode === "hidden") return null;
  if (screen === "compose" || (screen === "conversation" && replying) || (screen === "search" && chatting)) return null;
  let context = "list";
  if (screen === "calendar") context = "calendar";
  else if (screen === "subscriptions") context = "subscriptions";
  else if (screen === "conversation") context = "reader";
  else if (screen === "search" && !hasSearchRows) context = "searchEmpty";
  else if (selectedCount > 0) context = "selection";

  // A reply answers one email, so it leaves the bar when several are checked.
  const hints = HINTS[context].filter((h) =>
    hint(h.id) && !(context === "selection" && selectedCount > 1 && h.id === "reply"));
  const fade = reduce
    ? { initial: false as const, animate: { opacity: 1 }, exit: { opacity: 0, transition: { duration: 0 } } }
    : {
        initial: { opacity: 0, filter: `blur(${motionTokens.blur.subtle}px)` },
        animate: { opacity: 1, filter: "blur(0px)" },
        exit: { opacity: 0, transition: { duration: motionTokens.duration.exit } },
        transition: { duration: motionTokens.duration.fast, ease: [...motionTokens.ease.enter] } as Transition,
      };

  return (
    <div
      className={s.bar}
      data-compact={compact || undefined}
      role="toolbar"
      aria-label={t("common:focus.commandBar")}
    >
      <button
        type="button"
        className={s.barSearch}
        onClick={() => set({ paletteOpen: true })}
        aria-label={compact ? t("common:focus.searchOrCommand") : undefined}
        title={compact ? t("common:focus.searchOrCommand") : undefined}
      >
        <Search size={compact ? 15 : 16} strokeWidth={1.75} aria-hidden="true" />
        {!compact && <span className={s.barSearchText}>{t("common:focus.searchOrCommand")}</span>}
        <Kbd keys="mod+k" size="sm" />
      </button>
      <AnimatePresence mode="popLayout" initial={false}>
        <motion.div key={context} className={s.barHints} {...fade}>
          {context === "selection" && (
            <span className={s.selCount}>{t("common:selectedCount", { count: selectedCount })}</span>
          )}
          {hints.map((h) => {
            const label = t((h.id === "trash" && mailboxAction(view, "trash").labelKey) || h.labelKey);
            return (
              <button
                key={h.id}
                type="button"
                className={s.hint}
                onClick={() => runCommand(h.id)}
                aria-label={compact ? label : undefined}
                title={compact ? label : undefined}
              >
                {!compact && label}
                <Kbd size="sm">{hint(h.id)}</Kbd>
              </button>
            );
          })}
          {context === "selection" && (
            <button
              type="button"
              className={s.hint}
              onClick={clearSelection}
              aria-label={compact ? t("common:action.clear") : undefined}
              title={compact ? t("common:action.clear") : undefined}
            >
              {!compact && t("common:action.clear")}
              <Kbd size="sm">Esc</Kbd>
            </button>
          )}
        </motion.div>
      </AnimatePresence>
    </div>
  );
}
