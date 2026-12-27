// The browser fixture's own server: every state the "Your server" screens can
// show. Settings > Sync has a demo picker that jumps straight to one.
//
// Addresses with a meaning: "down…" doesn't answer, "selfsigned…" shows a
// certificate nobody vouches for, "new…" has no owner yet. The password or
// setup code "wrong" is refused, and a link with the code "other" belongs to
// another server, with "unproven" to one that can't prove it is the known one.

import { isThisComputer, readServerTarget } from "../lib/server";
import { emitMockEvent } from "./mockEvents";
import type {
  Account,
  SendFrom,
  ServerCheck,
  ServerDevice,
  ServerHostStatus,
  ServerMovePreview,
  ServerMoveProgress,
  ServerMoveSend,
  OpenTrackingStatus,
  ServerPairingCode,
  ServerStatus,
} from "./types";

const MINUTE = 60_000;
const DAY = 24 * 60 * MINUTE;
const FINGERPRINT = "3f9a1c7be25d40886b1fd3a97c02e4585d6a90b7e1c34f28a7d59e06cb13f842";
const OTHER_FINGERPRINT = "b81e55d20c9f47a36e70dd1482fb3c6907ae91f45b2dc8360f7be4a1953c6d2e";
const RECOVERY_KEY = "7KQM-2XRD-9FHT-W4BN-C8PV-J3LY-5SGA-E6ZU";
const BACKUP = "/Users/demo/Library/Application Support/comail/before-server-2026-12-27";
const HOME_URL = "https://192.168.1.20:8787";

const OFF: ServerStatus = {
  state: "off", url: null, serverId: null, serverKey: null, login: null, fingerprint: null, seenFingerprint: null, hostedHere: false,
  moved: false, lastSyncAt: null, waitingChanges: 0, recoveryKeyPending: false, backupPath: null,
};
const HOST_OFF: ServerHostStatus = {
  supported: true, state: "stopped", error: null, url: null, startAtSignIn: false,
  existing: false,
  // Examples only: the real commands come from the engine once they exist.
  installCommands: [
    { method: "docker", command: "curl -fsSL https://example.com/install-docker.sh | sh" },
    { method: "direct", command: "curl -fsSL https://example.com/install-server.sh | sh" },
  ],
};
const NO_MOVE: ServerMoveProgress = {
  phase: "idle", done: 0, total: 0, canCancel: false, error: null, held: [], backupPath: null,
};

const deviceList = (): ServerDevice[] => [
  { id: "d1", name: "MacBook Pro", createdAt: Date.now() - 12 * DAY, lastSeen: Date.now(), current: true },
  { id: "d2", name: "Pixel 9 Pro Fold", createdAt: Date.now() - 9 * DAY, lastSeen: Date.now() - 4 * MINUTE, current: false },
  { id: "d3", name: "iPad", createdAt: Date.now() - 6 * DAY, lastSeen: Date.now() - 3 * DAY, current: false },
];

let status = OFF;
let host = HOST_OFF;
let move = NO_MOVE;
let devices = deviceList();
let failNextMove = false;
let failNextHost = false;
let loseNextAnswer = false;
/** A freshly installed app: no accounts here until a server brings them. */
let emptyComputer = false;
let moveTimer: ReturnType<typeof setTimeout> | undefined;
/** Queued drafts the server hasn't confirmed, and those it has. */
const sends = new Map<number, SendFrom>();
/** What became of those when this computer disconnected. */
const left = new Map<number, "server" | "unsure" | "notSent">();
/** Makes a scheduled message; the mock mailbox provides it. */
let scheduleExample: ((subject: string) => number) | undefined;

export type MockServerScenario =
  | "off" | "hostUnsupported" | "reinstalled" | "existingHere" | "hostFails" | "recovery" | "notMoved" | "moveFails" | "answerLost" | "online" | "hosted"
  | "leftServer" | "offline" | "signed_out" | "certificate_changed" | "other_server";

export const MOCK_SERVER_SCENARIOS: MockServerScenario[] = [
  "off", "hostUnsupported", "reinstalled", "existingHere", "hostFails", "recovery", "notMoved", "moveFails", "answerLost", "online", "hosted", "leftServer", "offline", "signed_out", "certificate_changed", "other_server",
];

function setStatus(patch: Partial<ServerStatus>): ServerStatus {
  status = { ...status, ...patch };
  if (status.state === "online" && status.moved) {
    for (const [id, from] of sends) if (from === "waiting") sends.set(id, "server");
  }
  emitMockEvent("server:status", { ...status });
  return { ...status };
}

function setMove(patch: Partial<ServerMoveProgress>) {
  move = { ...move, ...patch };
  emitMockEvent("server:move:progress", { ...move });
}

export function setMockServerScenario(scenario: MockServerScenario): void {
  clearTimeout(moveTimer);
  move = NO_MOVE;
  devices = deviceList();
  failNextMove = scenario === "moveFails";
  failNextHost = scenario === "hostFails";
  loseNextAnswer = scenario === "answerLost";
  emptyComputer = scenario === "reinstalled" || scenario === "existingHere";
  host = scenario === "hosted" ? { ...HOST_OFF, state: "running", url: HOME_URL, startAtSignIn: true, existing: true }
    : scenario === "existingHere" ? { ...HOST_OFF, existing: true }
    : scenario === "hostUnsupported" ? { ...HOST_OFF, supported: false, installCommands: [] } : HOST_OFF;
  const on: ServerStatus = {
    ...OFF, state: "online", url: HOME_URL, serverId: "mock-server", serverKey: "5e".repeat(32), login: "me", fingerprint: FINGERPRINT, moved: true,
    lastSyncAt: Date.now() - 20_000, backupPath: BACKUP,
  };
  const byScenario: Record<MockServerScenario, ServerStatus> = {
    off: OFF,
    hostUnsupported: OFF,
    leftServer: OFF,
    reinstalled: OFF,
    existingHere: OFF,
    hostFails: OFF,
    recovery: { ...on, moved: false, backupPath: null, recoveryKeyPending: true },
    notMoved: { ...on, moved: false, backupPath: null },
    moveFails: { ...on, moved: false, backupPath: null },
    answerLost: { ...on, moved: false, backupPath: null },
    online: on,
    hosted: { ...on, hostedHere: true, url: "http://127.0.0.1:8787", fingerprint: null },
    offline: { ...on, state: "offline", lastSyncAt: Date.now() - 47 * MINUTE, waitingChanges: 3 },
    signed_out: { ...on, state: "signed_out", lastSyncAt: Date.now() - 5 * 60 * MINUTE },
    other_server: { ...on, state: "other_server", waitingChanges: 3 },
    certificate_changed: {
      ...on, state: "certificate_changed", seenFingerprint: OTHER_FINGERPRINT,
      lastSyncAt: Date.now() - 26 * MINUTE, waitingChanges: 1,
    },
  };
  left.clear();
  setStatus(byScenario[scenario]);
  if (scenario === "leftServer") {
    for (const [subject, what] of [
      ["Agenda for Thursday", "server"], ["Offer for the spring campaign", "unsure"], ["Photos from the open day", "notSent"],
    ] as const) {
      const draftId = scheduleExample?.(subject);
      if (draftId == null) continue;
      sends.set(draftId, what === "server" ? "server" : "waiting");
      left.set(draftId, what);
    }
  }
}

export const mockComputerIsEmpty = () => emptyComputer;

/** Which side sends a queued draft; decided the first time it is asked. */
export function mockSendFrom(draftId: number): SendFrom {
  const known = sends.get(draftId);
  if (known) return known;
  const from = !status.moved || status.state === "off" ? "device" : status.state === "online" ? "server" : "waiting";
  sends.set(draftId, from);
  return from;
}

export const forgetMockSend = (draftId: number) => {
  sends.delete(draftId);
  left.delete(draftId);
};

export const mockLeft = (draftId: number) => left.get(draftId) ?? null;

const OPENS_URL = "https://open.example.org";

export const mockOpenTracking = (): OpenTrackingStatus =>
  status.state === "off" || !status.moved
    ? { available: false, address: null, reason: "no_server" }
    : { available: true, address: OPENS_URL, reason: null };

export const setMockScheduleExample = (make: (subject: string) => number) => { scheduleExample = make; };

const wait = <T>(value: T, ms = 60) => new Promise<T>((resolve) => setTimeout(() => resolve(value), ms));

function fail(code: string, message = code): never {
  throw new Error(JSON.stringify({ code, message }));
}

function check(input: string): ServerCheck {
  const target = readServerTarget(input);
  if (!target.ok) fail(target.problem === "empty" ? "bad_address" : target.problem);
  const name = new URL(target.url).hostname;
  if (name.startsWith("down")) fail("unreachable");
  if (name.startsWith("selfsigned") && !target.fingerprint) fail("untrusted_certificate");
  return {
    url: target.url,
    fingerprint: target.fingerprint,
    needsSetup: target.link === "setup" || name.startsWith("new"),
    link: target.link,
    setupCode: target.link === "setup" ? target.code : null,
  };
}

function connect(url: string, login: string, fingerprint: string | null, recoveryKeyPending = false) {
  if (status.state !== "off") {
    return setStatus({
      state: "online", url, serverId: "mock-server", serverKey: "5e".repeat(32), login, fingerprint, seenFingerprint: null, waitingChanges: 0, lastSyncAt: Date.now(),
    });
  }
  devices = deviceList();
  const moved = emptyComputer;
  if (emptyComputer) {
    devices[0].createdAt = Date.now();
    devices.push({
      id: "d0", name: devices[0].name, createdAt: Date.now() - 80 * DAY, lastSeen: Date.now() - 2 * DAY, current: false,
    });
    emptyComputer = false;
  }
  return setStatus({
    ...OFF, moved, state: "online", url, serverId: "mock-server", serverKey: "5e".repeat(32), login, fingerprint, recoveryKeyPending,
    hostedHere: host.state === "running" && isThisComputer(new URL(url).hostname),
    lastSyncAt: Date.now(),
  });
}

/** Items the preview counts, from the demo's own data where it has some. */
export interface MockServerData {
  accounts: Account[];
  drafts: number;
  scheduled: ServerMoveSend[];
  snoozed: number;
}

function preview(data: MockServerData): ServerMovePreview {
  return {
    counts: [
      { kind: "accounts", count: data.accounts.length },
      { kind: "settings", count: 64 },
      { kind: "labels", count: 9 },
      { kind: "tabs", count: 4 },
      { kind: "snippets", count: 6 },
      { kind: "rules", count: 0 },
      { kind: "drafts", count: data.drafts },
      { kind: "scheduled", count: data.scheduled.length },
      { kind: "snoozed", count: data.snoozed },
      { kind: "followUps", count: 2 },
    ],
    signInAgain: data.accounts
      .filter((a) => a.authKind === "oauth2")
      .map((a) => ({ accountId: a.id, email: a.email, provider: a.provider })),
    dueSoon: data.scheduled.filter((s) => s.sendAt < Date.now() + 10 * MINUTE).sort((a, b) => a.sendAt - b.sendAt),
    backupPath: BACKUP,
    backupBytes: 1_842_000_000,
  };
}

function runMove(scheduled: ServerMoveSend[]) {
  const total = 1284;
  const fails = failNextMove;
  failNextMove = false;
  const later = (ms: number, step: () => void) => { moveTimer = setTimeout(step, ms); };
  const upload = (done: number) => {
    if (fails && done > total * 0.6) {
      setMove({ phase: "failed", canCancel: false, error: { code: "unreachable", message: "unreachable" } });
      return;
    }
    setMove({ phase: "uploading", done: Math.min(done, total), total });
    if (done < total) later(250, () => upload(done + 97));
    else later(300, () => {
      setMove({ phase: "confirming", done: 0, total: 0 });
      later(1200, () => {
        setMove({ phase: "switching", canCancel: false });
        later(1200, () => {
          if (loseNextAnswer) {
            loseNextAnswer = false;
            // Without scheduled mail the demo would have nothing to hold.
            const held = scheduled.length > 0 ? scheduled : [
              { draftId: -1, subject: "Offer for the spring campaign", sendAt: Date.now() + 40 * MINUTE },
              { draftId: -2, subject: "Agenda for Thursday", sendAt: Date.now() + 18 * 60 * MINUTE },
            ];
            setStatus({ state: "offline" });
            setMove({ error: { code: "unreachable", message: "unreachable" }, held });
            return;
          }
          setStatus({ moved: true, backupPath: BACKUP, lastSyncAt: Date.now() });
          setMove({ phase: "done", backupPath: BACKUP });
        });
      });
    });
  };
  move = NO_MOVE;
  setMove({ phase: "pausing", canCancel: true });
  later(900, () => upload(0));
}

type ServerCommand =
  | "server_status" | "server_check" | "server_connect" | "server_connect_link" | "server_set_up"
  | "server_recovery_key" | "server_recovery_key_save" | "server_recovery_key_confirm"
  | "server_opens_check" | "server_pairing_code" | "server_devices" | "server_revoke_device"
  | "server_move_preview" | "server_move_start" | "server_move_progress" | "server_move_cancel" | "server_move_give_up"
  | "server_disconnect" | "server_host_status" | "server_host_start" | "server_host_stop";

export async function mockServer(cmd: ServerCommand, a: Record<string, unknown>, data: MockServerData): Promise<unknown> {
  switch (cmd) {
    case "server_status":
      return wait({ ...status });
    case "server_check":
      await wait(null, 500);
      return check(String(a.url));
    case "server_connect":
      await wait(null, 700);
      if (a.password === "wrong") fail("wrong_login");
      return connect(String(a.url), String(a.login), a.fingerprint as string | null);
    case "server_connect_link": {
      await wait(null, 700);
      const target = readServerTarget(String(a.link));
      if (!target.ok || target.link !== "pair") fail("bad_address");
      if (target.code === "wrong") fail("wrong_code");
      if (target.code === "other" && status.state !== "off") fail("other_server");
      if (target.code === "unproven" && status.state !== "off") fail("server_unproven");
      return connect(target.url, "me", target.fingerprint);
    }
    case "server_set_up":
      await wait(null, 900);
      if (a.setupCode === "wrong") fail("wrong_code");
      if (String(a.password).length < 10) fail("bad_password");
      return connect(String(a.url), String(a.login), a.fingerprint as string | null, true);
    case "server_recovery_key":
      return wait(status.recoveryKeyPending ? RECOVERY_KEY : null);
    case "server_recovery_key_save":
      return wait(undefined, 200);
    case "server_recovery_key_confirm":
      return wait(setStatus({ recoveryKeyPending: false }));
    case "server_opens_check":
      if (status.state !== "online") fail("unreachable");
      return wait({ address: OPENS_URL, result: "works" }, 900);
    case "server_pairing_code": {
      if (status.state !== "online") fail("unreachable");
      const server = encodeURIComponent(status.hostedHere ? HOME_URL : status.url!);
      return wait<ServerPairingCode>({
        link: `slimemail://pair?server=${server}&code=${"demo".repeat(10)}&fp=${status.fingerprint ?? FINGERPRINT}`,
        expiresAt: Date.now() + 2 * MINUTE,
      }, 300);
    }
    case "server_devices":
      if (status.state !== "online") fail("unreachable");
      return wait(devices.map((d) => ({ ...d })));
    case "server_revoke_device":
      devices = devices.filter((d) => d.id !== a.id || d.current);
      return wait(undefined, 300);
    case "server_move_preview":
      return wait(preview(data), 500);
    case "server_move_start":
      if (status.state !== "online") fail("unreachable");
      runMove(data.scheduled);
      return wait(undefined);
    case "server_move_progress":
      return wait({ ...move });
    case "server_move_cancel":
      if (!move.canCancel) fail("other", "The move can't be cancelled any more.");
      clearTimeout(moveTimer);
      setMove({ canCancel: false });
      moveTimer = setTimeout(() => setMove({ phase: "cancelled" }), 600);
      return wait(undefined);
    case "server_move_give_up":
      if (move.held.length === 0) fail("other", "There is nothing to give up.");
      await wait(null, 500);
      setStatus({ state: "online", lastSyncAt: Date.now() });
      setMove({ phase: "failed", held: [], error: { code: "gave_up", message: "gave_up" } });
      return undefined;
    case "server_disconnect":
      await wait(null, 500);
      move = NO_MOVE;
      if (status.moved) {
        for (const [id, from] of sends) {
          if (from === "server") left.set(id, "server");
          else if (from === "waiting") left.set(id, "notSent");
        }
      }
      setStatus(OFF);
      return undefined;
    case "server_host_status":
      return wait({ ...host });
    case "server_host_start": {
      const startAtSignIn = a.startAtSignIn === true;
      if (host.state === "running" && status.state !== "off" && status.state !== "signed_out") {
        host = { ...host, startAtSignIn };
        return wait({ ...host });
      }
      await wait(null, 1600);
      if (failNextHost) {
        failNextHost = false;
        host = { ...host, state: "failed", error: { code: "host_failed", message: "Port 8787 is in use." } };
        return { ...host };
      }
      const isNew = !host.existing;
      host = { ...host, state: "running", error: null, url: HOME_URL, startAtSignIn, existing: true };
      if (status.state === "off") connect("http://127.0.0.1:8787", "me", null, isNew);
      else if (status.hostedHere) setStatus({ state: "online", lastSyncAt: Date.now() });
      return { ...host };
    }
    case "server_host_stop":
      host = { ...HOST_OFF, existing: true };
      if (status.hostedHere) setStatus({ state: "offline" });
      return wait({ ...host }, 300);
  }
}
