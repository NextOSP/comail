import type { EmbeddingStatus } from "../ipc/types";

/** The model that ships with comail (Rust `embed::DEFAULT_MODEL`). */
export const BUNDLED_EMBEDDING_MODEL = "bge-small-en-v1.5";

/**
 * Local embedding models mirrored from the Rust `embed::registry`.
 * `downloadBytes` is roughly what a first use fetches from Hugging Face (all
 * but the bundled model), for the notice under the model picker.
 */
export const EMBEDDING_MODELS: { id: string; label: string; downloadBytes?: number }[] = [
  { id: BUNDLED_EMBEDDING_MODEL, label: "BGE Small (384d · fast · bundled)" },
  { id: "all-MiniLM-L6-v2", label: "MiniLM L6 (384d · fast)", downloadBytes: 91e6 },
  { id: "bge-base-en-v1.5", label: "BGE Base (768d · higher quality)", downloadBytes: 440e6 },
  {
    id: "paraphrase-multilingual-MiniLM-L12-v2",
    label: "Multilingual MiniLM (384d · 50+ languages)",
    downloadBytes: 480e6,
  },
];

/**
 * Whether picking `model` means downloading it: any registry model but the
 * bundled one (an unknown key falls back to the bundled model), unless the
 * status says its files are already on this computer. Returns the
 * approximate size (null when unknown), or false.
 */
export function modelDownloadNeeded(
  model: string,
  status: Pick<EmbeddingStatus, "model" | "modelOnDisk"> | undefined,
): { bytes: number | null } | false {
  const spec = EMBEDDING_MODELS.find((m) => m.id === model);
  if (!spec || spec.id === BUNDLED_EMBEDDING_MODEL) return false;
  if (status && status.model === model && status.modelOnDisk) return false;
  return { bytes: spec.downloadBytes ?? null };
}

/**
 * What the model is doing before the index can serve: fetching it from the
 * network, or loading it from disk. Null once it is ready.
 */
export function modelPhase(
  status: Pick<EmbeddingStatus, "ready" | "downloading" | "downloadBytes" | "downloadTotal">,
): { kind: "downloading"; received: number; total: number; percent: number | null } | { kind: "loading" } | null {
  if (status.ready) return null;
  if (!status.downloading) return { kind: "loading" };
  const { downloadBytes: received, downloadTotal: total } = status;
  const percent = total > 0 ? Math.max(0, Math.min(99, Math.floor((received / total) * 100))) : null;
  return { kind: "downloading", received, total, percent };
}
