import { describe, expect, it } from "vitest";
import { BUNDLED_EMBEDDING_MODEL, modelDownloadNeeded, modelPhase } from "./embeddingModels";

describe("modelDownloadNeeded", () => {
  it("never for the bundled model or an unknown key (falls back to it)", () => {
    expect(modelDownloadNeeded(BUNDLED_EMBEDDING_MODEL, undefined)).toBe(false);
    expect(modelDownloadNeeded("", undefined)).toBe(false);
    expect(modelDownloadNeeded("nope", undefined)).toBe(false);
  });

  it("for another model until its files are on disk", () => {
    const need = modelDownloadNeeded("bge-base-en-v1.5", undefined);
    expect(need).toEqual({ bytes: expect.any(Number) });
    expect(modelDownloadNeeded("bge-base-en-v1.5", { model: "bge-base-en-v1.5", modelOnDisk: false })).toBeTruthy();
    expect(modelDownloadNeeded("bge-base-en-v1.5", { model: "bge-base-en-v1.5", modelOnDisk: true })).toBe(false);
    // A status still about the previous model says nothing about this one.
    expect(modelDownloadNeeded("bge-base-en-v1.5", { model: BUNDLED_EMBEDDING_MODEL, modelOnDisk: true })).toBeTruthy();
  });
});

describe("modelPhase", () => {
  const base = { ready: false, downloading: false, downloadBytes: 0, downloadTotal: 0 };

  it("is null once ready", () => {
    expect(modelPhase({ ...base, ready: true })).toBeNull();
  });

  it("loads from disk when not downloading", () => {
    expect(modelPhase(base)).toEqual({ kind: "loading" });
  });

  it("reports download progress, capped below 100%", () => {
    expect(modelPhase({ ...base, downloading: true, downloadBytes: 25, downloadTotal: 100 })).toEqual({
      kind: "downloading",
      received: 25,
      total: 100,
      percent: 25,
    });
    expect(modelPhase({ ...base, downloading: true, downloadBytes: 100, downloadTotal: 100 })).toMatchObject({ percent: 99 });
    expect(modelPhase({ ...base, downloading: true })).toMatchObject({ kind: "downloading", percent: null });
  });
});
