import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import type { CSSProperties } from "react";
import { useUi, type Screen } from "../../stores/ui";
import { useBetaFullWidth, useBetaReaderFullWidth, useFocusOpenMotion, useFocusThreadStyle } from "../../lib/betaUi";
import { motionTokens } from "../kit/motion-tokens";
import { CalendarDrawer } from "../calendar/CalendarDrawer";
import { CalendarScreen } from "../calendar/CalendarScreen";
import { ErrorBoundary } from "../common/ErrorBoundary";
import { Composer } from "../compose/Composer";
import { SidePane } from "../inbox/ContactPane";
import { SearchScreen } from "../search/SearchScreen";
import { SubscriptionsScreen } from "../subscriptions/SubscriptionsScreen";
import { CommandBar } from "./CommandBar";
import { FocusCalendar } from "./FocusCalendar";
import { FocusList } from "./FocusList";
import { FocusPalette } from "./FocusPalette";
import { FocusReader } from "./FocusReader";
import { FocusTopBar } from "./FocusTopBar";
import s from "./focus.module.css";

/**
 * BETA "Focus" shell, built on kit. No sidebar: one wide column,
 * a top bar for where-am-I, and a floating command bar for everything else.
 * The list stays mounted under the reader, so opening and closing a thread
 * never rebuilds or re-scrolls it.
 */
export function FocusShell({ screen }: { screen: Screen }) {
  const reduce = useReducedMotion();
  const openThreadId = useUi((st) => st.openThreadId);
  const composer = useUi((st) => st.composer);
  const monthView = useUi((st) => st.calendarView === "month");
  const mail = screen === "inbox" || screen === "conversation";
  const fullWidth = useBetaFullWidth();
  const readerFullWidth = useBetaReaderFullWidth();
  const openMotion = useFocusOpenMotion();
  const threadStyle = useFocusThreadStyle();

  // Non-mail screens rise in once; the mail column never re-enters.
  const enter = reduce
    ? { initial: false as const }
    : {
        initial: { opacity: 0, y: 8 },
        animate: { opacity: 1, y: 0 },
        transition: { ...motionTokens.spring.smooth },
      };

  return (
    <div
      className={s.shell}
      data-reading={(mail && openThreadId != null) || undefined}
      data-thread-style={threadStyle}
      style={{ "--fx-open": `${openMotion.duration}ms` } as CSSProperties}
    >
      <FocusTopBar screen={screen} />
      <main
        className={s.stage}
        data-full-width={fullWidth || undefined}
        data-reader-full-width={(readerFullWidth && openThreadId != null) || undefined}
      >
        {mail ? (
          <div className={s.column}>
            <FocusList hidden={openThreadId != null} />
            <AnimatePresence>
              {openThreadId != null && <FocusReader key="reader" threadId={openThreadId} />}
            </AnimatePresence>
          </div>
        ) : null}
        {/* Classic thread style: the contact pane beside an open conversation,
            as in the classic layout (wide windows only). */}
        {mail && threadStyle === "classic" && openThreadId != null && (
          <SidePane className="hidden w-[340px] shrink-0 border-l border-hairline bg-bg1 xl:flex" />
        )}
        {mail ? null : screen === "calendar" ? (
          <motion.div key="calendar" className={s.wide} {...enter}>
            <ErrorBoundary resetKey="calendar">
              {monthView ? <CalendarScreen /> : <FocusCalendar />}
            </ErrorBoundary>
          </motion.div>
        ) : screen === "subscriptions" ? (
          <motion.div key="subscriptions" className={s.column} {...enter}>
            <ErrorBoundary resetKey="subscriptions">
              <SubscriptionsScreen />
            </ErrorBoundary>
          </motion.div>
        ) : screen === "compose" && composer ? (
          <motion.div key="compose" className={s.column} {...enter}>
            <div className={s.sheet}>
              <ErrorBoundary resetKey="compose">
                <Composer
                  key={`${composer.mode}-${composer.replyTo?.id ?? "new"}-${composer.draftId ?? 0}`}
                  state={composer}
                />
              </ErrorBoundary>
            </div>
          </motion.div>
        ) : (
          <motion.div key="search" className={s.column} {...enter}>
            <ErrorBoundary resetKey="search">
              <SearchScreen />
            </ErrorBoundary>
          </motion.div>
        )}
        <CalendarDrawer />
      </main>
      <CommandBar screen={screen} />
      <FocusPalette />
    </div>
  );
}
