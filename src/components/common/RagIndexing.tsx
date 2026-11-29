import { useTranslation } from "react-i18next";
import i18n from "../../i18n";
import { useEmbeddingStatus } from "../../queries/hooks";
import { useUi } from "../../stores/ui";

/**
 * Small "Indexing…" pill for the top bar. Shown only while semantic search
 * is enabled and still working: loading its model, or embedding queued
 * mail. That is when it can keep the CPU busy, so the tooltip says so.
 * Clicking it opens Settings → RAG Search.
 */
export function RagIndexingIndicator({ className = "" }: { className?: string }) {
  const { t } = useTranslation();
  const { data: status } = useEmbeddingStatus();
  if (!status?.enabled) return null;
  const loading = !status.ready;
  if (!loading && status.pending <= 0) return null;

  const pct = status.total > 0 ? Math.min(99, Math.floor((status.embedded / status.total) * 100)) : 0;
  const label = loading
    ? t("common:ragIndexing.loading")
    : t("common:ragIndexing.label", { pct });
  const detail = loading
    ? t("common:ragIndexing.loadingDetail")
    : t("common:ragIndexing.detail", {
        count: status.pending,
        n: status.pending.toLocaleString(i18n.language),
      });

  return (
    <button
      type="button"
      className={`inline-flex h-7 shrink-0 items-center gap-1.5 rounded-full border border-hairline bg-bg1 px-2.5 text-xs text-ink-muted transition-colors hover:text-ink ${className}`}
      title={`${detail}\n${t("common:ragIndexing.cpu")}`}
      aria-label={`${label}. ${detail}. ${t("common:ragIndexing.cpu")}`}
      onClick={() => useUi.getState().set({ panel: "settings", settingsTab: "rag" })}
    >
      <span className="relative flex size-2" aria-hidden>
        <span className="absolute inset-0 animate-ping rounded-full bg-accent opacity-60 motion-reduce:hidden" />
        <span className="relative size-2 rounded-full bg-accent" />
      </span>
      <span className="tabular-nums">{label}</span>
    </button>
  );
}
