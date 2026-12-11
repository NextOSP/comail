import { create } from "zustand";

// Update packages are local to this installation, so the preference is too.
const KEY = "comail:autoDownloadUpdates";

function readPreference(): boolean {
  try {
    return localStorage.getItem(KEY) === "1";
  } catch {
    return false;
  }
}

const usePreference = create<{ enabled: boolean }>(() => ({ enabled: readPreference() }));

export function useAutoDownloadUpdates() {
  return usePreference((s) => s.enabled);
}

export function setAutoDownloadUpdates(enabled: boolean) {
  usePreference.setState({ enabled });
  try {
    localStorage.setItem(KEY, enabled ? "1" : "0");
  } catch {
    // The setting still applies for this session when storage is blocked.
  }
}
