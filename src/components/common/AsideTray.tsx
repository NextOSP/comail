import { useTranslation } from "react-i18next";
import { useUnreadCounts } from "../../queries/hooks";
import { useUi } from "../../stores/ui";
import { Icon } from "../ui/Icon";

/** The tray under the inbox (#212): mail set aside with Shift+H stays out of
 *  the inbox and its tabs, one click away here. Hidden while it's empty. */
export function AsideTray({ className }: { className?: string }) {
  const { t } = useTranslation();
  const view = useUi((s) => s.view);
  const accountFilter = useUi((s) => s.accountFilter);
  const labelFilter = useUi((s) => s.labelFilter);
  const folderFilter = useUi((s) => s.folderFilter);
  const inbox = view === "inbox" && labelFilter == null && folderFilter == null;
  const { data: counts } = useUnreadCounts(accountFilter, inbox);
  const count = counts?.views.aside ?? 0;
  if (!inbox || count === 0) return null;
  return (
    <button
      type="button"
      className={
        className ??
        "flex w-full shrink-0 items-center gap-2 border-t border-hairline px-5 py-2 text-start text-sm text-ink-muted hover:bg-bg2"
      }
      onClick={() => useUi.getState().setView("aside")}
    >
      <Icon name="pin" size={13} />
      <span>{t("common:view.aside")}</span>
      <span className="tabular-nums opacity-70">{count}</span>
    </button>
  );
}
