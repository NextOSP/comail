// Turns errors thrown across the Tauri IPC boundary into localized, human-readable
// text. Backend commands reject with a JSON string `{"code","message"}` (see
// src-tauri/src/commands.rs); anything else (plain strings, JS errors) is passed
// through as-is.

import i18n from "../i18n";

export interface BackendError {
  /** stable snake_case token from CoreError::code(), or "unknown". */
  code: string;
  /** the original English detail message from the backend. */
  message: string;
  /** Optional catalog key for an actionable cause within this category. */
  messageKey?: string;
}

/** Extract a structured code + message from any thrown value. */
export function parseError(err: unknown): BackendError {
  const raw =
    err instanceof Error ? err.message : typeof err === "string" ? err : String(err);
  try {
    const parsed = JSON.parse(raw) as unknown;
    if (
      parsed &&
      typeof parsed === "object" &&
      typeof (parsed as { code?: unknown }).code === "string"
    ) {
      const p = parsed as { code: string; message?: unknown; messageKey?: unknown };
      return {
        code: p.code,
        message: typeof p.message === "string" ? p.message : raw,
        ...(typeof p.messageKey === "string" && { messageKey: p.messageKey }),
      };
    }
  } catch {
    // not a structured backend error - fall through
  }
  return { code: "unknown", message: raw };
}

/**
 * Localized message for any error. Maps a known backend code to an `errors:`
 * catalog string, falling back to the raw backend detail when the code is
 * unmapped so nothing is lost.
 */
export function errorMessage(err: unknown): string {
  const { code, message, messageKey } = parseError(err);
  if (messageKey && i18n.exists(`errors:${messageKey}`)) return i18n.t(`errors:${messageKey}`);
  if (isAiKeyRejected(err)) return i18n.t("errors:ai_key_rejected");
  const localized = i18n.t(`errors:${code}`, { defaultValue: message });
  // CalDAV/CardDAV failures are opaque without the server's own reason (an
  // HTTP status, "no calendars found", a redirect target). The generic label
  // alone leaves the user stuck, so append the backend detail when it carries
  // more than the label already says.
  if (code === "caldav" || code === "carddav") {
    const detail = message.replace(/^ca(?:l|rd)dav error:\s*/i, "").trim();
    if (detail && detail !== localized) return `${localized}: ${detail}`;
  }
  // Which sign-in failed and why: "Authentication failed" alone helps nobody.
  if (code === "auth") {
    const detail = message.replace(/^auth failed:\s*/i, "").trim();
    if (detail && detail !== localized) return truncate(`${localized}: ${detail}`);
  }
  // "other"/"unknown" are the catch-all buckets: every AI failure (unparseable
  // model output, "ai api error 429", "couldn't reach AI endpoint", a timeout)
  // lands here, and the generic "Something went wrong" label hides the one
  // thing that would tell the user what to fix. Show the backend's own reason
  // instead, trimmed so an echoed payload can't overflow the toast.
  if (code === "other" || code === "unknown") {
    const detail = message.trim();
    if (detail && detail !== localized) return truncate(detail);
  }
  return localized;
}

/** The AI endpoint refused the saved API key (HTTP 401/403): a settings fix,
 *  not a retry. */
export function isAiKeyRejected(err: unknown): boolean {
  return /ai api error 40[13]\b/i.test(parseError(err).message);
}

/** Cap an error detail so a long backend blob stays a readable one-line toast. */
function truncate(text: string, max = 200): string {
  const flat = text.replace(/\s+/g, " ").trim();
  return flat.length > max ? `${flat.slice(0, max - 1)}…` : flat;
}
