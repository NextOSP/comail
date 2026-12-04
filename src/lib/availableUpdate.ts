import { create } from "zustand";
import { checkForUpdate } from "../ipc/updater";

const useUpdateOffer = create<{ version: string | null }>(() => ({ version: null }));

export function useAvailableUpdate() {
  return useUpdateOffer((state) => state.version);
}

export function setAvailableUpdate(version: string | null) {
  useUpdateOffer.setState({ version });
}

let pendingCheck: Promise<string | null> | null = null;

/** Coalesce overlapping automatic and manual checks. Keep only the version so a
 * long-running session does not retain a Tauri updater resource or stale URL. */
export function refreshAvailableUpdate(): Promise<string | null> {
  pendingCheck ??= checkForUpdate().then(async (update) => {
    const version = update?.version ?? null;
    await update?.close().catch(() => {});
    setAvailableUpdate(version);
    return version;
  }).finally(() => {
    pendingCheck = null;
  });
  return pendingCheck;
}
