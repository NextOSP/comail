/**
 * Turns a raw SMTP failure into what to tell the user. Servers answer with
 * codes, hostnames, timestamps and request ids; the toast should say what's
 * wrong and who can fix it, and keep the raw text for "Copy details".
 */
export type SendFailure = {
  /** What went wrong, in plain words. */
  kind: "adminDisabledSmtp" | "signInRefused" | "other";
  /** For "other": the server's reason, trimmed of codes and diagnostics. */
  reason: string;
  /** Where the provider explains the fix, when it gives one. */
  helpUrl?: string;
};

const SMTP_DISABLED_HELP = "https://aka.ms/smtp_auth_disabled";

export function describeSendFailure(error: string | null | undefined): SendFailure {
  const raw = (error ?? "").trim();
  // Microsoft 365: the organization (or this mailbox) has SMTP AUTH turned
  // off. Signing in again can't help; an admin has to turn it on.
  if (/5\.7\.139|SmtpClientAuthentication is disabled|smtp_auth_disabled/i.test(raw)) {
    return { kind: "adminDisabledSmtp", reason: "", helpUrl: SMTP_DISABLED_HELP };
  }
  const reason = cleanReason(raw);
  if (/\b535\b|5\.7\.(3|8)\b|authentication (unsuccessful|failed)|invalid credentials/i.test(raw)) {
    return { kind: "signInRefused", reason };
  }
  return { kind: "other", reason };
}

/** The server's own words without layers of prefixes, codes, links and ids. */
export function cleanReason(raw: string): string {
  let s = raw
    // Our own wrappers: "auth failed: smtp auth: permanent error (535): ".
    .replace(/^(auth failed|network error|smtp error|imap error):\s*/i, "")
    .replace(/^smtp( auth| send)?:\s*/i, "")
    .replace(/^(permanent|transient) error \(\d{3}\):\s*/i, "")
    // Enhanced status code ("5.7.139 ").
    .replace(/^\d\.\d{1,3}\.\d{1,3}\s+/, "")
    // Server diagnostics: "[HOST 2026-12-14T08:01:22Z ID]".
    .replace(/\s*\[[^\]]*\]/g, "")
    // "Visit https://… for more information."
    .replace(/\s*Visit\s+https?:\/\/\S+\s+for more information\.?/i, "")
    .replace(/\s+/g, " ")
    .trim()
    .replace(/[.,;:\s]+$/, "");
  if (s.length > 140) s = `${s.slice(0, 137).trimEnd()}…`;
  return s;
}
