import { describe, expect, it } from "vitest";
import type { Settings } from "../ipc/types";
import { soundAllowed } from "./sound";

const settings = (soundEnabled: boolean, sendSoundEnabled: boolean) =>
  ({ soundEnabled, sendSoundEnabled }) as Settings;

describe("soundAllowed", () => {
  it("gates the new-mail chime and the send sound independently", () => {
    expect(soundAllowed("new-email", settings(false, true))).toBe(false);
    expect(soundAllowed("send", settings(false, true))).toBe(true);
    expect(soundAllowed("new-email", settings(true, false))).toBe(true);
    expect(soundAllowed("send", settings(true, false))).toBe(false);
  });

  it("plays both before settings load", () => {
    expect(soundAllowed("new-email", undefined)).toBe(true);
    expect(soundAllowed("send", undefined)).toBe(true);
  });
});
