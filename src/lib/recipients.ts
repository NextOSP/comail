import type { Address } from "../ipc/types";
import { isValidEmail } from "./format";

export type RecipientSlot = "to" | "cc" | "bcc";

export type RecipientLists = Record<RecipientSlot, Address[]>;

const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

export function resolveRecipient(
  input: string,
  suggestions: Address[],
  cursor: number | null,
  acceptFirst: boolean,
): Address | null {
  const email = input.trim().replace(/,$/, "");
  if (!email) return null;
  if (cursor != null && suggestions[cursor]) return suggestions[cursor];
  if (isValidEmail(email)) {
    return suggestions.find((contact) => same(contact.email, email)) ?? { name: null, email };
  }
  return acceptFirst ? suggestions[0] ?? null : null;
}

/**
 * Move one recipient to another field, appended at the end. If the target
 * already has that address (any case), the entry there is kept and the source
 * copy is dropped. Returns null when there is nothing to move.
 */
export function moveRecipient(
  lists: RecipientLists,
  email: string,
  from: RecipientSlot,
  to: RecipientSlot,
): Partial<RecipientLists> | null {
  if (from === to) return null;
  const moved = lists[from].find((a) => same(a.email, email));
  if (!moved) return null;
  return {
    [from]: lists[from].filter((a) => !same(a.email, email)),
    [to]: lists[to].some((a) => same(a.email, email)) ? lists[to] : [...lists[to], moved],
  };
}
