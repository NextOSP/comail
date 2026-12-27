import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { subscribeMockEvent } from "./mockEvents";
import { oldCopies } from "../lib/server";
import { forgetMockSend, mockComputerIsEmpty, mockLeft, mockOpenTracking, mockSendFrom, mockServer, setMockServerScenario } from "./mockServer";
import type { ServerDevice, ServerMovePhase, ServerMoveProgress, ServerStatus } from "./types";

const data = { accounts: [], drafts: 2, scheduled: [{ draftId: 7, subject: "Plan", sendAt: Date.now() + 3_600_000 }], snoozed: 1 };
const run = async (cmd: Parameters<typeof mockServer>[0], args: Record<string, unknown> = {}) => {
  const result = mockServer(cmd, args, data).then((value) => ({ value }), (error: Error) => ({ error: JSON.parse(error.message).code }));
  await vi.advanceTimersByTimeAsync(3_000);
  return result as Promise<{ value?: unknown; error?: string }>;
};
const status = async () => (await run("server_status")).value as ServerStatus;

let phases: ServerMovePhase[];
let last: ServerMoveProgress;
let off: () => void;

beforeEach(() => {
  vi.useFakeTimers();
  setMockServerScenario("off");
  phases = [];
  off = subscribeMockEvent("server:move:progress", (p) => {
    last = p;
    if (phases[phases.length - 1] !== p.phase) phases.push(p.phase);
  });
});
afterEach(() => {
  off();
  setMockServerScenario("off");
  vi.useRealTimers();
});

describe("mock server", () => {
  it("offers open tracking only once a server sends the mail", async () => {
    expect(mockOpenTracking()).toMatchObject({ available: false, reason: "no_server" });
    expect((await run("server_opens_check")).error).toBe("unreachable");
    setMockServerScenario("reinstalled");
    await run("server_connect_link", { link: "slimemail://pair?server=https%3A%2F%2Fa.example&code=ok" });
    expect(mockOpenTracking()).toMatchObject({ available: true, reason: null });
    expect((await run("server_opens_check")).value).toMatchObject({ result: "works" });
  });

  it("starts here, hands out the key until it is kept, then moves", async () => {
    await run("server_host_start", { startAtSignIn: true });
    expect(await status()).toMatchObject({ state: "online", hostedHere: true, moved: false, recoveryKeyPending: true });
    expect((await run("server_recovery_key")).value).toMatch(/^[A-Z0-9-]+$/);
    await run("server_recovery_key_confirm");
    expect((await run("server_recovery_key")).value).toBeNull();
    await run("server_move_start");
    await vi.advanceTimersByTimeAsync(20_000);
    expect(phases).toEqual(["pausing", "uploading", "confirming", "switching", "done"]);
    expect((await status()).moved).toBe(true);
  });

  it("needs no move on a freshly installed computer, and points out its old copy", async () => {
    setMockServerScenario("reinstalled");
    expect(mockComputerIsEmpty()).toBe(true);
    await run("server_connect_link", { link: "slimemail://pair?server=https%3A%2F%2Fa.example&code=ok" });
    expect(await status()).toMatchObject({ state: "online", moved: true, recoveryKeyPending: false });
    expect(mockComputerIsEmpty()).toBe(false);
    expect(oldCopies((await run("server_devices")).value as ServerDevice[]).map((d) => d.id)).toEqual(["d0"]);
  });

  it("goes back to the server already here instead of creating one", async () => {
    setMockServerScenario("existingHere");
    expect((await run("server_host_status")).value).toMatchObject({ existing: true, state: "stopped" });
    await run("server_host_start", { startAtSignIn: true });
    expect(await status()).toMatchObject({ hostedHere: true, moved: true, recoveryKeyPending: false });
  });

  it("keeps everything when the same server moved, and refuses another one", async () => {
    setMockServerScenario("offline");
    const pinned = (await status()).fingerprint;
    const link = (code: string) => `slimemail://pair?server=https%3A%2F%2Fnew.example&code=${code}&fp=${pinned}`;
    expect((await run("server_connect_link", { link: link("other") })).error).toBe("other_server");
    await run("server_connect_link", { link: link("ok") });
    expect(await status()).toMatchObject({ state: "online", url: "https://new.example", moved: true });
    expect((await status()).backupPath).not.toBeNull();
  });

  it("leaves the wrong server with a link from the right one, keeping unsent changes until then", async () => {
    setMockServerScenario("other_server");
    expect(await status()).toMatchObject({ state: "other_server", moved: true, waitingChanges: 3 });
    const pinned = (await status()).fingerprint;
    const link = (code: string) => `slimemail://pair?server=https%3A%2F%2Fnew.example&code=${code}&fp=${pinned}`;
    expect((await run("server_connect_link", { link: link("other") })).error).toBe("other_server");
    expect(await status()).toMatchObject({ state: "other_server", waitingChanges: 3 });
    await run("server_connect_link", { link: link("ok") });
    expect(await status()).toMatchObject({ state: "online", url: "https://new.example", moved: true });
  });

  it("changes nothing when a server can't prove it is the known one", async () => {
    setMockServerScenario("certificate_changed");
    const link = (code: string) => `slimemail://pair?server=https%3A%2F%2Fnew.example&code=${code}&fp=${"ab".repeat(32)}`;
    const before = await status();
    expect((await run("server_connect_link", { link: link("unproven") })).error).toBe("server_unproven");
    expect(await status()).toEqual(before);
    // With a valid proof the new certificate is simply the one to remember.
    await run("server_connect_link", { link: link("ok") });
    expect(await status()).toMatchObject({ state: "online", fingerprint: "ab".repeat(32), moved: true });
  });

  it("keeps apart what the server sends and what was never sent after disconnecting", async () => {
    setMockServerScenario("online");
    expect(mockSendFrom(901)).toBe("server");
    setMockServerScenario("offline");
    expect(mockSendFrom(902)).toBe("waiting");
    await run("server_disconnect", { keepCopy: true });
    expect([mockLeft(901), mockLeft(902), mockSendFrom(901)]).toEqual(["server", "notSent", "server"]);
    forgetMockSend(901);
    forgetMockSend(902);
  });

  it("changes nothing when the move fails or is cancelled", async () => {
    setMockServerScenario("moveFails");
    await run("server_move_start");
    await vi.advanceTimersByTimeAsync(20_000);
    expect(last.phase).toBe("failed");
    expect((await status()).moved).toBe(false);

    setMockServerScenario("notMoved");
    void mockServer("server_move_start", {}, data);
    await vi.advanceTimersByTimeAsync(1_500);
    await run("server_move_cancel");
    expect(last.phase).toBe("cancelled");
    expect((await status()).moved).toBe(false);
  });

  it("holds sends when the last answer is lost, until the person gives up", async () => {
    setMockServerScenario("answerLost");
    expect((await run("server_move_give_up")).error).toBe("other");
    await run("server_move_start");
    await vi.advanceTimersByTimeAsync(20_000);
    expect(last).toMatchObject({ phase: "switching", canCancel: false, error: { code: "unreachable" }, held: data.scheduled });
    expect((await run("server_move_cancel")).error).toBe("other");
    await run("server_move_give_up");
    expect(last).toMatchObject({ phase: "failed", held: [], error: { code: "gave_up" } });
  });

  it("refuses bad addresses, logins and codes", async () => {
    expect((await run("server_check", { url: "http://nas.local" })).error).toBe("insecure_address");
    expect((await run("server_check", { url: "https://down.example" })).error).toBe("unreachable");
    expect((await run("server_check", { url: "https://selfsigned.example" })).error).toBe("untrusted_certificate");
    const login = { url: "https://a.example", fingerprint: null, login: "me", password: "wrong" };
    expect((await run("server_connect", login)).error).toBe("wrong_login");
    expect((await run("server_connect_link", { link: "slimemail://pair?server=https%3A%2F%2Fa.example&code=wrong" })).error).toBe("wrong_code");
  });

  it("passes a waiting send to the server when it answers", () => {
    setMockServerScenario("offline");
    expect(mockSendFrom(41)).toBe("waiting");
    setMockServerScenario("online");
    expect(mockSendFrom(41)).toBe("server");
    forgetMockSend(41);
    setMockServerScenario("off");
    expect(mockSendFrom(42)).toBe("device");
    forgetMockSend(42);
  });
});
