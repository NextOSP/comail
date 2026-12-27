import { describe, expect, it } from "vitest";
import type { ServerMoveProgress, ServerStatus } from "../ipc/types";
import {
  clockText, formatFingerprint, moveOnHold, moveRunning, moveStepState, nextStep, readServerTarget,
  needsNewLink, oldCopies, rowSendBadge, scheduledBadge, secondsLeft, sendLaterSide, serverErrorKey, serverStillSends,
  serverTrouble,
} from "./server";

const FP = "ab".repeat(32);
const problem = (text: string) => {
  const target = readServerTarget(text);
  return target.ok ? null : target.problem;
};
const url = (text: string) => {
  const target = readServerTarget(text);
  return target.ok ? target.url : null;
};

describe("readServerTarget", () => {
  it("assumes https and keeps only the origin", () => {
    expect(url("mail.example.org")).toBe("https://mail.example.org");
    expect(url(" https://Mail.example.org:8787/some/path?x=1 ")).toBe("https://mail.example.org:8787");
  });

  it("takes plain http only for this computer", () => {
    expect(url("http://localhost:8787")).toBe("http://localhost:8787");
    expect(url("localhost:8787")).toBe("http://localhost:8787");
    expect(url("http://127.0.0.1:8787")).toBe("http://127.0.0.1:8787");
    expect(url("http://[::1]:8787")).toBe("http://[::1]:8787");
    for (const bad of ["http://192.168.1.20:8787", "http://nas.local", "http://localhost.example.org", "http://127.0.0.1.example.org"]) {
      expect(problem(bad), bad).toBe("insecure_address");
    }
  });

  it("refuses what isn't an address", () => {
    expect(problem("  ")).toBe("empty");
    for (const bad of ["ftp://example.org", "https://", "my server", "https://me:secret@example.org", "slimemail://other?server=x"]) {
      expect(problem(bad), bad).toBe("bad_address");
    }
  });

  it("reads pairing and setup links", () => {
    expect(readServerTarget(`slimemail://pair?server=https%3A%2F%2F192.168.1.20%3A8787&code=abc&fp=${FP.toUpperCase()}`))
      .toEqual({ ok: true, url: "https://192.168.1.20:8787", link: "pair", fingerprint: FP, code: "abc" });
    expect(readServerTarget("slimemail://setup?server=https%3A%2F%2Fmail.example.org&code=x-y"))
      .toEqual({ ok: true, url: "https://mail.example.org", link: "setup", fingerprint: null, code: "x-y" });
  });

  it("never drops a fingerprint it can't read, and stops at newer or unencrypted links", () => {
    const link = (rest: string, server = "https%3A%2F%2Fa.example") => `slimemail://pair?server=${server}${rest}`;
    expect(problem(link("&code=abc&fp=1234"))).toBe("bad_address");
    expect(problem(link("&code=abc&fp="))).toBe("bad_address");
    expect(problem(link(`&fp=${FP}`))).toBe("bad_address");
    expect(problem(link(`&code=abc&fp=${FP}&v=2`))).toBe("protocol_unsupported");
    expect(problem(link(`&code=abc&fp=${FP}`, "http%3A%2F%2F192.168.1.20"))).toBe("insecure_address");
  });
});

const on: ServerStatus = {
  state: "online", url: "https://a.example", serverId: "s1", serverKey: "5e".repeat(32), login: "me", fingerprint: FP, seenFingerprint: null, hostedHere: false,
  moved: true, lastSyncAt: 1, waitingChanges: 0, recoveryKeyPending: false, backupPath: null,
};

describe("what to show", () => {
  it("asks for the recovery key before the move, and for nothing while stopped", () => {
    expect(nextStep({ ...on, moved: false, recoveryKeyPending: true })).toBe("recovery");
    expect(nextStep({ ...on, moved: false })).toBe("move");
    expect(nextStep(on)).toBeNull();
    for (const state of ["off", "signed_out", "certificate_changed", "other_server"] as const) {
      expect(nextStep({ ...on, state, moved: false, recoveryKeyPending: true })).toBeNull();
    }
  });

  it("says which side a scheduled send leaves from", () => {
    expect(sendLaterSide(undefined)).toBe("device");
    expect(sendLaterSide({ ...on, moved: false })).toBe("device");
    expect(sendLaterSide(on)).toBe("server");
    expect(sendLaterSide({ ...on, hostedHere: true })).toBe("serverHere");
    for (const state of ["offline", "connecting", "signed_out", "certificate_changed", "other_server"] as const) {
      expect(sendLaterSide({ ...on, state })).toBe("waiting");
    }
  });

  it("keeps showing a waiting send after its time", () => {
    const now = 1_000_000;
    expect(scheduledBadge(undefined, now + 120_000, now)).toBe("scheduled");
    expect(scheduledBadge("server", now + 120_000, now)).toBe("scheduledServer");
    expect(scheduledBadge("waiting", now + 5_000, now)).toBe("waiting");
    expect(scheduledBadge("waiting", now - 5_000, now)).toBe("waitingLate");
    expect(scheduledBadge("device", now + 5_000, now)).toBeNull();
    expect(scheduledBadge("waiting", null, now)).toBeNull();
  });

  it("knows which messages a server still sends after disconnecting", () => {
    const draft = { isDraft: true, sendFrom: "server", sendState: "unconfirmed" } as const;
    expect(serverStillSends(draft, "off")).toBe("yes");
    // Also once this computer uses another server.
    expect(serverStillSends(draft, "online")).toBe("yes");
    // Scheduled on the connected server: that can still be cancelled.
    expect(serverStillSends({ ...draft, sendState: "queued" }, "online")).toBeNull();
    expect(serverStillSends({ ...draft, sendState: "queued" }, "off")).toBe("yes");
    expect(serverStillSends({ ...draft, isDraft: false }, "off")).toBeNull();
  });

  it("tells a lost answer from other unconfirmed deliveries and from mail that never left", () => {
    const draft = { isDraft: true, sendFrom: null } as const;
    expect(serverStillSends({ ...draft, sendState: "may_still_send" }, "off")).toBe("maybe");
    expect(serverStillSends({ ...draft, sendState: "unconfirmed" }, "off")).toBeNull();
    expect(serverStillSends({ ...draft, sendState: "not_sent" }, "off")).toBeNull();
  });

  it("says in a list what became of a queued message", () => {
    expect(rowSendBadge({ sendState: "not_sent" })?.key).toBe("server:notSent.badge");
    expect(rowSendBadge({ sendState: "may_still_send" })?.key).toBe("server:maySend.badge");
    expect(rowSendBadge({ sendState: "queued", sendFrom: "waiting" })?.key).toBe("server:badge.rowWaiting");
    expect(rowSendBadge({ sendState: "unconfirmed", sendFrom: "server" })?.key).toBe("server:badge.rowServer");
    expect(rowSendBadge({ sendState: "queued", sendFrom: "device" })).toBeNull();
    expect(rowSendBadge({})).toBeNull();
  });

  it("guesses earlier installs of this computer only when their time and name fit", () => {
    const device = (id: string, name: string, createdAt: number, lastSeen: number, current = false) =>
      ({ id, name, createdAt, lastSeen, current });
    const now = device("now", "MacBook", 1000, 2000, true);
    const ids = (...others: ReturnType<typeof device>[]) => oldCopies([now, ...others]).map((d) => d.id);
    expect(ids(device("old", "MacBook", 10, 900), device("phone", "Pixel", 10, 900))).toEqual(["old"]);
    // Still in use after this one signed in: another computer with the same name.
    expect(ids(device("twin", "MacBook", 10, 1500))).toEqual([]);
    expect(oldCopies([device("old", "MacBook", 10, 900)])).toEqual([]);
  });

  it("sends only link problems back to the link", () => {
    for (const code of ["untrusted_certificate", "certificate_changed", "wrong_code"]) expect(needsNewLink(code)).toBe(true);
    for (const code of ["wrong_login", "unreachable", "other_server"]) expect(needsNewLink(code)).toBe(false);
  });

  it("orders the move's steps and knows when it is on hold", () => {
    const progress: ServerMoveProgress = {
      phase: "confirming", done: 0, total: 0, canCancel: true, error: null, held: [], backupPath: null,
    };
    expect(moveStepState("confirming", "uploading")).toBe("done");
    expect(moveStepState("confirming", "confirming")).toBe("current");
    expect(moveStepState("confirming", "switching")).toBe("todo");
    expect(moveStepState("done", "switching")).toBe("done");
    expect(moveRunning(progress)).toBe(true);
    expect(moveRunning({ phase: "failed" })).toBe(false);
    const lost = { code: "unreachable", message: "" };
    expect(moveOnHold({ ...progress, phase: "switching", error: lost })).toBe(true);
    expect(moveOnHold({ ...progress, phase: "switching" })).toBe(false);
    expect(moveOnHold({ ...progress, phase: "failed", error: lost })).toBe(false);
  });

  it("formats codes, fingerprints and errors", () => {
    expect(formatFingerprint("a1b2c3d4e5")).toBe("A1B2 C3D4 E5");
    expect(secondsLeft(10_500, 9_000)).toBe(2);
    expect(secondsLeft(9_000, 10_000)).toBe(0);
    expect(clockText(119)).toBe("1:59");
    expect(clockText(5)).toBe("0:05");
    expect(serverErrorKey("wrong_login")).toBe("server:errors.wrong_login");
    expect(serverErrorKey("something_new")).toBeNull();
  });
});

describe("serverTrouble", () => {
  const at = (state: ServerStatus["state"], lastSyncAt: number | null) => serverTrouble({ state, lastSyncAt } as ServerStatus, 60 * 60_000);
  it("speaks up at once when only the person can fix it, and later when the server is merely away", () => {
    expect(at("signed_out", 60 * 60_000)).toBe("signed_out");
    expect(at("certificate_changed", null)).toBe("certificate_changed");
    expect(at("offline", 50 * 60_000)).toBeNull();
    expect(at("offline", 30 * 60_000)).toBe("offline");
    expect(at("online", null)).toBeNull();
    expect(at("off", null)).toBeNull();
    expect(serverTrouble(undefined, 0)).toBeNull();
  });
});
