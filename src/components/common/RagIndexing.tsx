import { useTranslation } from "react-i18next";
import i18n from "../../i18n";
import { modelPhase } from "../../lib/embeddingModels";
import { formatSize } from "../../lib/format";
import { useEmbeddingStatus } from "../../queries/hooks";
import { useUi } from "../../stores/ui";

/**
 * What the indexing indicator would say right now, or null while semantic
 * search is off or idle. Shared by the classic pill and the BETA status dot.
 */
export function useRagIndexing(): { label: string; detail: string; cpu: string; percent: number | null } | null {
  const { t } = useTranslation();
  const { data: status } = useEmbeddingStatus();
  if (!status?.enabled) return null;
  const phase = modelPhase(status);
  const cpu = t("common:ragIndexing.cpu");
  if (phase?.kind === "downloading") {
    return {
      percent: phase.percent,
      label: t("common:ragIndexing.downloading"),
      detail:
        phase.total > 0
          ? t("common:ragIndexing.downloadingProgress", {
              received: formatSize(phase.received),
              total: formatSize(phase.total),
            })
          : t("common:ragIndexing.downloadingDetail"),
      cpu,
    };
  }
  const loading = phase != null;
  if (!loading && status.pending <= 0) return null;

  const pct = !loading && status.total > 0 ? Math.max(0, Math.min(99, Math.floor((status.embedded / status.total) * 100))) : null;
  return {
    percent: pct,
    label: loading ? t("common:ragIndexing.loading") : t("common:ragIndexing.label", { pct: pct ?? 0 }),
    detail: loading
      ? t("common:ragIndexing.loadingDetail")
      : t("common:ragIndexing.detail", {
          count: status.pending,
          n: status.pending.toLocaleString(i18n.language),
        }),
    cpu,
  };
}

export function openRagSettings() {
  useUi.getState().set({ panel: "settings", settingsTab: "rag" });
}

/**
 * Small "Indexing…" pill for the top bar. Shown only while semantic search
 * is enabled and still working: loading its model, or embedding queued
 * mail. That is when it can keep the CPU busy, so the tooltip says so.
 * Clicking it opens Settings → RAG Search.
 */
export function RagIndexingIndicator({ className = "" }: { className?: string }) {
  const indexing = useRagIndexing();
  if (!indexing) return null;
  const { label, detail, cpu } = indexing;

  return (
    <button
      type="button"
      className={`inline-flex h-7 shrink-0 items-center gap-1.5 rounded-full border border-hairline bg-bg1 px-2.5 text-xs text-ink-muted transition-colors hover:text-ink ${className}`}
      title={`${detail}\n${cpu}`}
      aria-label={`${label}. ${detail}. ${cpu}`}
      onClick={openRagSettings}
    >
      <span className="relative flex size-2" aria-hidden>
        <span className="absolute inset-0 animate-ping rounded-full bg-accent opacity-60 motion-reduce:hidden" />
        <span className="relative size-2 rounded-full bg-accent" />
      </span>
      <span className="tabular-nums">{label}</span>
    </button>
  );
}
