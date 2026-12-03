import { AtSign, Archive, CalendarDays, Folder, Inbox, ListChecks, MailOpen, PenLine, Reply, Search, Send, Tag, Users, Wrench } from "lucide-react";
import type { LucideIcon } from "lucide-react";
import type { ToolCallTool, ToolCallToolId } from "./tool-call-types";

/**
 * Marks for the email assistant's built in tools, drawn with lucide icons in the text color. Tools that share a job
 * (read_email, get_thread, get_message) share a `kind`, so the group header stacks their mark once.
 * Any other tool id falls back to a wrench, and a custom tool passes its own name and mark.
 */
type ToolEntry = { name: string; kind: string; Mark: LucideIcon };

const search: ToolEntry = { name: "Search", kind: "search", Mark: Search };
const read: ToolEntry = { name: "Mail", kind: "read", Mark: MailOpen };
const draft: ToolEntry = { name: "Drafts", kind: "draft", Mark: PenLine };
const calendar: ToolEntry = { name: "Calendar", kind: "calendar", Mark: CalendarDays };
const brief: ToolEntry = { name: "Inbox summary", kind: "brief", Mark: ListChecks };

export const toolCallTools: Record<ToolCallToolId, ToolEntry> = {
  search_inbox: search,
  search_emails: search,
  read_email: read,
  get_thread: read,
  get_message: read,
  list_threads: { name: "Inbox", kind: "inbox", Mark: Inbox },
  create_draft: draft,
  update_draft: draft,
  create_reply_draft: { name: "Reply", kind: "reply", Mark: Reply },
  send_draft: { name: "Send", kind: "send", Mark: Send },
  modify_threads: { name: "Organize", kind: "organize", Mark: Archive },
  list_labels: { name: "Labels", kind: "labels", Mark: Tag },
  list_folders: { name: "Folders", kind: "folders", Mark: Folder },
  list_events: calendar,
  create_event: calendar,
  rsvp_event: calendar,
  search_contacts: { name: "Contacts", kind: "contacts", Mark: Users },
  unread_counts: brief,
  inbox_brief: brief,
  list_accounts: { name: "Accounts", kind: "accounts", Mark: AtSign },
};

/** delete_draft reads as "Delete draft". */
const humanize = (id: string) => {
  const words = id.replace(/[_-]+/g, " ").trim();
  return words ? words[0].toUpperCase() + words.slice(1) : "Tool";
};

const entryFor = (id: string): ToolEntry | undefined => Object.prototype.hasOwnProperty.call(toolCallTools, id) ? toolCallTools[id as ToolCallToolId] : undefined;

export const toolKey = (tool: ToolCallTool) => typeof tool === "string" ? entryFor(tool)?.kind ?? `tool:${tool}` : `custom:${tool.name}`;
export const toolName = (tool: ToolCallTool) => typeof tool === "string" ? entryFor(tool)?.name ?? humanize(tool) : tool.name;

/** The tool's mark at a fixed square size. Custom tools pass any node, such as an inline SVG or an img; unknown ids draw a wrench. */
export function ToolMark({ tool, size = 16, className }: { tool: ToolCallTool; size?: number; className?: string }) {
  if (typeof tool !== "string") return <span className={className} style={{ width: size, height: size }} aria-hidden="true">{tool.mark}</span>;
  const Mark = entryFor(tool)?.Mark ?? Wrench;
  return <span className={className} style={{ width: size, height: size }} aria-hidden="true"><Mark size={size} strokeWidth={1.75} aria-hidden="true" focusable="false" /></span>;
}
