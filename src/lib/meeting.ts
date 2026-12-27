import type { MeetingProvider } from "../ipc/types";
import { dateLocale } from "./dateLocale";
import { escapeHtml } from "./richtext";

const host = (url: string) => {
  try {
    return new URL(url).hostname.toLowerCase();
  } catch {
    return "";
  }
};

export function isTeamsLink(url: string | null | undefined): boolean {
  return /^(.+\.)?teams\.(microsoft|live|microsoft\.us)(\.com)?$/.test(host(url ?? ""));
}

/** The meeting service a natural-language text asks for; "any" when it only
 *  asks for an online meeting. */
export function meetingAsked(text: string): MeetingProvider | "any" | null {
  const s = text.toLowerCase();
  if (/\bzoom\b/.test(s)) return "zoom";
  if (/\bteams\b|\bteam meeting\b/.test(s)) return "teams";
  if (/\b(webex|google meet)\b/.test(s)) return null;
  if (/\b(video call|virtual meeting|online meeting)\b/.test(s)) return "any";
  return s.includes("online") && /meeting|call/.test(s) ? "any" : null;
}

/** The next half hour that leaves a few minutes to get ready. */
export function nextMeetingStart(now = Date.now()): number {
  const half = 30 * 60_000;
  return Math.ceil((now + 5 * 60_000) / half) * half;
}

/** What the composer puts in the email: title, time and link. */
export function meetingBlock(
  meeting: { title: string; startsAt: number; endsAt: number; joinUrl: string },
  joinLabel: string,
): string {
  // formatRange is newer than the ES2020 types this project builds against.
  const format = new Intl.DateTimeFormat(dateLocale(), {
    weekday: "short", month: "short", day: "numeric", year: "numeric",
    hour: "2-digit", minute: "2-digit", timeZoneName: "short",
  }) as Intl.DateTimeFormat & { formatRange(start: number, end: number): string };
  const when = format.formatRange(meeting.startsAt, meeting.endsAt);
  return (
    `<p><strong>${escapeHtml(meeting.title)}</strong><br>${escapeHtml(when)}</p>` +
    `<p><a href="${escapeHtml(meeting.joinUrl)}">${escapeHtml(joinLabel)}</a></p>`
  );
}
