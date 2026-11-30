// The `webhook` rule action as the editor sees it. These checks mirror
// comail-core's webhook.rs, which has the final say when a rule runs.

const MAX_URL_LENGTH = 2048;
const MAX_TOKEN_LENGTH = 4096;

/** `localhost`, 127.0.0.0/8 or ::1. URL has already normalized the host. */
function isLoopback(url: URL): boolean {
  const host = url.hostname;
  return (
    host === "localhost" || host === "[::1]" || /^127\.\d+\.\d+\.\d+$/.test(host)
  );
}

function parse(value: string): URL | null {
  const raw = value.trim();
  if (raw === "" || raw.length > MAX_URL_LENGTH) return null;
  try {
    const url = new URL(raw);
    if (url.hostname === "") return null;
    // Plain http only to this computer: anywhere else the mail and the token
    // would cross the network unencrypted.
    if (url.protocol === "https:") return url;
    return url.protocol === "http:" && isLoopback(url) ? url : null;
  } catch {
    return null;
  }
}

/** An absolute https URL, or http to this computer: what a webhook action may
 *  post to. */
export function isWebhookUrl(value: string): boolean {
  return parse(value) !== null;
}

/** The host a webhook posts to, for rule summaries. The full URL is often a
 *  secret (many services put a key in the path), so it is never shown. */
export function webhookHost(value: string): string {
  return parse(value)?.host ?? "";
}

/** The origin (scheme, host and port) a webhook posts to, or "" when it is
 *  not a valid target. A stored token belongs to this origin. */
export function webhookOrigin(value: string): string {
  return parse(value)?.origin ?? "";
}

/** A bearer token that can be sent as a header value: visible ASCII only. */
export function isWebhookToken(value: string): boolean {
  return value.length <= MAX_TOKEN_LENGTH && /^[\x21-\x7e]+$/.test(value);
}
