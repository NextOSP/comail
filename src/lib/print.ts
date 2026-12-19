import { displaySubject } from "./subject";
import i18n from "../i18n";
import { call } from "../ipc/commands";
import { MOCK_MODE } from "../ipc/mock";
import type { Address, MessageDetail } from "../ipc/types";
import { dateLocale } from "./dateLocale";

/**
 * Print a conversation, or one message of it (#203). The system print dialog
 * also saves a PDF: "PDF › Save as PDF" on macOS, "Microsoft Print to PDF" on
 * Windows, "Print to File" on Linux.
 *
 * The page to print is built off screen in `.co-print-root`, which the print
 * stylesheet shows in place of the app. Each body goes in its own shadow root,
 * so an email's styles can't restyle the headers or the next message. Bodies
 * are already sanitized in Rust; remote images print only when the user loads
 * remote images, so printing never pings a tracker they've blocked.
 */
export async function printThread(
  threadId: number,
  opts: { messageId?: number; loadRemoteImages?: boolean } = {},
): Promise<void> {
  const detail = await call("get_thread", { threadId });
  const messages = detail.messages.filter(
    (m) => !m.isDraft && (opts.messageId == null || m.id === opts.messageId),
  );
  if (messages.length === 0) return;
  const root = buildPrintRoot(messages, opts.loadRemoteImages === true);
  document.querySelector(".co-print-root")?.remove();
  document.body.appendChild(root);
  await imagesSettled(root);
  if (MOCK_MODE) {
    window.print();
  } else {
    // WKWebView ignores window.print(): the native webview prints instead.
    // Its dialog may still be open after this returns, so the print page is
    // left in place (hidden on screen) and replaced by the next print.
    await call("print_page", {});
  }
}

function buildPrintRoot(messages: MessageDetail[], loadRemoteImages: boolean): HTMLElement {
  const root = document.createElement("div");
  root.className = "co-print-root";
  const title = document.createElement("h1");
  title.className = "co-print-subject";
  title.textContent = displaySubject(messages[0]?.subject) || i18n.t("inbox:pane.noSubject");
  root.appendChild(title);
  for (const m of messages) root.appendChild(printMessage(m, loadRemoteImages));
  return root;
}

function printMessage(m: MessageDetail, loadRemoteImages: boolean): HTMLElement {
  const section = document.createElement("section");
  section.className = "co-print-message";
  const head = document.createElement("dl");
  head.className = "co-print-head";
  const row = (label: string, value: string) => {
    if (!value) return;
    const dt = document.createElement("dt");
    dt.textContent = label;
    const dd = document.createElement("dd");
    dd.textContent = value;
    head.append(dt, dd);
  };
  row(i18n.t("common:print.from"), formatAddresses([m.from]));
  row(i18n.t("common:print.to"), formatAddresses(m.to));
  row(i18n.t("common:print.cc"), formatAddresses(m.cc));
  row(
    i18n.t("common:print.date"),
    new Date(m.date).toLocaleString(dateLocale(), { dateStyle: "full", timeStyle: "short" }),
  );
  section.appendChild(head);

  const attachments = m.attachments.filter((a) => a.filename && !a.isInline);
  if (attachments.length > 0) {
    row(i18n.t("common:print.attachments"), attachments.map((a) => a.filename).join(", "));
  }

  const host = document.createElement("div");
  host.className = "co-print-body";
  const shadow = host.attachShadow({ mode: "open" });
  const style = document.createElement("style");
  style.textContent = `:host { display: block; color: #111; font: 13px/1.5 ui-sans-serif, system-ui, -apple-system, "Segoe UI", Roboto, sans-serif; overflow-wrap: break-word; }
img, table { max-width: 100% !important; height: auto; }
pre { white-space: pre-wrap; font: inherit; margin: 0; }
blockquote { margin: 0 0 0 0.8em; padding-left: 0.8em; border-left: 2px solid #ccc; color: #444; }${
    // Outlook spaces lines with empty paragraphs, not margins (#222).
    m.htmlBody && /data-comail-outlook|\bmso-[a-z-]+\s*:/i.test(m.htmlBody) ? "\np { margin: 0; }" : ""
  }`;
  shadow.appendChild(style);
  shadow.appendChild(bodyNode(m, loadRemoteImages));
  section.appendChild(host);
  return section;
}

export function formatAddresses(list: Address[]): string {
  return list
    .filter((a) => a.email || a.name)
    .map((a) => (a.name && a.name !== a.email ? `${a.name} <${a.email}>` : a.email))
    .join(", ");
}

/** A message's body as nodes for the print page. HTML is parsed into an inert
 *  document first, so nothing in it loads before remote media is removed. */
export function bodyNode(m: Pick<MessageDetail, "htmlBody" | "textBody" | "snippet">, loadRemoteImages: boolean): Node {
  if (m.htmlBody) {
    const doc = new DOMParser().parseFromString(m.htmlBody, "text/html");
    doc.querySelectorAll("script, iframe, object, embed, link, meta, base").forEach((el) => el.remove());
    if (!loadRemoteImages) stripRemoteMedia(doc);
    const frag = document.createDocumentFragment();
    for (const child of Array.from(doc.body.childNodes)) frag.appendChild(document.importNode(child, true));
    return frag;
  }
  const pre = document.createElement("pre");
  pre.textContent = m.textBody ?? m.snippet ?? "";
  return pre;
}

const REMOTE = /^\s*(https?:)?\/\//i;

function stripRemoteMedia(doc: Document) {
  doc.querySelectorAll("img, source, image, video, audio").forEach((el) => {
    const src = el.getAttribute("src") ?? el.getAttribute("href") ?? "";
    const srcset = el.getAttribute("srcset") ?? "";
    if (REMOTE.test(src) || /https?:/i.test(srcset)) el.remove();
  });
  doc.querySelectorAll<HTMLElement>("[background]").forEach((el) => {
    if (REMOTE.test(el.getAttribute("background") ?? "")) el.removeAttribute("background");
  });
  doc.querySelectorAll<HTMLElement>("[style]").forEach((el) => {
    const css = el.getAttribute("style") ?? "";
    if (/url\(\s*["']?\s*(https?:)?\/\//i.test(css)) {
      el.setAttribute("style", css.replace(/url\(\s*["']?\s*(https?:)?\/\/[^)]*\)/gi, "none"));
    }
  });
}

/** Wait for pictures still loading (at most 3 s), so they make it onto paper. */
function imagesSettled(root: HTMLElement): Promise<void> {
  const images: HTMLImageElement[] = [];
  root.querySelectorAll(".co-print-body").forEach((host) => {
    host.shadowRoot?.querySelectorAll("img").forEach((img) => images.push(img));
  });
  const pending = images.filter((img) => !img.complete);
  if (pending.length === 0) return Promise.resolve();
  const loaded = Promise.all(
    pending.map((img) => new Promise<void>((done) => {
      img.addEventListener("load", () => done(), { once: true });
      img.addEventListener("error", () => done(), { once: true });
    })),
  ).then(() => undefined);
  return Promise.race([loaded, new Promise<void>((done) => window.setTimeout(done, 3000))]);
}
