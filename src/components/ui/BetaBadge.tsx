import { useTranslation } from "react-i18next";
import { Badge } from "../kit/badge/badge";
import styles from "./BetaBadge.module.css";

/** kit "Beta" tag for features that are still settling. Works in both UIs. */
export function BetaBadge({ className = "" }: { className?: string }) {
  const { t } = useTranslation();
  return (
    <Badge color="violet" size="sm" outline className={`${styles.tokens} ${className}`}>
      {t("common:beta")}
    </Badge>
  );
}
