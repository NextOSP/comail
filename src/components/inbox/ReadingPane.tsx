import { useTranslation } from "react-i18next";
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
 */
export function ReadingPane() {
  const openThreadId = useUi((s) => s.openThreadId);
  const searchOpen = useUi((s) => s.searchOpen);
  return (
    <>
      <div
        data-list-pane
        className="flex min-h-0 w-[clamp(320px,36%,460px)] shrink-0 overflow-hidden border-e border-hairline bg-bg1 [&>*]:min-w-0"
      >
        <ErrorBoundary resetKey={searchOpen ? "search" : "list"}>
          {searchOpen ? <SearchScreen /> : <InboxScreen />}
        </ErrorBoundary>
      </div>
      <div className="flex min-h-0 min-w-0 flex-1 overflow-hidden bg-bg1">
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
