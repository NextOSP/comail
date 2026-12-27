// Rules for the "Your server" screens that don't need React: reading what the
// person typed, and turning the engine's status into what to show.

import { parseError } from "../ipc/errors";
import type { MessageDetail, SendFrom, ServerConnectionState, ServerDevice, ServerMovePhase, ServerMoveProgress, ServerStatus, ThreadSummary } from "../ipc/types";

export type AddressProblem = "empty" | "bad_address" | "insecure_address" | "protocol_unsupported";

export type ServerTarget =
  | { ok: true; url: string; link: "pair" | "setup" | null; fingerprint: string | null; code: string | null }
  | { ok: false; problem: AddressProblem };

/** This computer itself: the one place plain http is fine, because nothing
 *  leaves the machine. */
export function isThisComputer(hostname: string): boolean {
  const host = hostname.toLowerCase().replace(/^\[|\]$/g, "");
  return host === "localhost" || host === "::1" || /^127\.\d+\.\d+\.\d+$/.test(host);
}

/** The origin of a server address. https is assumed when no scheme is typed. */
function readOrigin(text: string): { url: string } | AddressProblem {
  const local = /^(localhost|127\.|\[::1\])/i.test(text);
  const withScheme = /^[a-z][a-z\d+.-]*:\/\//i.test(text) ? text : `${local ? "http" : "https"}://${text}`;
  let url: URL;
  try {
    url = new URL(withScheme);
  } catch {
    return "bad_address";
  }
  if (!url.hostname || url.username || url.password || /\s/.test(text)) return "bad_address";
  if (url.protocol === "http:") return isThisComputer(url.hostname) ? { url: url.origin } : "insecure_address";
  return url.protocol === "https:" ? { url: url.origin } : "bad_address";
}

/** What the person typed or pasted: an address, or a `slimemail://` link. */
export function readServerTarget(input: string): ServerTarget {
  const text = input.trim();
  if (!text) return { ok: false, problem: "empty" };
  const link = /^slimemail:\/\/(pair|setup)\/?\?(.*)$/i.exec(text);
  if (!link) {
    if (/^slimemail:/i.test(text)) return { ok: false, problem: "bad_address" };
    const origin = readOrigin(text);
    return typeof origin === "string"
      ? { ok: false, problem: origin }
      : { ok: true, url: origin.url, link: null, fingerprint: null, code: null };
  }
  const params = new URLSearchParams(link[2]);
  const origin = readOrigin(params.get("server") ?? "");
  if (typeof origin === "string") return { ok: false, problem: origin };
  // A later form of the link may mean something we'd get wrong.
  if (Number(params.get("v") ?? "1") > 1) return { ok: false, problem: "protocol_unsupported" };
  const code = params.get("code");
  const fingerprint = params.get("fp");
  // A damaged fingerprint must stop here, not turn into "no fingerprint".
  if (!code || (fingerprint != null && !/^[\da-f]{64}$/i.test(fingerprint))) {
    return { ok: false, problem: "bad_address" };
  }
  return {
    ok: true,
    url: origin.url,
    link: link[1].toLowerCase() as "pair" | "setup",
    fingerprint: fingerprint?.toLowerCase() ?? null,
    code,
  };
}

/** "A1B2 C3D4 …", so two fingerprints can be compared by eye. */
export function formatFingerprint(hex: string): string {
  return (hex.toUpperCase().match(/.{1,4}/g) ?? []).join(" ");
}

/** Codes with their own text under `server:errors`. */
const KNOWN_ERRORS = new Set([
  "insecure_address", "bad_address", "unreachable", "untrusted_certificate", "certificate_changed",
  "wrong_login", "bad_login", "bad_password", "too_many_attempts", "wrong_code", "already_set_up",
  "device_limit", "storage_full", "protocol_unsupported", "busy", "internal", "signed_out", "host_failed",
  "other_server", "server_unproven", "server_too_old",
]);

/** Catalog key for an error, or null to show the engine's own message. */
export function serverErrorKey(code: string): string | null {
  return KNOWN_ERRORS.has(code) ? `server:errors.${code}` : null;
}

export const thrownErrorKey = (err: unknown) => serverErrorKey(parseError(err).code);

/** The one thing to do next after connecting; the key comes first, because
 *  the move is what makes the server's copy matter. */
export function nextStep(status: ServerStatus): "recovery" | "move" | null {
  if (status.state === "off" || serverStopped(status.state) || status.state === "signed_out") return null;
  if (status.recoveryKeyPending) return "recovery";
  return status.moved ? null : "move";
}

/** Slim Email refuses to talk to whatever answers at the saved address. */
export const serverStopped = (state: ServerConnectionState) =>
  state === "certificate_changed" || state === "other_server";

/** Errors that only a new link from the server solves. */
export const needsNewLink = (code: string) =>
  code === "untrusted_certificate" || code === "certificate_changed" || code === "wrong_code";

/** How to print a link on the machine that runs the server. */
export const LINK_COMMANDS = {
  compose: "docker compose exec slim-email slim-email-server link",
  docker: "docker exec slim-email slim-email-server link",
  direct: "slim-email-server link",
} as const;

/** Earlier installs of this computer: same name, and not seen since this one
 *  signed in. Only a guess, so the person decides. */
export function oldCopies(devices: ServerDevice[]): ServerDevice[] {
  const own = devices.find((d) => d.current);
  return own ? devices.filter((d) => !d.current && d.name === own.name && d.lastSeen <= own.createdAt) : [];
}

export const MOVE_STEPS = ["pausing", "uploading", "confirming", "switching"] as const;
export type MoveStep = (typeof MOVE_STEPS)[number];

export function moveStepState(phase: ServerMovePhase, step: MoveStep): "done" | "current" | "todo" {
  if (phase === "done") return "done";
  const at = MOVE_STEPS.indexOf(phase as MoveStep);
  const own = MOVE_STEPS.indexOf(step);
  return at < 0 || own > at ? "todo" : own === at ? "current" : "done";
}

export const moveRunning = (progress: Pick<ServerMoveProgress, "phase"> | null | undefined) =>
  progress != null && (MOVE_STEPS as readonly string[]).includes(progress.phase);

/** The server got the final confirmation or it didn't: until it answers,
 *  neither side sends what is on hold. */
export const moveOnHold = (progress: ServerMoveProgress | null | undefined) =>
  progress?.phase === "switching" && progress.error != null;

/** Which side a new scheduled send would leave from, and what has to stay on. */
export type SendLaterSide = "device" | "server" | "serverHere" | "waiting";

export function sendLaterSide(status: ServerStatus | undefined): SendLaterSide {
  if (!status || status.state === "off" || !status.moved) return "device";
  if (status.state !== "online") return "waiting";
  return status.hostedHere ? "serverHere" : "server";
}

/** What a queued message's badge says. "waiting" is shown even past its time:
 *  the server sends it as soon as it has it. */
export function scheduledBadge(
  sendFrom: SendFrom | null | undefined,
  sendAt: number | null | undefined,
  now: number,
): "scheduled" | "scheduledServer" | "waiting" | "waitingLate" | null {
  if (sendAt == null) return null;
  if (sendFrom === "waiting") return sendAt <= now ? "waitingLate" : "waiting";
  if (sendAt <= now + 60_000) return null;
  return sendFrom === "server" ? "scheduledServer" : "scheduled";
}

/** Whether a server this computer left still sends a draft: "yes" when it had
 *  accepted it, "maybe" when its answer was lost. Here such a draft can't be
 *  edited or cancelled, only copied after a warning. */
export function serverStillSends(
  message: Pick<MessageDetail, "isDraft" | "sendFrom" | "sendState">,
  server: ServerConnectionState | undefined,
): "yes" | "maybe" | null {
  if (!message.isDraft) return null;
  if (message.sendState === "may_still_send") return "maybe";
  return message.sendFrom === "server" && (message.sendState === "unconfirmed" || server === "off") ? "yes" : null;
}

/** What a list row says about the message queued in its thread. */
export function rowSendBadge(thread: Pick<ThreadSummary, "sendFrom" | "sendState">) {
  if (thread.sendState === "not_sent") return { key: "server:notSent.badge", tone: "danger" } as const;
  if (thread.sendState === "may_still_send") return { key: "server:maySend.badge", tone: "warning" } as const;
  if (thread.sendFrom === "waiting") return { key: "server:badge.rowWaiting", tone: "warning" } as const;
  if (thread.sendFrom === "server") return { key: "server:badge.rowServer", tone: "neutral" } as const;
  return null;
}

/** Whole seconds a one-time code still works, never negative. */
export const secondsLeft = (expiresAt: number, now: number) => Math.max(0, Math.ceil((expiresAt - now) / 1000));

export const clockText = (seconds: number) => `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;

/** Short breaks are normal: a laptop wakes up, a router restarts. */
const AWAY_MS = 15 * 60_000;

/** What to say above the mail list about this device's own server, if anything. */
export function serverTrouble(status: ServerStatus | undefined, now: number) {
  if (!status) return null;
  if (status.state === "signed_out" || status.state === "certificate_changed" || status.state === "other_server") return status.state;
  return status.state === "offline" && now - (status.lastSyncAt ?? 0) > AWAY_MS ? "offline" as const : null;
}
