import { expect, it } from "vitest";

const catalogs = import.meta.glob<Record<string, unknown>>("./locales/*/{compose,errors,thread}.json", {
  eager: true,
  import: "default",
});

const recoveryLabels = {
  compose: ["queued"],
  errors: [
    "draft_content_unavailable", "draft_delivery_in_progress", "draft_delivery_review",
    "delete_location_unknown", "calendar_remove_guest_original_missing", "calendar_remove_guest_series",
  ],
  thread: [
    "editQueuedDraft", "copyDraft", "sendUnconfirmedTitle", "sendUnconfirmedHint",
    "sendAcceptedTitle", "sendAcceptedHint",
  ],
};

it.each(["en", "es", "fr", "vi", "zh"])("provides recovery guidance in %s", (language) => {
  for (const [namespace, keys] of Object.entries(recoveryLabels)) {
    const catalog = catalogs[`./locales/${language}/${namespace}.json`];
    for (const key of keys) {
      const value = catalog[key];
      expect(typeof value === "string" && value.trim(), `${namespace}:${key}`).toBeTruthy();
    }
  }
});
