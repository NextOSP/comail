// Executes the structured intent the AI parsed from a natural-language
// palette query. Event creation opens the prefilled modal (user confirms
// before anything is sent); nothing here performs irreversible actions.

import i18n from "../i18n";
import { call } from "../ipc/commands";
import { errorMessage } from "../ipc/errors";
import type { AiIntent, View } from "../ipc/types";
import { useUi } from "../stores/ui";

const VIEWS: View[] = [
  "inbox",
  "starred",
  "snoozed",
  "sent",
  "drafts",
  "done",
  "trash",
  "spam",
  "all",
];

// A query that opens with an action verb reads like an instruction to carry out
// ("make a meeting for …", "reply to Sam", "tạo cuộc họp …"), so the AI action
// should be the default rather than a literal mail search. Plain terms
// ("invoice", "from:john", "quarterly report") keep search as the default.
// `(?=\s)`, not `\b`: `\b` is ASCII-only and splits Vietnamese words.
const INSTRUCTION_RE =
  /^(make|create|schedule|set ?up|add|new|draft|write|compose|reply|respond|send|forward|email|mail|summar(?:ize|ise)|remind|book|invite|cancel|snooze|translate|generate|plan|organi[sz]e|tell|ask|give me|meet|call|tạo|lên lịch|đặt lịch|hẹn|họp|soạn|viết|gửi|trả lời|chuyển tiếp|nhắc|mời|dịch|tóm tắt)(?=\s)/i;

export function looksLikeInstruction(q: string): boolean {
  const text = q.trim();
  return /\s/.test(text) && INSTRUCTION_RE.test(text);
}

/** What an instruction most likely asks for, before the AI has read it, so
 *  the palette row can say "Create event" while the parse is in flight. */
export type IntentGuess = "event" | "email" | "other";
const EVENT_RE =
  /\b(meeting|meet|event|schedule|appointment|call|lunch|dinner|coffee|sync|standup|interview|calendar)\b|họp|lịch|hẹn|cuộc gọi/i;
const EMAIL_RE = /\b(email|e-mail|mail|draft|write|compose|reply|respond|send|forward)\b|thư|soạn|viết|gửi|trả lời/i;

export function guessIntent(q: string): IntentGuess {
  if (EVENT_RE.test(q)) return "event";
  if (EMAIL_RE.test(q)) return "email";
  return "other";
}

/** The kind of row an intent (parsed or guessed) should show. */
export function intentRowKind(intent: AiIntent | undefined, q: string): IntentGuess {
  if (!intent) return guessIntent(q);
  if (intent.kind === "create_event") return "event";
  if (intent.kind === "compose") return "email";
  return "other";
}

/** What the AI understood, for the palette row: a title (the event or
 *  subject, e.g. "Meeting with Hoang") and a detail line (e.g. "Tomorrow,
 *  8:00 PM · Office"). Either may be null. */
export function describeIntent(
  intent: AiIntent,
  now = new Date(),
): { title: string | null; detail: string | null } {
  const lang = i18n.language || undefined;
  if (intent.kind === "create_event") {
    const parts: string[] = [];
    if (intent.startsAt != null) parts.push(whenLabel(intent.startsAt, intent.allDay === true, now, lang));
    if (intent.location) parts.push(intent.location);
    return { title: intent.summary || null, detail: parts.length ? parts.join(" · ") : null };
  }
  if (intent.kind === "compose") {
    const to = intent.to?.length ? i18n.t("common:focus.intentTo", { to: intent.to.join(", ") }) : null;
    return { title: intent.subject || null, detail: to };
  }
  if (intent.kind === "search" && intent.query) {
    return { title: null, detail: i18n.t("common:focus.intentSearch", { query: intent.query }) };
  }
  if (intent.kind === "none") return { title: null, detail: i18n.t("common:focus.intentUnclear") };
  return { title: null, detail: null };
}

/** "Today, 8:00 PM" / "Tomorrow, 8:00 PM" / "Mon, Dec 8, 8:00 PM", localized. */
function whenLabel(at: number, allDay: boolean, now: Date, lang: string | undefined): string {
  const day = new Date(at);
  const startOf = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const diff = Math.round((startOf(day) - startOf(now)) / 86_400_000);
  const time = allDay ? "" : new Intl.DateTimeFormat(lang, { hour: "numeric", minute: "2-digit" }).format(day);
  let date: string;
  if (diff >= -1 && diff <= 1) {
    const rel = new Intl.RelativeTimeFormat(lang, { numeric: "auto" }).format(diff, "day");
    date = rel.charAt(0).toLocaleUpperCase(lang) + rel.slice(1);
  } else {
    date = new Intl.DateTimeFormat(lang, { weekday: "short", month: "short", day: "numeric" }).format(day);
  }
  return time ? `${date}, ${time}` : date;
}

/** Ask the AI what a palette query means, without acting on it. */
export function parseAiCommand(query: string): Promise<AiIntent> {
  return call("ai_command", { query });
}

/** Parse a palette query with the AI, then carry it out. */
export async function runAiCommand(query: string): Promise<void> {
  let intent: AiIntent;
  try {
    intent = await parseAiCommand(query);
  } catch (err) {
    useUi.getState().pushToast({ kind: "error", message: errorMessage(err) });
    return;
  }
  runAiIntent(intent, query);
}

/** Carry out an intent the AI already parsed (e.g. for the palette preview). */
export function runAiIntent(intent: AiIntent, query: string): void {
  const ui = useUi.getState();
  switch (intent.kind) {
    case "create_event": {
      const startsAt = intent.startsAt ?? Date.now() + 60 * 60 * 1000;
      ui.set({
        paletteOpen: false,
        eventCreate: {
          prefill: {
            summary: intent.summary ?? query,
            startsAt,
            endsAt: intent.endsAt ?? (intent.allDay ? undefined : startsAt + 60 * 60 * 1000),
            allDay: intent.allDay === true,
            location: intent.location ?? undefined,
          },
        },
      });
      return;
    }
    case "compose": {
      ui.set({ paletteOpen: false });
      ui.openComposer({
        mode: "new",
        initial: {
          to: (intent.to ?? []).map((email) => ({ name: null, email })),
          subject: intent.subject ?? "",
          body: intent.body ?? "",
        },
      });
      return;
    }
    case "search": {
      ui.openSearch({ query: intent.query ?? query });
      return;
    }
    case "go_to": {
      const view = VIEWS.find((v) => v === intent.view);
      if (view) {
        ui.set({ paletteOpen: false });
        ui.setView(view);
        return;
      }
      break;
    }
  }
  ui.pushToast({
    kind: "info",
    message: i18n.t("commands:aiIntent.notUnderstood"),
    durationMs: 4000,
  });
}
