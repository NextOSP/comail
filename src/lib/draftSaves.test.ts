import { describe, expect, it, vi } from "vitest";
import { DraftSaves } from "./draftSaves";

describe("overlapping draft saves", () => {
  it("uses the ID from the previous save, including after switching accounts", async () => {
    const saves = new DraftSaves(null);
    let finishFirst!: (id: number) => void;
    const first = vi.fn(() => new Promise<number>((resolve) => { finishFirst = resolve; }));
    const move = vi.fn(async () => 84);
    const send = vi.fn(async () => 84);

    saves.markDirty();
    const autosaving = saves.save(first);
    saves.markDirty();
    const moving = saves.save(move);
    const sending = saves.save(send);
    expect(first).toHaveBeenCalledWith(null);
    expect(move).not.toHaveBeenCalled();
    expect(send).not.toHaveBeenCalled();

    finishFirst(42);
    await Promise.all([autosaving, moving, sending]);
    expect(move).toHaveBeenCalledWith(42);
    expect(send).toHaveBeenCalledWith(84);
    expect(saves.dirty).toBe(false);
  });

  it("keeps edits made during a save dirty and retries a failed write", async () => {
    const saves = new DraftSaves(7);
    saves.markDirty();
    let release!: (id: number) => void;
    const pending = saves.save(() => new Promise<number>((resolve) => { release = resolve; }));
    saves.markDirty();
    release(7);
    await pending;
    expect(saves.dirty).toBe(true);
    const failed = saves.save(async () => { throw new Error("disk unavailable"); });
    const retry = vi.fn(async () => 7);
    const next = saves.save(retry);
    await expect(failed).rejects.toThrow("disk unavailable");
    await next;
    expect(retry).toHaveBeenCalledWith(7);
    expect(saves.dirty).toBe(false);
    expect(saves.pending).toBeNull();
  });
});
