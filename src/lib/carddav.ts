// Helpers for the CardDAV (contacts) settings. `sameServer` mirrors
// carddav::same_server in comail-core, which re-checks the match before a
// calendar password is reused.

import type { CalendarLogin } from "../ipc/types";

function davUrl(input: string): URL | null {
  const trimmed = input.trim();
  if (!trimmed) return null;
  try {
    const url = new URL(trimmed.includes("://") ? trimmed : `https://${trimmed}`);
    if (!["http:", "https:"].includes(url.protocol) || !url.hostname || url.username || url.password) {
      return null;
    }
    return url;
  } catch {
    return null;
  }
}

export function hostOf(url: string): string | null {
  return davUrl(url)?.hostname ?? null;
}

function provider(host: string): "fastmail" | "icloud" | null {
  if (host === "caldav.fastmail.com" || host === "carddav.fastmail.com") return "fastmail";
  if (/^(?:p[0-9]+-)?(?:caldav|contacts)\.icloud\.com$/.test(host)) return "icloud";
  return null;
}

export function sameServer(target: string, configured: string): boolean {
  const a = davUrl(target);
  const b = davUrl(configured);
  if (!a || !b) return false;
  if (a.origin === b.origin) return true;
  if (a.protocol !== "https:" || b.protocol !== "https:" || a.port || b.port) return false;
  const known = provider(b.hostname);
  return known !== null && provider(a.hostname) === known;
}

/** The calendar login a CardDAV connection to `url` could reuse, preferring
 *  the one configured on the same mail account. */
export function reusableLogin(
  url: string,
  logins: CalendarLogin[],
  accountId: number,
): CalendarLogin | null {
  const matching = logins.filter((login) => sameServer(url, login.origin));
  return matching.find((l) => l.accountId === accountId) ?? matching[0] ?? null;
}
