import { useTranslation } from "react-i18next";
import { useAskingInPanes } from "../../lib/layout";
import { useUi } from "../../stores/ui";
import { ErrorBoundary } from "../common/ErrorBoundary";
import { SearchScreen } from "../search/SearchScreen";
import { ConversationScreen } from "../thread/ConversationScreen";
import { Icon } from "../ui/Icon";
import { InboxScreen } from "./InboxScreen";

/**
 * Three panes (Settings > Appearance > Layout): the mail list, or search
 * results, in a column beside the open email. The sidebar is the first pane.
 * Opening a row shows it on the right; J / K in the email move through the
 * list, and Esc closes the email.
 *
 * Ask AI needs the width of both: the chat fills them, and an email opened from
 * an answer covers it until it is closed. The chat stays mounted throughout, so
 * a running answer and a half-typed question survive.
 */
export function ReadingPane() {
  const openThreadId = useUi((s) => s.openThreadId);
  const searchOpen = useUi((s) => s.searchOpen);
  const asking = useAskingInPanes();
  return (
    <>
      <div
        data-list-pane
        className={`min-h-0 overflow-hidden bg-bg1 [&>*]:min-w-0 ${
          !asking
            ? "flex w-[clamp(320px,36%,460px)] shrink-0 border-e border-hairline"
            : openThreadId == null ? "flex min-w-0 flex-1" : "hidden"
        }`}
      >
        <ErrorBoundary resetKey={searchOpen ? "search" : "list"}>
          {searchOpen ? <SearchScreen /> : <InboxScreen />}
        </ErrorBoundary>
      </div>
      <div className={`min-h-0 min-w-0 flex-1 overflow-hidden bg-bg1 ${asking && openThreadId == null ? "hidden" : "flex"}`}>
        <ErrorBoundary resetKey={`reader:${openThreadId ?? ""}`}>
          {openThreadId != null ? <ConversationScreen threadId={openThreadId} /> : <NothingOpen />}
        </ErrorBoundary>
      </div>
    </>
  );
}

function NothingOpen() {
  const { t } = useTranslation();
  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-2 text-center text-ink-faint">
      <Icon name="mail" size={28} />
      <p className="text-base text-ink-muted">{t("inbox:readingPane.empty")}</p>
      <p className="text-sm">{t("inbox:readingPane.hint")}</p>
    </div>
  );
}
