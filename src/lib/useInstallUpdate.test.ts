import { beforeEach, describe, expect, it, vi } from "vitest";
import type { DownloadProgress, UpdateInfo } from "../ipc/updater";

vi.mock("../ipc/updater", () => ({
  checkForUpdate: vi.fn(),
  relaunchAfterUpdate: vi.fn(),
}));

async function setup() {
  const api = await import("../ipc/updater");
  const flow = await import("./useInstallUpdate");
  const available = await import("./availableUpdate");
  const update = {
    version: "0.2.61",
    currentVersion: "0.2.60",
    download: vi.fn<UpdateInfo["download"]>().mockResolvedValue(undefined),
    install: vi.fn<UpdateInfo["install"]>().mockResolvedValue(undefined),
    close: vi.fn<UpdateInfo["close"]>().mockResolvedValue(undefined),
  };
  vi.mocked(api.checkForUpdate).mockResolvedValue(update);
  vi.mocked(api.relaunchAfterUpdate).mockResolvedValue(undefined);
  return { api, update, available, ...flow, status: () => flow.useUpdateInstallStatus.getState().status };
}

beforeEach(() => {
  vi.resetModules();
  vi.resetAllMocks();
});

describe("staged updater", () => {
  it("reports progress and waits for a second action before installing or restarting", async () => {
    const { api, update, advanceUpdate, status, available } = await setup();
    let report: ((p: DownloadProgress) => void) | undefined;
    let finish: (() => void) | undefined;
    update.download.mockImplementationOnce((onProgress) => new Promise<void>((resolve) => {
      report = onProgress;
      finish = resolve;
    }));

    const download = advanceUpdate();
    await Promise.resolve();
    expect(status()).toEqual({ kind: "downloading", percent: null });
    report?.({ fraction: 0.42, downloaded: 42, total: 100 });
    expect(status()).toEqual({ kind: "downloading", percent: 42 });
    await advanceUpdate();
    expect(update.download).toHaveBeenCalledTimes(1);
    report?.({ fraction: 1, downloaded: 100, total: 100 });
    expect(status()).toEqual({ kind: "downloading", percent: 99 });
    finish?.();
    await download;

    report?.({ fraction: 1, downloaded: 100, total: 100 });
    expect(status()).toEqual({ kind: "ready", version: "0.2.61" });
    expect(update.install).not.toHaveBeenCalled();
    expect(update.close).not.toHaveBeenCalled();
    expect(api.relaunchAfterUpdate).not.toHaveBeenCalled();

    available.setAvailableUpdate(null); // An automatic check cannot discard the staged download.
    await advanceUpdate();
    expect(update.install).toHaveBeenCalledOnce();
    expect(update.close).toHaveBeenCalledOnce();
    expect(api.relaunchAfterUpdate).toHaveBeenCalledOnce();
  });

  it("does not install when the automatic downloader sees an already staged update", async () => {
    const { api, update, downloadAvailableUpdateAutomatically, status } = await setup();
    await Promise.all([downloadAvailableUpdateAutomatically(), downloadAvailableUpdateAutomatically()]);
    expect(status()).toMatchObject({ kind: "ready" });
    await downloadAvailableUpdateAutomatically();
    expect(update.download).toHaveBeenCalledOnce();
    expect(update.install).not.toHaveBeenCalled();
    expect(api.relaunchAfterUpdate).not.toHaveBeenCalled();
  });

  it("releases a failed download and allows retry without restarting", async () => {
    const { update, api, advanceUpdate, status } = await setup();
    update.download.mockRejectedValueOnce(new Error("Network unavailable"));
    await advanceUpdate();
    expect(status()).toMatchObject({ kind: "error", retry: "download" });
    expect(update.close).toHaveBeenCalledOnce();
    expect(api.relaunchAfterUpdate).not.toHaveBeenCalled();
    await advanceUpdate();
    expect(status()).toMatchObject({ kind: "ready" });
  });

  it("retries only the restart if installation already succeeded", async () => {
    const { update, api, advanceUpdate, status } = await setup();
    vi.mocked(api.relaunchAfterUpdate).mockRejectedValueOnce(new Error("Could not restart"));
    await advanceUpdate();
    await advanceUpdate();
    expect(status()).toMatchObject({ kind: "error", retry: "restart" });
    await advanceUpdate();
    expect(update.install).toHaveBeenCalledOnce();
    expect(api.relaunchAfterUpdate).toHaveBeenCalledTimes(2);
  });

  it("returns to download after an install failure and does not restart", async () => {
    const { update, api, advanceUpdate, status } = await setup();
    update.install.mockRejectedValueOnce(new Error("Install failed"));
    await advanceUpdate();
    await advanceUpdate();
    expect(status()).toMatchObject({ kind: "error", retry: "download" });
    expect(update.close).toHaveBeenCalledOnce();
    expect(api.relaunchAfterUpdate).not.toHaveBeenCalled();
  });

  it("drops a finished download when a newer release comes out, so it can't install the old one", async () => {
    const { update, advanceUpdate, discardStaleDownload, status } = await setup();
    await advanceUpdate();
    expect(status()).toEqual({ kind: "ready", version: "0.2.61" });
    await discardStaleDownload("0.2.61"); // same version: kept
    expect(status()).toMatchObject({ kind: "ready" });
    await discardStaleDownload("0.2.62");
    expect(status()).toBeNull();
    expect(update.close).toHaveBeenCalledOnce();
    expect(update.install).not.toHaveBeenCalled();
  });

  it("gives up on a download that stops receiving data, so it can be retried", async () => {
    vi.useFakeTimers();
    try {
      const { update, advanceUpdate, status } = await setup();
      update.download.mockImplementationOnce(() => new Promise<void>(() => {}));
      const download = advanceUpdate();
      await vi.advanceTimersByTimeAsync(91_000);
      await download;
      expect(status()).toMatchObject({ kind: "error", retry: "download" });
      expect(update.close).toHaveBeenCalledOnce();
    } finally {
      vi.useRealTimers();
    }
  });

  it("explains update errors instead of showing the updater's raw text", async () => {
    const { updateErrorText } = await setup();
    const t = ((key: string) => key) as never;
    expect(updateErrorText({ message: "error sending request for url (https://x/latest.json)", retry: "download" }, t))
      .toBe("settings:about.updateNetworkError");
    expect(updateErrorText({ message: "signature mismatch", retry: "download" }, t)).toBe("settings:about.updateDownloadFailed");
    expect(updateErrorText({ message: "anything", retry: "restart" }, t)).toBe("settings:about.restartFailed");
  });
});
