import type { Address } from "../ipc/types";

/**
 * Snippet placeholders (#167). A snippet's text may name the recipient or the
 * sender, filled in when it's inserted:
 *
 *   {first_name} {last_name} {full_name} {email}   the first To recipient
 *   {my_first_name} {my_last_name} {my_name} {my_email}   the From account
 *
 * Double braces ({{first_name}}) work too, and names are case-insensitive.
 * A value that isn't known (no recipient yet, or an address with no name)
 * leaves its placeholder in place, as does anything else in braces such as
 * {company}: the composer selects the first one left so it can be typed over.
 */
export interface SnippetPeople {
  to?: Address | null;
  from?: Address | null;
}

const PLACEHOLDER = /\{\{?\s*([a-z_]+)\s*\}?\}/gi;

/** Placeholders left for the user to fill in: "{word}" or "{some words}". */
export const OPEN_PLACEHOLDER = /\{\{?[^{}\n]{1,40}\}?\}/;

function splitName(a: Address | null | undefined): { first: string; last: string; full: string; email: string } {
  const full = (a?.name ?? "").replace(/\s+/g, " ").trim();
  // "Last, First" is how directories often store a name.
  const comma = /^([^,]+),\s*(.+)$/.exec(full);
  const parts = comma ? [comma[2], comma[1]] : full.split(" ");
  const first = full ? parts[0] : "";
  const last = full && parts.length > 1 ? parts[parts.length - 1] : "";
  return { first, last, full: comma ? `${comma[2]} ${comma[1]}` : full, email: a?.email ?? "" };
}

export function fillSnippet(text: string, people: SnippetPeople): string {
  const to = splitName(people.to);
  const me = splitName(people.from);
  const values: Record<string, string> = {
    first_name: to.first,
    firstname: to.first,
    last_name: to.last,
    lastname: to.last,
    full_name: to.full,
    name: to.full,
    email: to.email,
    my_first_name: me.first,
    my_last_name: me.last,
    my_name: me.full,
    my_full_name: me.full,
    my_email: me.email,
  };
  return text.replace(PLACEHOLDER, (whole, key: string) => {
    const value = values[key.toLowerCase()];
    return value ? value : whole;
  });
}
