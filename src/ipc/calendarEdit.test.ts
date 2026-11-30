import { expect, it, vi } from "vitest";
import { call } from "./commands";
import { parseError } from "./errors";
import { eventEditorState } from "../components/calendar/eventUtils";
import type { UpdateEventArgs } from "./types";

vi.mock(import("./mock"), async (importOriginal) => ({ ...await importOriginal(), MOCK_MODE: true }));

it("rejects stale event edits and accepts an edit made after reopening the new version", async () => {
  const args = {
    accountId: 1, summary: "Meeting", location: "Studio", startsAt: 2000, endsAt: 8000,
    description: "Initial description", attendees: [{ email: "a@example.test", name: "Guest" }],
  };
  const event = await call("create_event", { args });
  const original = eventEditorState(event).expected;
  const edit: UpdateEventArgs = { ...args, eventId: event.id, expected: original };
  try {
    const remote = await call("update_event", { args: { ...edit, description: "Latest from provider" } });
    expect(remote.description).toBe("Latest from provider");
    const conflict = await call("update_event", { args: { ...edit, summary: "My draft title" } })
      .then(() => null, (error: unknown) => parseError(error).code);
    expect(conflict).toBe("calendar_event_changed");
    const reopened = (await call("list_events", { startMs: args.startsAt, endMs: args.endsAt }))
      .find(({ id }) => id === event.id)!;
    expect(reopened).toMatchObject({ summary: "Meeting", description: "Latest from provider" });
    const expected = eventEditorState(reopened).expected;
    expect(expected.attendees).toEqual([{ email: "a@example.test", name: "Guest", partstat: "NEEDS-ACTION" }]);
    // Attendance responses belong to the server. A response changing while a title
    // is being edited does not make the meeting details stale.
    const beforeRsvp = { ...expected, attendees: expected.attendees.map(guest => ({ ...guest, partstat: null })) };
    const saved = await call("update_event", { args: { ...edit, expected: beforeRsvp, description: reopened.description, summary: "My draft title" } });
    expect(saved).toMatchObject({ summary: "My draft title", description: "Latest from provider", attendees: expected.attendees });
  } finally {
    await call("delete_event", { eventId: event.id, notify: false });
  }
});
