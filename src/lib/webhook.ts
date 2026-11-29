// The `webhook` rule action as the editor sees it. These checks mirror
// comail-core's webhook.rs, which has the final say when a rule runs.

const MAX_URL_LENGTH = 2048;
const MAX_TOKEN_LENGTH = 4096;

function parse(value: string): URL | null {
  const raw = value.trim();
  if (raw === "" || raw.length > MAX_URL_LENGTH) return null;
  try {
    const url = new URL(raw);
    const web = url.protocol === "http:" || url.protocol === "https:";
    return web && url.hostname !== "" ? url : null;
  } catch {
    return null;
  }
}

/** An absolute http(s) URL with a host: what a webhook action may post to. */
export function isWebhookUrl(value: string): boolean {
  return parse(value) !== null;
}

/** The host a webhook posts to, for rule summaries. The full URL is often a
 *  secret (many services put a key in the path), so it is never shown. */
export function webhookHost(value: string): string {
  return parse(value)?.host ?? "";
}

/** A bearer token that can be sent as a header value: visible ASCII only. */
export function isWebhookToken(value: string): boolean {
  return value.length <= MAX_TOKEN_LENGTH && /^[\x21-\x7e]+$/.test(value);
}
