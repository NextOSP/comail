import type { UseQueryResult } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Button } from "../ui/Button";

type CalendarRequest = Pick<UseQueryResult, "isError" | "isFetching" | "refetch">;

export function CalendarEventsStatus({ query }: { query: CalendarRequest }) {
  const { t } = useTranslation();
  return (
    <div className="flex flex-wrap items-center justify-center gap-2 p-3 text-sm text-ink-muted">
      {query.isError ? (
        <>
          <span role="alert">{t("calendar:eventsLoadError")}</span>
          <Button size="sm" busy={query.isFetching} onClick={() => void query.refetch()}>
            {t("errors:crash.retry")}
          </Button>
        </>
      ) : (
        <span role="status">{t("common:loading")}</span>
      )}
    </div>
  );
}
