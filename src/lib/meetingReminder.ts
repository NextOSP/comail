import type { Options } from "@tauri-apps/plugin-notification";

const joinWindowMs = 15 * 60_000;
const pending = new Map<number, { url: string; expiresAt: number }>();
let sessionCategory: string | undefined;
let nextId = 1;

/** Only store the link in Comail. The OS gets an identifier for this reminder. */
export function meetingReminderOptions(joinUrl: string | null): Pick<Options, "id" | "actionTypeId"> {
  if (!joinUrl) return {};
  let url: URL;
  try {
    url = new URL(joinUrl);
  } catch {
    return {};
  }
  if (url.protocol !== "https:" && url.protocol !== "http:") return {};

  const now = Date.now();
  for (const [id, reminder] of pending) {
    if (reminder.expiresAt <= now) pending.delete(id);
  }
  // OS notifications can outlive this webview. A fresh category keeps an
  // old tap from matching a newly assigned ID after a restart.
  sessionCategory ??= `comail-meeting-${crypto.randomUUID()}`;
  const id = nextId++;
  pending.set(id, { url: url.href, expiresAt: now + joinWindowMs });
  return { id, actionTypeId: sessionCategory };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

export function handleNotificationAction(
  action: unknown,
  focus: () => void,
  join: (url: string) => void,
) {
  // The plugin types describe a notification. Its native callback wraps it
  // inside { actionId, notification } and can also report a dismissal.
  const wrapped = isRecord(action) && "notification" in action;
  if (isRecord(action) && (wrapped || "actionId" in action) && action.actionId !== "tap") return;
  focus();
  const note = wrapped ? action.notification : action;
  if (
    !isRecord(note) || !sessionCategory ||
    note.actionTypeId !== sessionCategory || typeof note.id !== "number"
  ) return;
  const reminder = pending.get(note.id);
  pending.delete(note.id);
  if (reminder && reminder.expiresAt > Date.now()) join(reminder.url);
}
