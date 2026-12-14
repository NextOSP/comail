import i18n from "i18next";
import { call } from "../ipc/commands";
import { useUi } from "../stores/ui";

/**
 * The project notice: NOTIFICATION.md at the root of the repository, fetched
 * next to the update check and shown once as a notification. Write it as:
 *
 *     ---
 *     id: some-stable-id        (change it to show the notice again)
 *     until: 2027-01-31         (optional: stop showing after this day)
 *     link: https://…           (optional: a "Learn more" button)
 *     ---
 *     # Title
 *     One or two short paragraphs, for everyone.
 *     ## macOS
 *     Shown only on a Mac (also: ## Windows, ## Linux; any other
 *     ## heading goes back to everyone).
 *
 * Delete the file, or leave it empty, to show nothing.
 */
export interface Notice {
  id: string;
  title: string;
  body: string;
  link?: string;
  until?: string;
}

const SEEN_KEY = "comail.notice.seen";
const MAX_BODY = 480;

export type NoticePlatform = "macos" | "windows" | "linux";

const PLATFORM_HEADINGS: Record<string, NoticePlatform> = {
  macos: "macos",
  mac: "macos",
  windows: "windows",
  linux: "linux",
};

export function parseNotice(markdown: string, platform: NoticePlatform = currentPlatform()): Notice | null {
  let text = markdown.replace(/\r\n?/g, "\n").trim();
  const meta: Record<string, string> = {};
  const front = /^---\n([\s\S]*?)\n---\n?/.exec(text);
  if (front) {
    for (const line of front[1].split("\n")) {
      const m = /^\s*([A-Za-z_-]+)\s*:\s*(.*?)\s*$/.exec(line);
      if (m) meta[m[1].toLowerCase()] = m[2].replace(/^["']|["']$/g, "");
    }
    text = text.slice(front[0].length).trim();
  }
  let title = "";
  // Which platform the text under the current "## …" heading is for (null: everyone).
  let section: NoticePlatform | null = null;
  const paragraphs: string[] = [];
  let lines: string[] = [];
  const flush = () => {
    if (lines.length && (section === null || section === platform)) paragraphs.push(plain(lines.join(" ")));
    lines = [];
  };
  for (const raw of text.split("\n")) {
    const line = raw.trim();
    const heading = /^(#{1,6})\s+(.*)$/.exec(line);
    if (!line) {
      flush();
    } else if (heading && heading[1].length === 1 && !title) {
      flush();
      title = plain(heading[2]);
    } else if (heading) {
      flush();
      section = PLATFORM_HEADINGS[heading[2].trim().toLowerCase()] ?? null;
    } else {
      lines.push(line);
    }
  }
  flush();
  let body = paragraphs.join(" ").trim();
  if (!title && !body) return null;
  if (!title) {
    title = body;
    body = "";
  }
  if (body.length > MAX_BODY) body = `${body.slice(0, MAX_BODY - 1).trimEnd()}…`;
  const link = meta.link && /^https:\/\/\S+$/.test(meta.link) ? meta.link : undefined;
  const until = meta.until && /^\d{4}-\d{2}-\d{2}$/.test(meta.until) ? meta.until : undefined;
  return { id: meta.id || hash(markdown.trim()), title, body, link, until };
}

export function currentPlatform(): NoticePlatform {
  const ua = typeof navigator === "undefined" ? "" : navigator.userAgent;
  if (/Mac|iPhone|iPad/.test(ua)) return "macos";
  if (/Windows/.test(ua)) return "windows";
  return "linux";
}

/** Markdown emphasis, code and links read as plain text in a notification. */
function plain(s: string): string {
  return s
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/(\*\*|__|\*|_|`)(.+?)\1/g, "$2")
    .trim();
}

function hash(s: string): string {
  let h = 5381;
  for (let i = 0; i < s.length; i++) h = ((h << 5) + h + s.charCodeAt(i)) | 0;
  return `h${(h >>> 0).toString(36)}`;
}

/** Local calendar day, YYYY-MM-DD. */
function today(now: Date): string {
  const p = (n: number) => String(n).padStart(2, "0");
  return `${now.getFullYear()}-${p(now.getMonth() + 1)}-${p(now.getDate())}`;
}

/** Whether this notice should be shown now: not seen yet, and not past `until`. */
export function isNewNotice(notice: Notice, seenId: string | null, now = new Date()): boolean {
  if (notice.id === seenId) return false;
  return !notice.until || today(now) <= notice.until;
}

function seenNoticeId(): string | null {
  try {
    return localStorage.getItem(SEEN_KEY);
  } catch {
    return null;
  }
}

let checking = false;

/** Fetch the notice and, when it's new, show it once. Never throws. */
export async function checkNotice(): Promise<void> {
  if (checking) return;
  checking = true;
  try {
    const markdown = await call("fetch_notice", {});
    const notice = markdown ? parseNotice(markdown) : null;
    if (!notice || !isNewNotice(notice, seenNoticeId())) return;
    try {
      localStorage.setItem(SEEN_KEY, notice.id);
    } catch {
      /* shown again next launch; harmless */
    }
    const link = notice.link;
    useUi.getState().pushToast({
      kind: "info",
      title: notice.title,
      message: notice.body,
      actionLabel: link ? i18n.t("common:notice.learnMore") : undefined,
      onAction: link
        ? () => {
            void import("@tauri-apps/plugin-opener")
              .then(({ openUrl }) => openUrl(link))
              .catch(() => window.open(link, "_blank", "noopener"));
          }
        : undefined,
      durationMs: 60_000,
    });
  } catch {
    // offline or GitHub unreachable: try again at the next update check
  } finally {
    checking = false;
  }
}
