import i18n from "../i18n";
import { call } from "../ipc/commands";
import type { Address, MessageDetail } from "../ipc/types";
import { useUi } from "../stores/ui";
import { addressName, longTime } from "./format";
import { sanitizeSignatureHtml } from "./signatures";
import { htmlToText, textToHtml } from "./richtext";

/** A preview can be shown while mail is downloading, but must never become
 * the original body in a new forward. An unknown Reply-To requires the header. */
export async function prepareComposeSource(message: MessageDetail, forward: boolean): Promise<MessageDetail> {
  const complete = forward
    ? message.bodyState === "cached" && !/\bsrc\s*=\s*["']cid:/i.test(message.htmlBody ?? "")
    : message.isOutgoing || message.replyTo != null;
  if (complete) return message;
  const ui = useUi.getState();
  const loading = ui.pushToast({ kind: "info", message: i18n.t("thread:loadingMessage") });
  try {
    return await call("prepare_compose_source", { messageId: message.id, forward });
  } finally {
    ui.dismissToast(loading);
  }
}

export function replyRecipients(message: MessageDetail, all: boolean, own: Set<string>) {
  const destinations = message.replyTo?.length ? message.replyTo : [message.from];
  const primary = message.isOutgoing ? message.to : destinations;
  const explicitReplyTo = !message.isOutgoing && !!message.replyTo?.length;
  const seen = explicitReplyTo ? new Set<string>() : new Set(own);
  const unique = (addresses: Address[]) => addresses.filter((a) => {
    const email = a.email.trim().toLowerCase();
    if (!email || seen.has(email)) return false;
    seen.add(email);
    return true;
  });
  const to = unique(primary);
  for (const email of own) seen.add(email);
  if (all) to.push(...unique(message.to));
  return { to, cc: all ? unique(message.cc) : [] };
}

function forwardHeader(m: MessageDetail) {
  return [
    i18n.t("compose:forwardedMessage"),
    i18n.t("compose:forwardFrom", { name: addressName(m.from), email: m.from.email }),
    i18n.t("compose:forwardDate", { date: longTime(m.date) }),
    i18n.t("compose:forwardSubject", { subject: m.subject }),
    i18n.t("compose:forwardTo", { recipients: m.to.map((a) => a.email).join(", ") }),
  ].join("\n");
}

export function forwardBlock(m: MessageDetail) {
  const body = m.textBody?.trim() ? m.textBody : htmlToText(m.htmlBody ?? "");
  return `${forwardHeader(m)}\n\n${body}`;
}

export function forwardHtml(m: MessageDetail) {
  // HTML has been sanitized by the MIME reader. The send path turns the
  // downloaded inline image data back into MIME parts with fresh Content-IDs.
  // A saved forward may later open in the editable desktop document. Only
  // embedded image bytes belong there. Linked images can be tracking pixels.
  const body = m.htmlBody ? sanitizeSignatureHtml(m.htmlBody).replace(/<img\b[^>]*>/gi, (img) => {
    if (/\ssrc="data:image\//i.test(img)) return img;
    return img.match(/\salt="([^"]*)"/i)?.[1] ?? "";
  }) : textToHtml(m.textBody ?? "");
  return `<div>${textToHtml(forwardHeader(m))}</div><blockquote>${body}</blockquote>`;
}
