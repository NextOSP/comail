import type { TFunction } from "i18next";
import type { AssistantStep, AssistantTurn } from "../../ipc/types";
import type { ToolCallData, ToolCallInput, ToolCallStatus } from "../kit/tool-call/tool-call";

/** Tools the step labels know by name; anything else reads "Used <tool>". */
const KNOWN = new Set([
  "search_inbox", "read_email", "list_threads", "list_events", "unread_counts", "inbox_brief",
  "search_contacts", "list_labels", "list_folders", "list_accounts", "create_draft",
  "create_reply_draft", "update_draft", "send_draft", "modify_threads", "create_event", "rsvp_event",
]);

const READS = new Set(["read_email"]);
const SEARCHES = new Set(["search_inbox", "list_threads", "search_contacts"]);

function toolStatus(step: AssistantStep): ToolCallStatus {
  switch (step.status) {
    case "running":
      return "running";
    case "done":
      return "success";
    case "error":
      return "error";
    case "waiting":
      return "approval";
    case "rejected":
    case "stopped":
      return "denied";
  }
}

/** A step's label in each state, in the app's language. */
export function stepTitles(step: AssistantStep, t: TFunction) {
  const key = KNOWN.has(step.tool) ? step.tool : "generic";
  const vars = { target: step.target ?? "", tool: step.tool.replace(/_/g, " ") };
  const has = (state: string) => `common:assistant.tool.${key}.${state}${step.target ? "" : "Plain"}`;
  const pick = (state: string) => {
    const withTarget = has(state);
    // Fall back to the plain phrasing when a target-less variant is missing.
    return t(withTarget, { ...vars, defaultValue: t(`common:assistant.tool.${key}.${state}`, vars) });
  };
  return { running: pick("running"), done: pick("done") };
}

/** Map a step onto the kit tool call row. */
export function toToolCall(step: AssistantStep, t: TFunction): ToolCallData {
  const titles = stepTitles(step, t);
  const status = toolStatus(step);
  const input: ToolCallInput = {};
  for (const [k, v] of Object.entries(step.args ?? {})) {
    if (k === "body" && typeof v === "string" && v.length > 160) input[k] = `${v.slice(0, 160)}…`;
    else input[k] = v as ToolCallInput[string];
  }
  let summary: string | undefined;
  if (step.status === "done" && step.count != null) summary = t("common:assistant.results", { count: step.count });
  if (step.status === "rejected") {
    summary = step.approval?.note
      ? t("common:assistant.sentBackNote", { note: step.approval.note })
      : t("common:assistant.sentBack");
  }
  if (step.status === "stopped") summary = t("common:assistant.status.stopped");
  return {
    id: step.id,
    tool: step.tool,
    title: titles.done,
    titles: { running: titles.running, approval: titles.running },
    status,
    input,
    output: step.output ? { type: "text", text: step.output } : undefined,
    summary,
    message: step.status === "error" ? step.error ?? undefined : undefined,
    durationMs: step.endedAt != null ? Math.max(0, step.endedAt - step.startedAt) : undefined,
  };
}

/** "Searched 2 times, read 3 emails, 1 action" for a finished turn's folded steps. */
export function stepsSummary(turn: AssistantTurn, t: TFunction): string {
  const searched = turn.steps.filter((s) => SEARCHES.has(s.tool)).length;
  const read = turn.steps.filter((s) => READS.has(s.tool)).length;
  const actions = turn.steps.filter((s) => s.approval != null).length;
  const other = turn.steps.length - searched - read - actions;
  const parts: string[] = [];
  if (searched) parts.push(t("common:assistant.summary.searched", { count: searched }));
  if (read) parts.push(t("common:assistant.summary.read", { count: read }));
  if (actions) parts.push(t("common:assistant.summary.actions", { count: actions }));
  if (other) parts.push(t("common:assistant.summary.other", { count: other }));
  return parts.join(", ");
}

/** 0.8s, 12s, 2m 05s: tabular and short. */
export function formatElapsed(ms: number) {
  if (ms < 1000) return `${(ms / 1000).toFixed(1)}s`;
  const s = Math.round(ms / 1000);
  if (s < 60) return ms < 10_000 ? `${(ms / 1000).toFixed(1)}s` : `${s}s`;
  return `${Math.floor(s / 60)}m ${String(s % 60).padStart(2, "0")}s`;
}

/** Citation numbers an answer uses, in first-use order. */
export function citedNumbers(answer: string): number[] {
  const seen: number[] = [];
  for (const m of answer.matchAll(/\[(\d{1,3})\]/g)) {
    const n = Number(m[1]);
    if (!seen.includes(n)) seen.push(n);
  }
  return seen;
}
