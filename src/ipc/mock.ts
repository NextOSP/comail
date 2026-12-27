import { replaceEqualDeep } from "@tanstack/react-query";
// In-memory mock backend so the whole app demos in a plain browser
// (`pnpm dev` without Tauri). Implements every command in the contract.

import { calendarEditSnapshot } from "../lib/calendarEdit";
import { moveDestination } from "../lib/moveFolders";
import { parseQuickAdd } from "../lib/quickadd";
import { isWebhookUrl, webhookOrigin } from "../lib/webhook";
import { DEFAULT_ZOOM_PERCENT } from "../lib/zoom";
import { exportMockSettings, importMockSettings, inspectMockSettings } from "./mockTransfer";
import { emitMockEvent } from "./mockEvents";
import { forgetMockSend, mockComputerIsEmpty, mockLeft, mockOpenTracking, mockSendFrom, mockServer, setMockScheduleExample } from "./mockServer";
import { createMockAssistant } from "./mockAssistant";
import { mockAvatar, mockBanner, mockDocHtml, mockImage, mockSheet, mockText } from "./mockMedia";
import { seedCorpus } from "./mockCorpus";
import mockNotice from "../../NOTIFICATION.md?raw";
import type {
  DataLocationReport,
  DataTargetCheck,
  Calendar,
  CalendarLogin,
  ContactCard,
  ContactServer,
  Account,
  ActionResult,
  Address,
  AddPasswordAccountArgs,
  AiAutomationPlan,
  AiAutomationRule,
  AiStatus,
  AiUsageStats,
  McpCall,
  McpClientInfo,
  McpInstallResult,
  McpStatus,
  AskCitation,
  AttachmentMeta,
  AttachmentPreview,
  CalendarEvent,
  Commands,
  ConnectionTestResult,
  ContactSuggestion,
  EmailStats,
  FolderInfo,
  Label,
  MessageDetail,
  Opens,
  RuleCondition,
  RuleTrace,
  PerformActionArgs,
  QueueSendArgs,
  QueueSendResult,
  SaveDraftArgs,
  SearchArgs,
  SearchChip,
  SearchExplain,
  SearchHit,
  SearchResults,
  Settings,
  Snippet,
  SplitRule,
  SubscriptionSender,
  SyncStatus,
  ThreadDetail,
  ThreadPage,
  SendState,
  ThreadSummary,
  UnsubscribeRecord,
  VerificationCode,
  View,
  WebhookTestResult,
} from "./types";
import {
  type ConditionSubject,
  evaluate as evaluateCondition,
  isMatchable,
  matches as conditionMatches,
  queryToCondition,
} from "../lib/ruleCondition";

export const MOCK_MODE =
  typeof window !== "undefined" &&
  (!("__TAURI_INTERNALS__" in window) || import.meta.env.VITE_MOCK === "1");

// ---------------------------------------------------------------------------
// Fixture state
// ---------------------------------------------------------------------------

type Folder = "inbox" | "done" | "trash" | "spam" | "sent" | "drafts" | "custom";

interface MockMessage {
  replyTo?: Address[];
  id: number;
  threadId: number;
  accountId: number;
  from: Address;
  to: Address[];
  cc: Address[];
  subject: string;
  date: number;
  isRead: boolean;
  isStarred: boolean;
  isDraft: boolean;
  isOutgoing: boolean;
  textBody: string;
  htmlBody: string | null;
  localSubjectPrefix: string;
  automationNote: string | null;
  attachments: AttachmentMeta[];
  listUnsubscribe: string | null;
  listUnsubscribePost: string | null;
  via: string | null;
  opens?: Opens;
}

interface MockThread {
  id: number;
  accountId: number;
  subject: string;
  folder: Folder;
  customFolderId?: number | null;
  isStarred: boolean;
  snoozedUntil: number | null;
  /** "Remind me if no reply" time, if set. */
  followUpAt?: number | null;
  labels: number[];
  routedTab: string | null;
  messages: MockMessage[];
}

const NOW = Date.now();
const H = 3_600_000;
const D = 24 * H;

let nextId = 1000;
const id = () => nextId++;

/** Microsoft accounts that allowed colleagues' photos (org_photos_status). */
const orgPhotosAllowed = new Set<number>();

const accounts: Account[] = [
  {
    id: 1,
    email: "bd@northbeam.com",
    displayName: "B.D. Chen",
    provider: "imap",
    authKind: "password",
    syncState: "idle",
  },
  {
    id: 2,
    email: "bd.chen.dev@gmail.com",
    displayName: "B.D. Chen",
    provider: "gmail",
    authKind: "oauth2",
    syncState: "idle",
  },
  // Offers Teams meetings.
  {
    id: 3,
    email: "bd@harborlabs.com",
    displayName: "B.D. Chen",
    provider: "microsoft",
    authKind: "oauth2",
    syncState: "idle",
  },
];

const SELF: Record<number, Address> = {
  1: { name: "B.D. Chen", email: "bd@northbeam.com" },
  2: { name: "B.D. Chen", email: "bd.chen.dev@gmail.com" },
  3: { name: "B.D. Chen", email: "bd@harborlabs.com" },
};

// People
const ana: Address = { name: "Ana Moreau", email: "ana@northbeam.com" };
const priya: Address = { name: "Priya Raman", email: "priya@northbeam.com" };
const chloe: Address = { name: "Chloé Nguyen", email: "chloe@atelier-lyon.fr" };
const tom: Address = { name: "Tom Okafor", email: "tom@northbeam.com" };
const mei: Address = { name: "Mei Nakamura", email: "mei@northbeam.com" };
const jonas: Address = {
  name: "Jonas Wehrli",
  email: "jonas.wehrli@helvetic.io",
};
const sofia: Address = {
  name: "Sofia Lindqvist",
  email: "sofia@brightline.se",
};
const marcus: Address = {
  name: "Marcus Bell",
  email: "marcus.bell@atlaslegal.com",
};
const elena: Address = { name: "Elena Petrova", email: "elena@quietloop.dev" };
const dad: Address = { name: "Dad", email: "r.chen1958@gmail.com" };
const lea: Address = { name: "Léa Fontaine", email: "lea.fontaine@ensci.fr" };
const dmitri: Address = {
  name: "Dmitri Kovac",
  email: "dmitri@ferrous.systems",
};

// Automated senders
const github: Address = { name: "GitHub", email: "notifications@github.com" };
const linear: Address = { name: "Linear", email: "notifications@linear.app" };
const stripe: Address = { name: "Stripe", email: "notifications@stripe.com" };
const vercel: Address = { name: "Vercel", email: "notifications@vercel.com" };
const figma: Address = { name: "Figma", email: "no-reply@figma.com" };
const substack: Address = {
  name: "The Pragmatic Engineer",
  email: "pragmaticengineer@substack.com",
};
const moneyStuff: Address = {
  name: "Matt Levine (Bloomberg)",
  email: "noreply@news.bloomberg.com",
};
const changelog: Address = {
  name: "Changelog News",
  email: "news@changelog.com",
};
const amazon: Address = {
  name: "Amazon.com",
  email: "shipment-tracking@amazon.com",
};
const calendly: Address = { name: "Calendly", email: "no-reply@calendly.com" };
const notion: Address = {
  name: "Notion",
  email: "team@makernotes.notion.site",
};
const digitalocean: Address = {
  name: "DigitalOcean",
  email: "billing@digitalocean.com",
};
const cloudflare: Address = {
  name: "Cloudflare",
  email: "noreply@notify.cloudflare.com",
};
const tailscale: Address = {
  name: "Tailscale",
  email: "updates@tailscale.com",
};
const railsconf: Address = { name: "RustConf", email: "hello@rustconf.com" };
const hn: Address = {
  name: "Hacker Newsletter",
  email: "kale@hackernewsletter.com",
};
const meetup: Address = { name: "Meetup", email: "info@email.meetup.com" };
const namecheap: Address = {
  name: "Namecheap",
  email: "renewals@namecheap.com",
};
const duolingo: Address = { name: "Duolingo", email: "hello@duolingo.com" };
const spotify: Address = { name: "Spotify", email: "no-reply@spotify.com" };

const AUTOMATED_LOCALPARTS =
  /^(no-?reply|notifications?|news(letter)?|updates?|billing|hello|info|team|digest|marketing|renewals|shipment-tracking|kale|pragmaticengineer)/i;
const AUTOMATED_DOMAINS =
  /(substack\.com|news\.bloomberg\.com|email\.meetup\.com|notify\.cloudflare\.com|notion\.site)$/i;

function isAutomatedSender(a: Address): boolean {
  const [local, domain] = a.email.toLowerCase().split("@");
  return (
    AUTOMATED_LOCALPARTS.test(local) || AUTOMATED_DOMAINS.test(domain ?? "")
  );
}

const threads: MockThread[] = [];

interface MsgSpec {
  from: Address;
  to?: Address[];
  cc?: Address[];
  ago: number; // ms before NOW
  body: string;
  html?: string;
  unread?: boolean;
  outgoing?: boolean;
  attachments?: Array<{ name: string; mime: string; size: number }>;
  listUnsubscribe?: string;
  listUnsubscribePost?: string;
  via?: string;
}

function addThread(
  accountId: number,
  subject: string,
  msgs: MsgSpec[],
  opts: {
    starred?: boolean;
    folder?: Folder;
    snoozedUntil?: number | null;
    followUpAt?: number | null;
  } = {},
): MockThread {
  const t: MockThread = {
    id: id(),
    accountId,
    subject,
    folder: opts.folder ?? "inbox",
    isStarred: opts.starred ?? false,
    snoozedUntil: opts.snoozedUntil ?? null,
    followUpAt: opts.followUpAt ?? null,
    labels: [],
    routedTab: null,
    messages: [],
  };
  for (const m of msgs) {
    t.messages.push({
      id: id(),
      threadId: t.id,
      accountId,
      from: m.outgoing ? SELF[accountId] : m.from,
      to: m.to ?? [m.outgoing ? m.from : SELF[accountId]],
      cc: m.cc ?? [],
      subject,
      date: NOW - m.ago,
      isRead: m.outgoing ? true : !(m.unread ?? false),
      isStarred: false,
      isDraft: false,
      isOutgoing: m.outgoing ?? false,
      textBody: m.body,
      htmlBody: m.html ?? null,
      localSubjectPrefix: "",
      automationNote: null,
      attachments: (m.attachments ?? []).map((a) => ({
        id: id(),
        filename: a.name,
        mimeType: a.mime,
        size: a.size,
        isInline: false,
      })),
      listUnsubscribe: m.listUnsubscribe ?? null,
      listUnsubscribePost: m.listUnsubscribePost ?? null,
      via: m.via ?? null,
    });
  }
  t.messages.sort((a, b) => a.date - b.date);
  threads.push(t);
  return t;
}

// --- Account 1: work (bd@northbeam.com) -------------------------------------

addThread(1, "[Pulsewatch] CPUUtilization alarm", [
  {
    from: { name: "Pulsewatch", email: "alerts@pulsewatch.io" },
    ago: 0.1 * H,
    unread: true,
    body: "Pulsewatch Monitor Notify Message. CPUUtilization average >= 90% 3 times.",
    html:
      "<div>Pulsewatch Monitor Notify Message</div>" +
      "<table width='640' cellpadding='0' cellspacing='0' style='border-collapse:collapse'>" +
      "<tr><td style='background:#2b3038;color:#fff;padding:10px 16px'>Pulsewatch &nbsp;&nbsp; Home | Products | Partners | Console | Support | Help</td></tr>" +
      "<tr><td style='padding:20px'>" +
      "<h3>[Pulsewatch] Dear User bd@northbeam.com - 5861674761141768 ,</h3>" +
      "<table cellpadding='4'><tr><td><b>MetricName</b></td><td>CPUUtilization</td></tr>" +
      "<tr><td><b>Alarm rules</b></td><td><a href='#'>SystemDefault_CPUUtilization</a></td></tr></table>" +
      "<table border='1' cellpadding='6' style='border-collapse:collapse'><tr><th>Alerting resources</th><th>Value</th><th>Duration</th></tr>" +
      "<tr><td>instanceId=321406b8b17746849270535fbbc32536,regionId=eu-west-1/321406b8b17746849270535fbbc32536</td><td>94.05%</td><td>2 minutes</td></tr></table>" +
      "</td></tr>" +
      "<tr><td style='padding:16px'>Follow us: <a href='#'>FB</a> <a href='#'>TW</a> <a href='#'>LI</a> " +
      "<span style='float:right'>Copyright © Pulsewatch 2009-2017 All Right Reserved</span></td></tr>" +
      "</table>",
  },
]);

addThread(1, "Q3 roadmap review - final deck", [
  {
    from: ana,
    ago: 0.4 * H,
    unread: true,
    // A long Cc list, so the details panel shows how wrapped recipients read.
    cc: [priya, tom, mei, jonas, sofia, marcus],
    body: "Hey B.D.,\n\nAttached is the final deck for tomorrow's roadmap review. I folded in your notes on the sync-engine milestones and pushed the billing work to Q4.\n\nTwo things I'd still like your eyes on:\n\n1. Slide 7 - the headcount ask. Is two backend hires realistic, or should we frame it as one hire plus contractor budget?\n2. Slide 11 - I used your latency numbers from the March benchmark. Are those still current?\n\nIf you can get me comments by 6pm I'll lock it tonight.\n\nAna",
    attachments: [
      { name: "q3-roadmap-v4.pdf", mime: "application/pdf", size: 2_431_022 },
      {
        name: "q3-roadmap-v4.pptx",
        mime: "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        size: 6_802_114,
      },
      {
        name: "headcount-model.xlsx",
        mime: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        size: 48_210,
      },
      { name: "latency-benchmark.png", mime: "image/png", size: 412_876 },
      { name: "sync-traces.log", mime: "text/plain", size: 18_334 },
      { name: "brand-assets.zip", mime: "application/zip", size: 31_400_118 },
    ],
  },
]);

// Written in French, so the reader offers to translate it.
addThread(1, "Version 4.2 de l'app iOS envoyée en revue", [
  {
    from: chloe,
    ago: 1.5 * H,
    unread: true,
    body: "Bonjour B.D.,\n\nLa version 4.2 de l'app iOS est partie hier soir en revue chez Apple, avec le nouveau mode hors ligne. Les premiers retours de la bêta sont très bons : la synchronisation passe de 9 à 3 secondes en moyenne.\n\nPouvez-vous relire les traductions des écrans de paiement avant jeudi ? Nous voulons tout figer vendredi matin.\n\nMerci d'avance et bravo pour ce sprint.\n\nChloé",
  },
]);

addThread(1, "Re: Sync engine - IDLE reconnect storm on flaky wifi", [
  {
    from: tom,
    ago: 2 * D + 5 * H,
    body: "Seeing something odd in the logs from the beta cohort: when wifi drops for ~10s, some clients open 4-5 parallel IMAP connections on reconnect and the server starts throttling us.\n\nRepro: toggle the network off mid-IDLE, wait, toggle back.\n\nLogs attached. I think the backoff state isn't shared across folder watchers.",
    attachments: [
      { name: "idle-reconnect.log", mime: "text/plain", size: 88_213 },
    ],
  },
  {
    from: tom,
    ago: 1 * D + 2 * H,
    body: "Update - confirmed. Each FolderWatcher owns its own ExponentialBackoff, so after a drop they all wake at once. We need a per-account reconnect gate.\n\nSketch:\n\n  reconnect_gate: Semaphore(1) per account\n  jitter: 0..3s before acquiring\n\nHappy to pair on it tomorrow morning?",
  },
  {
    from: SELF[1],
    ago: 22 * H,
    outgoing: true,
    to: [tom],
    body: "Good find. Yes - per-account gate is right, and let's also cap total connections at 3 per account regardless.\n\nPairing works, 9:30 in the hallway room. I'll sketch the semaphore plumbing tonight.",
  },
  {
    from: tom,
    ago: 3 * H,
    unread: true,
    body: "Sketch looks good. One wrinkle: the gate needs to be fair, otherwise the INBOX watcher can starve the archive backfill. tokio's Semaphore is FIFO so we're fine - just don't wrap it in try_acquire loops.\n\nSee you at 9:30.",
  },
]);

addThread(
  1,
  "Offer letter - senior backend engineer (Rina Sato)",
  [
    {
      from: priya,
      ago: 5 * H,
      unread: true,
      body: "B.D.,\n\nRina accepted verbally this morning. Legal needs your sign-off on the equity band before we send the letter - she's asking for the top of band 4 which is 0.35%.\n\nGiven her Postgres replication work at her last gig I think she's worth it, but it does set a precedent for the other backend req.\n\nCan you approve by EOD? Letter template is in the drive.\n\nPriya",
    },
  ],
  { starred: true },
);

addThread(
  1,
  "Customer escalation: Meridian Health - export stuck at 91%",
  [
    {
      from: mei,
      ago: 1 * D + 8 * H,
      body: "Meridian's compliance export has been stuck at 91% for two days. They have an audit Friday. Support ticket #4821.\n\nFrom the worker logs it looks like one mailbox has a 4GB mbox with a malformed MIME boundary and the parser is spinning.\n\nWho owns the exporter these days?",
    },
    {
      from: SELF[1],
      ago: 1 * D + 6 * H,
      outgoing: true,
      to: [mei],
      cc: [tom],
      body: "That's ours. Tom, can you add a boundary sanity check + skip-and-log for malformed parts? We should never spin on bad input.\n\nMei - tell them Friday is safe. If the fix isn't in by Thursday noon we'll run their export manually from a patched worker.",
    },
    {
      from: mei,
      ago: 26 * H,
      body: "Told them, they're relieved. They also asked (again) about SSO - putting it in the notes for the Q3 call.",
    },
  ],
  { starred: true },
);

addThread(
  1,
  "Board update draft - June",
  [
    {
      from: ana,
      ago: 3 * D + 2 * H,
      body: "Draft of the June board update is here: https://docs.northbeam.com/board/2026-06\n\nRevenue section is done. Can you write the eng section? Keep it to ~150 words - wins, misses, and the reliability numbers. Deadline Thursday.",
    },
  ],
  {},
);

addThread(1, "Re: Dinner Thursday?", [
  {
    from: jonas,
    ago: 4 * D + 6 * H,
    body: "You're in town for the infra summit right? A few of us are doing dinner Thursday at that Georgian place near Hauptbahnhof - 7pm. Nino's, I think. You should come.",
  },
  {
    from: SELF[1],
    ago: 4 * D + 3 * H,
    outgoing: true,
    to: [jonas],
    body: "In. I land at 4, so 7 is perfect. Is Dmitri coming? Want to corner him about the mail parser benchmarks.",
  },
  {
    from: jonas,
    ago: 4 * D + 1 * H,
    body: "He is now - I forwarded him your benchmark question and he says, quote, 'tell B.D. to bring numbers, not vibes'. See you Thursday.",
  },
]);

addThread(
  1,
  "Pen test report - action items (3 high, 7 medium)",
  [
    {
      from: marcus,
      ago: 5 * D + 4 * H,
      body: "Full report attached. The three highs:\n\nH-1: OAuth state parameter not bound to session (CSRF on account linking)\nH-2: Draft attachments readable via predictable IDs before send\nH-3: Rate limiting absent on the password reset endpoint\n\nWe need written remediation timelines for the SOC 2 evidence folder within two weeks. Mediums can wait for the quarterly cycle.\n\nMarcus Bell\nAtlas Legal & Compliance",
      attachments: [
        {
          name: "northbeam-pentest-2026H1.pdf",
          mime: "application/pdf",
          size: 5_113_400,
        },
      ],
    },
    {
      from: SELF[1],
      ago: 4 * D + 20 * H,
      outgoing: true,
      to: [marcus],
      cc: [ana],
      body: "Thanks Marcus. H-1 and H-3 are patched in staging already; H-2 needs a storage-layer change, ETA next Friday. Written timeline doc to follow Monday.",
    },
  ],
  { starred: true },
);

addThread(1, "Interview loop feedback needed - candidate #219", [
  {
    from: priya,
    ago: 8 * H,
    unread: true,
    body: "Your feedback for yesterday's systems interview is the last one missing. Debrief is at 3pm today - please get it in before then. Scorecard link: https://ats.northbeam.com/candidates/219/feedback",
  },
]);

addThread(1, "Hallway room double-booked every Tuesday", [
  {
    from: mei,
    ago: 6 * D + 3 * H,
    body: "FYI the hallway room shows free in the calendar but facilities has it blocked for cleaning 9-10 every Tuesday. I've asked them to put it in the system properly. Moving our Tuesday sync to the fishbowl.",
  },
]);

addThread(
  1,
  "Re: Quietloop acquisition - technical due diligence",
  [
    {
      from: elena,
      ago: 2 * D + 1 * H,
      body: "Hi B.D.,\n\nFollowing up on the call - here's the data room access for the sync-engine due diligence. Codebase snapshot, architecture docs, and the load test results are all in there.\n\nOne correction from the call: our IDLE fan-out is per-folder, not per-account, so the numbers you saw are worst-case.\n\nHappy to walk your team through the CRDT layer whenever.\n\nElena",
    },
    {
      from: SELF[1],
      ago: 1 * D + 20 * H,
      outgoing: true,
      to: [elena],
      body: "Got access, thanks. The CRDT walkthrough would be useful - Tuesday or Wednesday afternoon next week? I'll bring Tom.",
    },
    {
      from: elena,
      ago: 7 * H,
      unread: true,
      body: "Wednesday 2pm works. Calendar invite sent. I'll have our merge-conflict corpus ready - some of the edge cases are genuinely cursed and you should see them before you price this.",
    },
  ],
  { starred: true },
);

addThread(1, "Expense report rejected: 'Team dinner - Berlin'", [
  {
    from: { name: "Northbeam Finance", email: "finance@northbeam.com" },
    ago: 3 * D + 7 * H,
    body: "Your expense report EXP-1187 (€214.50, Team dinner - Berlin) was rejected.\n\nReason: itemized receipt missing (credit card slip only).\n\nPlease re-submit with the itemized receipt within 30 days.",
  },
]);

addThread(1, "Notes from the reliability retro", [
  {
    from: tom,
    ago: 7 * D + 2 * H,
    body: "Notes from today's retro:\n\n- The March 30 outage was DNS TTL + our own connection pinning. Action: honor TTLs, cap connection age at 15m. (me)\n- Alert fatigue: 40% of pages last month were the flaky bodies-backfill alert. Action: make it a ticket, not a page. (Mei)\n- We STILL don't have a staging IMAP server that simulates Yahoo's quirks. Action: budget ask. (B.D.)\n\nFull doc: https://docs.northbeam.com/retro/2026-06-reliability",
  },
]);

addThread(1, "Sabbatical dates - September", [
  {
    from: mei,
    ago: 9 * D + 5 * H,
    body: "As discussed in our 1:1 - formally requesting my sabbatical for Sep 1 to Oct 15. Priya says it's fine on her end if you approve coverage. Tom has agreed to take the on-call rotation lead.",
  },
  {
    from: SELF[1],
    ago: 9 * D + 1 * H,
    outgoing: true,
    to: [mei],
    body: "Approved - you've more than earned it. Let's do a handoff doc the last week of August. And actually unplug this time.",
  },
]);

addThread(1, "Your invoice from Hetzner (2026-06)", [
  {
    from: { name: "Hetzner Online", email: "no-reply@hetzner.com" },
    ago: 8 * D + 9 * H,
    body: "Dear Customer,\n\nYour invoice R0012845772 for June 2026 is available in your account.\n\nAmount due: €1,842.60\nDue date: 2026-07-15\n\nHetzner Online GmbH",
  },
]);

addThread(
  1,
  "[northbeam/sync-engine] PR #612: Per-account reconnect gate (opened)",
  [
    {
      from: github,
      ago: 2 * H,
      unread: true,
      body: "tom-okafor opened pull request #612 in northbeam/sync-engine\n\nPer-account reconnect gate\n\nAdds a fair semaphore per account guarding IMAP reconnects, with 0-3s jitter. Fixes the reconnect storm reported in #598.\n\n+214 −38, 6 files changed\n\nView it on GitHub: https://github.com/northbeam/sync-engine/pull/612",
    },
  ],
);

addThread(
  1,
  "[northbeam/sync-engine] Issue #598: Reconnect storm after network blip",
  [
    {
      from: github,
      ago: 2 * D + 4 * H,
      body: "mei-nakamura commented on issue #598\n\n> Adding server-side evidence: Fastmail throttled us 11 times last week, all within 30s of a client reconnect burst.\n\nReply to this email directly or view it on GitHub.",
    },
    {
      from: github,
      ago: 1 * H,
      unread: true,
      body: "tom-okafor closed issue #598 as completed via #612.\n\nReply to this email directly or view it on GitHub.",
    },
  ],
);

addThread(
  1,
  "LIN-482: Snooze wake-ups fire twice when laptop sleeps past wake time",
  [
    {
      from: linear,
      ago: 11 * H,
      unread: true,
      body: "Mei Nakamura assigned LIN-482 to you.\n\nSnooze wake-ups fire twice when laptop sleeps past wake time\n\nPriority: High · Cycle 14\n\nWhen the machine sleeps through a snooze wake time, the catch-up scan re-fires notifications that the pre-sleep tick already delivered.\n\nView in Linear: https://linear.app/northbeam/issue/LIN-482",
    },
  ],
);

addThread(1, "Your Stripe invoice payment failed", [
  {
    from: stripe,
    ago: 1 * D + 3 * H,
    unread: true,
    body: "A payment for invoice in_1PZk8q2 ($480.00) to Northbeam Inc. failed.\n\nCustomer: meridianhealth.example.com\nReason: card_declined (insufficient_funds)\n\nStripe will retry automatically in 3 days. You can also update the customer's payment method from the dashboard.",
    html: "<div style='font-family:sans-serif;max-width:560px'><h2 style='color:#635bff;margin:0 0 12px'>Stripe</h2><p>A payment for invoice <b>in_1PZk8q2</b> ($480.00) to <b>Northbeam Inc.</b> failed.</p><table style='border-collapse:collapse;margin:12px 0'><tr><td style='padding:4px 12px 4px 0;color:#666'>Customer</td><td>meridianhealth.example.com</td></tr><tr><td style='padding:4px 12px 4px 0;color:#666'>Reason</td><td>card_declined (insufficient_funds)</td></tr></table><p>Stripe will retry automatically in 3 days.</p><p><a href='https://dashboard.stripe.com' style='color:#635bff'>View in dashboard →</a></p></div>",
  },
]);

addThread(1, "Deployment failed: sync-engine-worker (production)", [
  {
    from: vercel,
    ago: 5 * D + 11 * H,
    body: "Your deployment sync-engine-worker@c41f2aa failed to build.\n\nError: error[E0308]: mismatched types, src/backfill.rs:214\n\nView the build logs: https://vercel.com/northbeam/sync-engine-worker",
  },
]);

addThread(1, "Priya Raman has scheduled: Backend hiring sync", [
  {
    from: calendly,
    ago: 10 * D + 2 * H,
    body: "A new event has been scheduled.\n\nEvent: Backend hiring sync\nWith: Priya Raman\nWhen: Thursday, 10:00 - 10:30 (Europe/Berlin)\nWhere: Google Meet (link in invite)",
  },
]);

addThread(1, "Your DigitalOcean invoice for June 2026", [
  {
    from: digitalocean,
    ago: 9 * D + 8 * H,
    body: "Your invoice for June 2026 is now available.\n\nTotal: $342.18\n\nDroplets: $268.00\nSpaces: $41.30\nBandwidth overage: $32.88\n\nThis amount will be charged to your card on file.",
  },
]);

addThread(1, "Weekly digest: northbeam.com zone activity", [
  {
    from: cloudflare,
    ago: 4 * D + 9 * H,
    body: "Here's what happened on northbeam.com this week:\n\nRequests: 4.2M (+8%)\nThreats blocked: 12,406\nCache hit ratio: 91.2%\nTop country: United States (38%)",
  },
]);

addThread(1, "Tailscale: new device added to your tailnet", [
  {
    from: tailscale,
    ago: 6 * D + 7 * H,
    body: "A new device 'bd-framework-16' was added to the northbeam.com tailnet by bd@northbeam.com.\n\nOS: Linux 6.9\nIf this wasn't you, remove the device and rotate your keys immediately.",
  },
]);

addThread(1, "The Pragmatic Engineer: The Reliability Org at Scale", [
  {
    from: substack,
    ago: 1 * D + 1 * H,
    unread: true,
    listUnsubscribe:
      "<https://pragmaticengineer.substack.com/action/disable_email?token=mock123>, <mailto:unsubscribe@substack.com>",
    listUnsubscribePost: "List-Unsubscribe=One-Click",
    body: "THE PRAGMATIC ENGINEER\n\nThe Reliability Org at Scale\n\nHow four companies structure on-call, what a 'you build it, you run it' rollback actually looks like, and why error budgets die in committee.\n\n1. The three shapes of reliability orgs\nPlatform-owned, embedded, and federated. Most companies drift between them...\n\n2. Error budgets in practice\nThe budget is a communication device, not a control system...\n\nRead the full issue online (32 min).",
    html: "<div style='font-family:Georgia,serif;max-width:600px;line-height:1.6'><p style='letter-spacing:2px;font-size:12px;color:#888'>THE PRAGMATIC ENGINEER</p><h1 style='font-size:24px;margin:8px 0'>The Reliability Org at Scale</h1><p><i>How four companies structure on-call, what a 'you build it, you run it' rollback actually looks like, and why error budgets die in committee.</i></p><h3>1. The three shapes of reliability orgs</h3><p>Platform-owned, embedded, and federated. Most companies drift between them without noticing, and the drift is where the pages come from...</p><h3>2. Error budgets in practice</h3><p>The budget is a communication device, not a control system. The moment it becomes a gate, teams start gaming the SLIs...</p><p><a href='#'>Read the full issue online</a> · 32 min</p></div>",
  },
]);

addThread(1, "Money Stuff: The Index Fund Owns You Now", [
  {
    from: moneyStuff,
    ago: 7 * H,
    unread: true,
    via: "bounce@sailthru.com",
    listUnsubscribe:
      "<mailto:unsubscribe@news.bloomberg.com?subject=unsubscribe-moneystuff>",
    body: "Money Stuff\nBy Matt Levine\n\nThe Index Fund Owns You Now\n\nOne thing that I say a lot around here is that the essential trade of modern finance is that you give your money to someone else and they do something with it...\n\nAlso: crypto custody, again; an ETF for everything; people are worried about bond market liquidity.",
  },
]);

addThread(1, "Changelog News #97 - local-first is eating sync", [
  {
    from: changelog,
    ago: 3 * D + 5 * H,
    listUnsubscribe: "<https://changelog.com/~/unsubscribe/news?key=mock-97>",
    body: "Changelog News #97\n\n- local-first is eating sync: three new CRDT libraries this month\n- a Rust IMAP crate benchmark shootout (spoiler: buffer sizes matter more than parsers)\n- the terminal renaissance continues: two new GPU terminals\n- jobs: 14 new roles on the board",
  },
]);

addThread(1, "RustConf 2026: early-bird tickets end Friday", [
  {
    from: railsconf,
    ago: 2 * D + 9 * H,
    body: "Early-bird pricing for RustConf 2026 (Portland, Sep 9-11) ends this Friday.\n\nEarly bird: $399 → Regular: $549\n\nSpeaker lineup drops next week. Workshops on async runtime internals and embedded are already listed.",
  },
]);

addThread(1, "Domain renewal: northbeam.io expires in 30 days", [
  {
    from: namecheap,
    ago: 5 * D + 2 * H,
    body: "Your domain northbeam.io expires on 2026-08-10.\n\nAuto-renew: OFF\nRenewal price: $38.88\n\nRenew now to avoid losing the domain.",
  },
]);

addThread(1, "Berlin Systems Meetup - Thursday: 'Taming IMAP in 2026'", [
  {
    from: meetup,
    ago: 8 * D + 4 * H,
    body: "New event from Berlin Systems Programming\n\n'Taming IMAP in 2026' - war stories from building a mail sync engine\nThursday 19:00, c-base\n\n41 attending · 12 spots left",
  },
]);

// A couple of non-inbox fixtures for account 1
addThread(
  1,
  "Re: Conference travel budget",
  [
    {
      from: ana,
      ago: 12 * D + 3 * H,
      body: "Approved - book the flights before prices jump. Keep it under €900 total if you can.",
    },
  ],
  { folder: "done" },
);

addThread(
  1,
  "Welcome to Northbeam - IT onboarding",
  [
    {
      from: { name: "Northbeam IT", email: "it@northbeam.com" },
      ago: 13 * D + 6 * H,
      body: "Your accounts are ready. VPN config attached. Ping #it-help with any issues.",
    },
  ],
  { folder: "done" },
);

addThread(
  1,
  "You've won a $500 Amazon gift card (claim within 24h)",
  [
    {
      from: { name: "Rewards Center", email: "claim@prize-notify.xyz" },
      ago: 2 * D + 2 * H,
      body: "Congratulations! Your email was selected. Click here to claim your $500 gift card before it expires.",
    },
  ],
  { folder: "spam" },
);

addThread(
  1,
  "Old draft: notes to self",
  [
    {
      from: SELF[1],
      ago: 6 * D + 1 * H,
      outgoing: true,
      to: [SELF[1]],
      body: "- ask Marcus about the H-2 storage change\n- benchmark idea: mbox parse throughput vs. buffer size\n- book Lisbon flights",
    },
  ],
  { folder: "drafts" },
);
// mark that message as a draft
threads[threads.length - 1].messages[0].isDraft = true;

addThread(
  1,
  "Fwd: Updated W-8BEN forms",
  [
    {
      from: SELF[1],
      ago: 7 * D + 8 * H,
      outgoing: true,
      to: [marcus],
      body: "Marcus - forwarding the updated forms from finance. Let me know if the treaty section looks right now.",
    },
  ],
  // Followed up after three days with no reply: back in the inbox.
  { folder: "sent", followUpAt: NOW - 4 * D },
);

addThread(
  1,
  "Waiting on Meridian SSO requirements",
  [
    {
      from: mei,
      ago: 4 * D + 4 * H,
      body: "Meridian's IT team said they'd send their SSO requirements doc 'within a week'. Snoozing-worthy - nothing to do until it lands.",
    },
  ],
  { snoozedUntil: NOW + 3 * D },
);

// --- Account 2: personal (bd.chen.dev@gmail.com) -----------------------------

addThread(2, "Re: Lisbon in August - flat swap?", [
  {
    from: sofia,
    ago: 10 * H,
    unread: true,
    body: "Ok so I checked with my landlord and a two-week swap is fine on my end. Your place has AC right? Lisbon in August is no joke.\n\nDates that work for me: Aug 8-22 or Aug 15-29. The flat is 5 min from Anjos metro, third floor, lots of light, one very opinionated cat (comes with the flat, non-negotiable).\n\nSofia",
  },
  {
    from: SELF[2],
    ago: 9 * H,
    outgoing: true,
    to: [sofia],
    body: "AC yes, cat allergy no, so we're good. Aug 8-22 works. What does the cat need besides worship?",
  },
  {
    from: sofia,
    ago: 5 * H,
    unread: true,
    body: "Worship, two meals a day, and he sits on the router when he wants attention - just move him, he's bluffing. I'll write up the full handoff doc. Flights booked?",
  },
]);

addThread(2, "Dad - the greenhouse project", [
  {
    from: dad,
    ago: 1 * D + 4 * H,
    unread: true,
    body: "Started clearing the back plot for the greenhouse. Your mother thinks 8x12 is too big, I think she's wrong, you're the tiebreaker.\n\nAlso the laptop is doing the thing again where the cursor jumps. Bring your little screwdriver kit when you visit.\n\nDad",
  },
]);

addThread(
  2,
  "Your quietloop.dev PR was merged 🎉",
  [
    {
      from: elena,
      ago: 3 * D + 8 * H,
      body: "Merged your fix for the tombstone GC race - nice catch, that one's been haunting us since 0.9.\n\nAdded you to CONTRIBUTORS. If you ever want a tour of the uglier parts of the merge layer, say the word.\n\nElena",
    },
    {
      from: SELF[2],
      ago: 3 * D + 6 * H,
      outgoing: true,
      to: [elena],
      body: "Ha - small world, we may be meeting in a very different context soon. Yes to the tour regardless.",
    },
  ],
  { starred: true },
);

addThread(2, "Léa: atelier photos + September dates", [
  {
    from: lea,
    ago: 2 * D + 6 * H,
    body: "Photos from the atelier open day attached! The chair you helped sand is in picture 3 - it survived, people sat on it, nobody died.\n\nSeptember session dates: 5-6 or 19-20. The 19th weekend we're doing steam bending which you said you wanted to try.\n\nLéa",
    attachments: [
      { name: "atelier-01.jpg", mime: "image/jpeg", size: 3_204_113 },
      { name: "atelier-03.jpg", mime: "image/jpeg", size: 2_988_450 },
    ],
  },
]);

addThread(2, "Ferrous Systems training - invoice + materials", [
  {
    from: dmitri,
    ago: 6 * D + 9 * H,
    body: "Invoice for the async internals training attached, and the materials repo is now public: https://github.com/ferrous-systems/async-internals\n\nYou asked about the waker vtable diagram - slide 40, and yes you can reuse it with attribution.\n\nDmitri",
    attachments: [
      { name: "invoice-2688.pdf", mime: "application/pdf", size: 182_330 },
    ],
  },
]);

addThread(2, "Your Amazon order has shipped: 'USB-C Hub 8-in-1...'", [
  {
    from: amazon,
    ago: 15 * H,
    unread: true,
    body: "Your package is on its way.\n\nOrder #702-4418329-1: USB-C Hub 8-in-1, Anker 65W charger\nArriving: tomorrow by 8pm\n\nTrack your package: https://amazon.com/track",
  },
]);

addThread(2, "Figma: Ana Moreau invited you to 'Slim Email brand exploration'", [
  {
    from: figma,
    ago: 2 * D + 3 * H,
    body: "Ana Moreau (ana@northbeam.com) invited you to edit the file 'Slim Email brand exploration'.\n\nOpen in Figma: https://figma.com/file/abc123",
  },
]);

addThread(2, "Maker Notes #23: shop-made jigs worth the afternoon", [
  {
    from: notion,
    ago: 4 * D + 2 * H,
    body: "Maker Notes #23\n\nThis week: five shop-made jigs that pay for themselves in an afternoon - a crosscut sled with replaceable zero-clearance inserts, a doweling jig from scrap UHMW, and more.\n\nPlus: reader mailbag on flattening slabs without a router sled.",
  },
]);

addThread(2, "Your week 28 streak report", [
  {
    from: duolingo,
    ago: 1 * D + 9 * H,
    body: "Bonjour B.D.!\n\nYou're on a 194-day streak in French. This week: 640 XP, top 3 in your league.\n\nDon't lose your streak - a 5-minute lesson keeps it alive.",
  },
]);

addThread(2, "Your Discover Weekly is ready", [
  {
    from: spotify,
    ago: 2 * D + 11 * H,
    body: "Your Discover Weekly has been updated with 30 new songs picked for you. This week leans heavily on Japanese jazz fusion - someone's been on a Casiopea kick.",
  },
]);

addThread(2, "Hacker Newsletter #741", [
  {
    from: hn,
    ago: 5 * D + 6 * H,
    body: "#741 - This week's favorites:\n\n- Writing an IMAP server from scratch (and regretting it)\n- The economics of undersea cables\n- Show HN: a keyboard-first email client in the terminal\n- Why your CRDT is slow",
  },
]);

addThread(
  2,
  "Reminder: dentist appointment July 15",
  [
    {
      from: { name: "Praxis Dr. Weber", email: "no-reply@doctolib.de" },
      ago: 8 * D + 1 * H,
      body: "This is a reminder of your appointment:\n\nTuesday, July 15, 11:30\nPraxis Dr. Weber, Torstraße 112\n\nPlease reply CANCEL at least 24h ahead if you cannot attend.",
    },
  ],
  { snoozedUntil: NOW + 4 * D },
);

addThread(
  2,
  "Re: telescope - is it still available?",
  [
    {
      from: { name: "Kleinanzeigen User Markus", email: "m.brenner82@web.de" },
      ago: 11 * D + 5 * H,
      body: "Hi, is the Dobsonian still available? Could pick it up Saturday in Pankow. Would you take 240?",
    },
    {
      from: SELF[2],
      ago: 11 * D + 2 * H,
      outgoing: true,
      to: [{ name: "Kleinanzeigen User Markus", email: "m.brenner82@web.de" }],
      body: "Still available. 260 and it's yours, includes both eyepieces. Saturday after 2pm works.",
    },
  ],
  { folder: "done" },
);

addThread(
  2,
  "Photos from Oma's 90th",
  [
    {
      from: { name: "Tante Ines", email: "ines.chen@gmx.de" },
      ago: 12 * D + 7 * H,
      body: "Finally uploaded all the photos from the party: https://photos.app/oma90\n\nThe one of you and Oma arguing about card games is my favorite.",
    },
  ],
  { folder: "done", starred: true },
);

addThread(
  2,
  "URGENT: Your account will be suspended",
  [
    {
      from: { name: "Apple Support", email: "security@appleid-verify.top" },
      ago: 3 * D + 1 * H,
      body: "Dear customer, unusual sign-in activity detected. Verify your Apple ID within 24 hours or your account will be permanently suspended. Click: http://appleid-verify.top/confirm",
    },
  ],
  { folder: "spam" },
);

addThread(
  2,
  "Trip idea: Dolomites hut-to-hut",
  [
    {
      from: SELF[2],
      ago: 5 * D + 3 * H,
      outgoing: true,
      to: [sofia],
      body: "Random idea for late September: Alta Via 1, hut to hut, 6 days. You in? Huts book out by early August so answer fast.",
    },
  ],
  { folder: "sent" },
);

// --- More variety: every common email shape and file type ------------------

const kenji: Address = { name: "Kenji Watanabe", email: "kenji@studio-ma.jp" };
const noor: Address = { name: "Noor Haddad", email: "noor.haddad@northbeam.com" };
const rui: Address = { name: "Rui Costa", email: "rui.costa@imobiliaria-baixa.pt" };
const hana: Address = { name: "Hana Kim", email: "hana.kim@talentbridge.io" };
const people: Address = { name: "Northbeam People", email: "people@northbeam.com" };
const skyway: Address = { name: "Skyway Air", email: "bookings@skyway.air" };
const casaDoRio: Address = { name: "Casa do Rio", email: "reservations@casadorio.pt" };
const fieldnotes: Address = { name: "Fieldnotes Coffee", email: "receipts@fieldnotes.coffee" };
const acme: Address = { name: "Acme", email: "no-reply@acme.dev" };
const nbSecurity: Address = { name: "Northbeam SSO", email: "security@northbeam.com" };
const margins: Address = { name: "Margins Weekly", email: "news@margins.email" };
const linkedin: Address = { name: "LinkedIn", email: "notifications-noreply@linkedin.com" };
const lumen: Address = { name: "Lumen Notes", email: "marketing@lumennotes.app" };

const MIME = {
  pdf: "application/pdf",
  docx: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  xlsx: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
  pptx: "application/vnd.openxmlformats-officedocument.presentationml.presentation",
  png: "image/png",
  jpg: "image/jpeg",
  heic: "image/heic",
  gif: "image/gif",
  svg: "image/svg+xml",
  mp4: "video/mp4",
  mov: "video/quicktime",
  m4a: "audio/mp4",
  zip: "application/zip",
  csv: "text/csv",
  ics: "text/calendar",
  json: "application/json",
  md: "text/markdown",
  eml: "message/rfc822",
  fig: "application/octet-stream",
  gz: "application/gzip",
} as const;

const emailShell = (inner: string, bg = "#f4f4f5") =>
  `<table width="100%" cellpadding="0" cellspacing="0" style="background:${bg};padding:24px 0;font-family:-apple-system,Segoe UI,Helvetica,Arial,sans-serif"><tr><td align="center">` +
  `<table width="560" cellpadding="0" cellspacing="0" style="background:#ffffff;border-radius:12px;overflow:hidden;border:1px solid #e4e4e7">${inner}</table>` +
  `</td></tr></table>`;

addThread(1, "Eng offsite - Sintra, 9-11 Dec (agenda, budget, venue)", [
  {
    from: priya,
    to: [SELF[1], ana, tom, mei],
    cc: [noor],
    ago: 3 * D + 2 * H,
    body: "Hi all,\n\nVenue is signed! Quinta in Sintra, 9-11 December. Agenda draft, budget and venue photos attached.\n\nPlease reply with anything you want on day 2 by Friday.\n\nPriya",
    attachments: [
      { name: "offsite-agenda-v2.docx", mime: MIME.docx, size: 64_220 },
      { name: "offsite-budget.csv", mime: MIME.csv, size: 2_114 },
      { name: "venue-main-room.jpg", mime: MIME.jpg, size: 2_806_331 },
      { name: "venue-garden.jpg", mime: MIME.jpg, size: 3_118_002 },
      { name: "sintra-map.png", mime: MIME.png, size: 512_660 },
    ],
  },
  {
    from: tom,
    to: [priya, SELF[1], ana, mei],
    cc: [noor],
    ago: 3 * D,
    body: "Love it. Can we keep the afternoon of day 2 as a real hack block? Last offsite it got eaten by planning.\n\nAlso two vegetarians and one nut allergy so far.",
  },
  {
    from: mei,
    to: [priya, SELF[1], ana, tom],
    cc: [noor],
    ago: 2 * D + 20 * H,
    body: "Flights: 9 of us fly in, the Lisbon folks take the train. I'm holding seats on the Wednesday morning flights, need names by Thursday.",
  },
  {
    from: ana,
    to: [priya, SELF[1], tom, mei],
    cc: [noor],
    ago: 2 * D + 6 * H,
    body: "+1 to Tom. I'll run the 'three bets' session on day 2 morning. B.D., can you open day 1 with where sync, search and AI stand?",
  },
  {
    from: SELF[1],
    outgoing: true,
    to: [priya, ana, tom, mei],
    cc: [noor],
    ago: 2 * D + 3 * H,
    body: "Yes, I'll take the day 1 opener. 30 minutes, then questions.\n\nPriya, budget looks right. Can we add a small line for the customer panel guests' travel?",
  },
  {
    from: noor,
    to: [SELF[1], priya, ana, tom, mei],
    ago: 5 * H,
    unread: true,
    body: "Finance here: the budget is approved up to 16k including the guest travel line. Please send receipts through the new expense flow (template attached) rather than email.",
    attachments: [{ name: "expense-template-nov.xlsx", mime: MIME.xlsx, size: 22_410 }],
  },
], { starred: true });

addThread(1, "Design crit: Focus layout round 3 (screens + walkthrough)", [
  {
    from: kenji,
    ago: 7 * H,
    unread: true,
    body: "Hi B.D.,\n\nRound 3 is ready. Screens and a 2-minute walkthrough attached, plus the Figma file if you want to poke at the components.\n\nMain changes:\n- Reader opens in place, no page jump\n- Command bar hints fade while you type\n- Calmer empty states\n\nI sent a calendar invite for the crit on Thursday.\n\nKenji",
    attachments: [
      { name: "focus-list-screenshot.png", mime: MIME.png, size: 812_404 },
      { name: "focus-reader-screenshot.png", mime: MIME.png, size: 944_120 },
      { name: "command-bar-mock.png", mime: MIME.png, size: 401_877 },
      { name: "empty-state.svg", mime: MIME.svg, size: 8_204 },
      { name: "walkthrough-round3.mp4", mime: MIME.mp4, size: 18_402_331 },
      { name: "focus-layout-r3.fig", mime: MIME.fig, size: 12_880_100 },
      { name: "crit-notes.md", mime: MIME.md, size: 3_120 },
    ],
  },
]);

addThread(1, "Invitation: Design crit - Focus layout, round 3 @ Thu 3 Dec 15:00", [
  {
    from: kenji,
    ago: 6.5 * H,
    unread: true,
    body: "Kenji Watanabe has invited you to: Design crit - Focus layout, round 3\n\nWhen: Thursday 3 December, 15:00 - 16:00 (CET)\nWhere: https://meet.example.com/crit-3\n\nGoing? Yes - Maybe - No",
    html: emailShell(
      `<tr><td style="padding:24px"><div style="font-size:13px;color:#71717a">Invitation</div>` +
        `<div style="font-size:20px;font-weight:600;color:#18181b;margin:6px 0 16px">Design crit - Focus layout, round 3</div>` +
        `<table cellpadding="6" style="font-size:14px;color:#27272a"><tr><td style="color:#71717a">When</td><td>Thursday 3 December · 15:00 - 16:00 CET</td></tr>` +
        `<tr><td style="color:#71717a">Where</td><td><a href="https://meet.example.com/crit-3">meet.example.com/crit-3</a></td></tr>` +
        `<tr><td style="color:#71717a">Who</td><td>Kenji Watanabe (organizer), B.D. Chen, Ana Moreau</td></tr></table>` +
        `<div style="margin-top:20px"><a href="#" style="display:inline-block;padding:8px 16px;border-radius:8px;background:#6e4fd6;color:#fff;text-decoration:none;margin-right:8px">Yes</a>` +
        `<a href="#" style="display:inline-block;padding:8px 16px;border-radius:8px;border:1px solid #d4d4d8;color:#18181b;text-decoration:none;margin-right:8px">Maybe</a>` +
        `<a href="#" style="display:inline-block;padding:8px 16px;border-radius:8px;border:1px solid #d4d4d8;color:#18181b;text-decoration:none">No</a></div></td></tr>`,
    ),
    attachments: [{ name: "invite.ics", mime: MIME.ics, size: 1_402 }],
  },
]);

addThread(1, "Re: MSA redline v3 - Quietloop", [
  {
    from: marcus,
    ago: 4 * D + 4 * H,
    body: "B.D.,\n\nRedline v3 attached. The two open points are the liability cap (they want 12 months of fees) and the 48h breach notice. I think we can live with both.\n\nSignature page attached separately so you can sign once we agree.\n\nMarcus",
    attachments: [
      { name: "MSA-Quietloop-v3-redline.docx", mime: MIME.docx, size: 188_410 },
      { name: "MSA-signature-page.pdf", mime: MIME.pdf, size: 96_204 },
    ],
  },
  {
    from: SELF[1],
    outgoing: true,
    to: [marcus],
    ago: 4 * D + 1 * H,
    body: "48h is fine, our runbook already says 24h. On the cap: 12 months is OK if the data protection carve-out stays as written.",
  },
  {
    from: marcus,
    ago: 22 * H,
    unread: true,
    body: "Good. They accepted. Please sign the page and send it back to me, not to them.",
  },
]);

addThread(1, "Signed NDA - Meridian Health", [
  {
    from: SELF[1],
    outgoing: true,
    to: [marcus],
    ago: 1 * D + 4 * H,
    body: "Signed copy attached. Countersigned by their CTO this morning.",
    attachments: [{ name: "NDA-Meridian-signed.pdf", mime: MIME.pdf, size: 244_810 }],
  },
], { folder: "sent" });

addThread(1, "Your payslip for November 2026", [
  {
    from: people,
    ago: 1 * D + 9 * H,
    body: "Hi B.D.,\n\nYour November payslip is attached. The password is your employee number.\n\nNorthbeam People",
    attachments: [{ name: "payslip-2026-11.pdf", mime: MIME.pdf, size: 71_330 }],
  },
]);

addThread(1, "New sign-in to Northbeam from Chrome on Windows", [
  {
    from: nbSecurity,
    ago: 9 * H,
    unread: true,
    body: "We noticed a new sign-in to your Northbeam account.\n\nDevice: Chrome on Windows\nLocation: Porto, Portugal (approximate)\nTime: today 02:14 CET\n\nIf this was you, you can ignore this email. If not, reset your password and review your sessions.",
    html: emailShell(
      `<tr><td style="padding:28px"><div style="font-size:18px;font-weight:600;color:#18181b">New sign-in to your account</div>` +
        `<p style="font-size:14px;color:#3f3f46;line-height:1.55">We noticed a new sign-in to <b>bd@northbeam.com</b>.</p>` +
        `<table cellpadding="8" style="width:100%;background:#fafafa;border:1px solid #e4e4e7;border-radius:8px;font-size:14px">` +
        `<tr><td style="color:#71717a;width:110px">Device</td><td>Chrome on Windows</td></tr>` +
        `<tr><td style="color:#71717a">Location</td><td>Porto, Portugal (approximate)</td></tr>` +
        `<tr><td style="color:#71717a">Time</td><td>Today, 02:14 CET</td></tr></table>` +
        `<p style="font-size:14px;color:#3f3f46">If this wasn't you, secure your account now.</p>` +
        `<a href="#" style="display:inline-block;padding:10px 18px;border-radius:8px;background:#dc2626;color:#fff;text-decoration:none;font-size:14px">Review activity</a></td></tr>`,
    ),
  },
]);

addThread(1, "Your Acme verification code: 482913", [
  {
    from: acme,
    ago: 0.05 * H,
    unread: true,
    body: "Your Acme verification code is 482913. It expires in 10 minutes. If you didn't request it, ignore this email.",
    html: emailShell(
      `<tr><td style="padding:32px;text-align:center"><div style="font-size:15px;color:#3f3f46">Your verification code</div>` +
        `<div style="font-size:36px;letter-spacing:8px;font-weight:600;color:#111827;margin:14px 0;font-family:ui-monospace,Menlo,monospace">482913</div>` +
        `<div style="font-size:13px;color:#71717a">Expires in 10 minutes. If you didn't request it, ignore this email.</div></td></tr>`,
    ),
  },
]);

addThread(1, "Quick call about a Staff Platform role?", [
  {
    from: hana,
    ago: 1 * D + 11 * H,
    body: "Hi B.D.,\n\nI'm helping a Series B devtools company hire a Staff Platform Engineer (fully remote, EU hours). Your sync-engine talk at RustConf is exactly the background they want.\n\nOpen to a quick call this week? 20 minutes, no prep.\n\nHana",
  },
]);

addThread(1, "Your data export is ready", [
  {
    from: { name: "Slim Email Cloud", email: "no-reply@comail.app" },
    ago: 2 * D + 1 * H,
    body: "Your export of bd@northbeam.com is ready. It includes a summary and a full database dump. The download link expires in 7 days.",
    attachments: [
      { name: "export-summary.json", mime: MIME.json, size: 1_820 },
      { name: "mailbox-dump.sql.gz", mime: MIME.gz, size: 48_204_110 },
    ],
  },
]);

addThread(1, "Margins Weekly #112: the quiet interface", [
  {
    from: margins,
    ago: 1 * D + 15 * H,
    body: "This week: the quiet interface, why command bars won, and five calm apps worth stealing from.",
    html: emailShell(
      `<tr><td><img src="https://picsum.photos/seed/margins112/560/240" width="560" height="240" alt="" style="display:block;width:100%;height:auto"></td></tr>` +
        `<tr><td style="padding:24px 28px"><div style="font-size:12px;color:#92400e;font-weight:600">MARGINS WEEKLY · #112</div>` +
        `<h1 style="font-size:24px;margin:8px 0 12px;color:#1c1917">The quiet interface</h1>` +
        `<p style="font-size:15px;line-height:1.6;color:#44403c">The best tools of the year shared one trait: they got out of the way. Fewer panels, one column, and a single place to type commands.</p>` +
        `<table width="100%" cellpadding="0" cellspacing="0"><tr>` +
        `<td width="50%" style="padding-right:8px"><img src="https://picsum.photos/seed/margins-a/260/160" width="260" alt="" style="width:100%;border-radius:8px"><div style="font-size:14px;font-weight:600;margin-top:8px">Why command bars won</div></td>` +
        `<td width="50%" style="padding-left:8px"><img src="https://picsum.photos/seed/margins-b/260/160" width="260" alt="" style="width:100%;border-radius:8px"><div style="font-size:14px;font-weight:600;margin-top:8px">Five calm apps</div></td>` +
        `</tr></table><p style="font-size:12px;color:#a8a29e;margin-top:24px">You're receiving this because you subscribed. <a href="https://margins.email/unsubscribe" style="color:#a8a29e">Unsubscribe</a></p></td></tr>`,
      "#fef3c7",
    ),
    listUnsubscribe: "<https://margins.email/unsubscribe?u=bd>",
    listUnsubscribePost: "List-Unsubscribe=One-Click",
  },
]);

addThread(2, "Black Friday: 40% off Lumen Notes Pro, last chance", [
  {
    from: lumen,
    ago: 16 * H,
    body: "Black Friday ends tonight: 40% off Lumen Notes Pro for a year. Sync on every device, unlimited history, AI search.",
    html: emailShell(
      `<tr><td><img src="${mockBanner("lumen-bf", "40% off Pro")}" width="560" alt="" style="display:block;width:100%;height:auto"></td></tr>` +
        `<tr><td style="padding:28px;text-align:center"><h1 style="margin:0 0 10px;font-size:26px;color:#111">Last chance: 40% off</h1>` +
        `<p style="font-size:15px;color:#52525b;line-height:1.6">Sync on every device, unlimited history and AI search. Offer ends at midnight.</p>` +
        `<a href="#" style="display:inline-block;margin-top:8px;padding:12px 26px;border-radius:999px;background:#111;color:#fff;text-decoration:none;font-weight:600">Upgrade for €29/yr</a>` +
        `<p style="font-size:12px;color:#a1a1aa;margin-top:28px"><a href="https://lumennotes.app/unsub" style="color:#a1a1aa">Unsubscribe</a></p></td></tr>`,
    ),
    listUnsubscribe: "<https://lumennotes.app/unsub?id=88>, <mailto:unsub@lumennotes.app>",
  },
]);

addThread(2, "Sofia Lindqvist commented on your post", [
  {
    from: linkedin,
    ago: 10 * H,
    body: "Sofia Lindqvist commented on your post 'What we learned shipping an offline outbox': \"The retry-with-jitter diagram is gold. Sharing with my team.\"",
    html: emailShell(
      `<tr><td style="padding:24px"><table cellpadding="0" cellspacing="0"><tr>` +
        `<td style="vertical-align:top;padding-right:12px"><img src="${mockAvatar("sofia@brightline.se") ?? ""}" width="44" height="44" alt="" style="border-radius:50%"></td>` +
        `<td><div style="font-size:15px;color:#18181b"><b>Sofia Lindqvist</b> commented on your post</div>` +
        `<div style="font-size:14px;color:#52525b;margin-top:6px;line-height:1.5">"The retry-with-jitter diagram is gold. Sharing with my team."</div>` +
        `<a href="#" style="display:inline-block;margin-top:12px;padding:6px 14px;border-radius:999px;border:1px solid #0a66c2;color:#0a66c2;text-decoration:none;font-size:14px">Reply</a></td></tr></table></td></tr>`,
    ),
  },
]);

addThread(2, "Your booking: Lisbon → Porto, SK 417, Fri 11 Dec", [
  {
    from: skyway,
    ago: 1 * D + 18 * H,
    body: "Booking confirmed. Reference K7QX2P.\n\nSK 417 Lisbon (LIS) 18:05 → Porto (OPO) 19:00, Friday 11 December.\nSeat 14A. Cabin bag included.\n\nBoarding pass and itinerary attached.",
    html: emailShell(
      `<tr><td style="background:#0b3d91;color:#fff;padding:18px 24px;font-size:15px;font-weight:600">Skyway Air · Booking confirmed</td></tr>` +
        `<tr><td style="padding:24px"><div style="font-size:13px;color:#71717a">Booking reference</div><div style="font-size:22px;font-weight:600;letter-spacing:2px;font-family:ui-monospace,Menlo,monospace">K7QX2P</div>` +
        `<table width="100%" cellpadding="0" cellspacing="0" style="margin-top:20px;border:1px solid #e4e4e7;border-radius:10px"><tr>` +
        `<td style="padding:16px"><div style="font-size:28px;font-weight:600">LIS</div><div style="font-size:13px;color:#71717a">Lisbon · 18:05</div></td>` +
        `<td style="text-align:center;color:#a1a1aa;font-size:13px">SK 417<br>55 min</td>` +
        `<td style="padding:16px;text-align:right"><div style="font-size:28px;font-weight:600">OPO</div><div style="font-size:13px;color:#71717a">Porto · 19:00</div></td></tr>` +
        `<tr><td colspan="3" style="border-top:1px dashed #d4d4d8;padding:12px 16px;font-size:13px;color:#3f3f46">Fri 11 Dec · Seat 14A · Group 2 · Cabin bag included</td></tr></table></td></tr>`,
    ),
    attachments: [
      { name: "boarding-pass-K7QX2P.pdf", mime: MIME.pdf, size: 128_300 },
      { name: "itinerary.ics", mime: MIME.ics, size: 980 },
    ],
  },
]);

addThread(2, "Reservation confirmed - Casa do Rio, 9-11 Dec", [
  {
    from: casaDoRio,
    ago: 2 * D + 4 * H,
    body: "Olá B.D.,\n\nYour stay is confirmed: 2 nights, 9-11 December, River room with balcony. Check-in from 15:00.\n\nTotal: €418 (paid). Free cancellation until 7 December.",
    html: emailShell(
      `<tr><td><img src="${mockImage("casa-do-rio-room.jpg")}" width="560" alt="" style="display:block;width:100%;height:auto"></td></tr>` +
        `<tr><td style="padding:24px"><h1 style="font-size:20px;margin:0 0 6px">Your stay is confirmed</h1><p style="color:#52525b;font-size:14px;margin:0 0 16px">Casa do Rio · Rua da Alfândega 12, Lisbon</p>` +
        `<table cellpadding="6" style="font-size:14px"><tr><td style="color:#71717a">Check-in</td><td>Wed 9 Dec, from 15:00</td></tr><tr><td style="color:#71717a">Check-out</td><td>Fri 11 Dec, by 11:00</td></tr>` +
        `<tr><td style="color:#71717a">Room</td><td>River room with balcony</td></tr><tr><td style="color:#71717a">Total</td><td><b>€418</b> (paid)</td></tr></table></td></tr>`,
    ),
    attachments: [{ name: "directions-map.png", mime: MIME.png, size: 288_410 }],
  },
]);

addThread(2, "Your receipt from Fieldnotes Coffee", [
  {
    from: fieldnotes,
    ago: 4 * H,
    body: "Thanks for stopping by! Flat white €3.40, Pastel de nata €1.60, Filter beans 250g €9.20. Total €14.20 paid with Visa •••• 4021.",
    html: emailShell(
      `<tr><td style="padding:28px"><div style="font-size:13px;color:#78716c">Fieldnotes Coffee · Rua Nova do Almada 8</div><h1 style="font-size:22px;margin:6px 0 18px">€14.20</h1>` +
        `<table width="100%" cellpadding="6" style="font-size:14px;border-collapse:collapse">` +
        `<tr><td>Flat white</td><td align="right">€3.40</td></tr><tr><td>Pastel de nata</td><td align="right">€1.60</td></tr><tr><td>Filter beans, Ethiopia Guji 250g</td><td align="right">€9.20</td></tr>` +
        `<tr><td style="border-top:1px solid #e7e5e4;font-weight:600">Total</td><td align="right" style="border-top:1px solid #e7e5e4;font-weight:600">€14.20</td></tr></table>` +
        `<p style="font-size:13px;color:#78716c;margin-top:16px">Paid with Visa •••• 4021 · 28 Nov 2026, 09:12</p></td></tr>`,
      "#f5f5f4",
    ),
    attachments: [{ name: "receipt-scan.jpg", mime: MIME.jpg, size: 610_220 }],
  },
]);

addThread(2, "Fwd: Fwd: Lease renewal - 14 Rua das Flores", [
  {
    from: sofia,
    ago: 3 * D + 5 * H,
    body: "Forwarding again because I think it got lost - the landlord's agent needs an answer by the 5th.\n\n---------- Forwarded message ---------\nFrom: B.D. Chen <bd.chen.dev@gmail.com>\nDate: Tue, 17 Nov 2026\nSubject: Fwd: Lease renewal - 14 Rua das Flores\nTo: Sofia Lindqvist <sofia@brightline.se>\n\nCan you check clause 4 before I sign? Rent goes up €60.\n\n---------- Forwarded message ---------\nFrom: Rui Costa <rui.costa@imobiliaria-baixa.pt>\nDate: Mon, 16 Nov 2026\nSubject: Renovação do contrato - Rua das Flores 14\n\nBom dia, segue em anexo a proposta de renovação.",
    attachments: [
      { name: "lease-renewal-2027.pdf", mime: MIME.pdf, size: 402_118 },
      { name: "lease-renewal-2027.docx", mime: MIME.docx, size: 88_002 },
      { name: "original-message.eml", mime: MIME.eml, size: 14_330 },
    ],
  },
  {
    from: rui,
    to: [SELF[2]],
    cc: [sofia],
    ago: 20 * H,
    unread: true,
    body: "Bom dia B.D., any news on the renewal? If it's easier, we can sign digitally.\n\nRui",
  },
]);

addThread(2, "Dad - greenhouse frame is up!", [
  {
    from: dad,
    ago: 1 * D + 2 * H,
    unread: true,
    body: "The frame is up! Your mother says it looks like a bus stop. Voice note attached because typing is slow. Also a video of the door actually closing.\n\nDad",
    attachments: [
      { name: "greenhouse-frame.heic", mime: MIME.heic, size: 2_410_330 },
      { name: "greenhouse-inside.jpg", mime: MIME.jpg, size: 1_904_210 },
      { name: "door-closes.mov", mime: MIME.mov, size: 22_118_400 },
      { name: "voice-note.m4a", mime: MIME.m4a, size: 1_204_880 },
      { name: "tomato-dance.gif", mime: MIME.gif, size: 884_100 },
    ],
  },
]);

addThread(2, "Dolomites: route, huts and gear list", [
  {
    from: sofia,
    ago: 4 * D + 7 * H,
    body: "I'm in!! Route and hut list attached. Gear list is a Numbers file, sorry.\n\nHuts: Lavarella, Lagazuoi, Nuvolau, Coldai, Vazzoler, Pian de Fontana.",
    attachments: [
      { name: "alta-via-1-route-map.png", mime: MIME.png, size: 1_402_330 },
      { name: "lagazuoi-sunrise.jpg", mime: MIME.jpg, size: 4_018_220 },
      { name: "gear-list.numbers", mime: "application/x-iwork-numbers-sffnumbers", size: 302_114 },
      { name: "hut-bookings.zip", mime: MIME.zip, size: 3_880_100 },
    ],
  },
]);

// Complex hand-written threads + ~9 months of generated history.
seedCorpus(addThread, SELF, NOW);

// Bulk senders for the Subscriptions page, filed under Done so the inbox
// stays as it was. Keyed `${accountId}:${sender}`, like the unsubscribes table.
const mockUnsubscribes = new Map<string, { at: number; method: UnsubscribeRecord["method"] }>();

function seedSubscriptions() {
  const bulk = (
    accountId: number,
    from: Address,
    subjects: string[],
    agoDays: number[],
    listUnsubscribe: string,
    oneClick = false,
  ) => {
    agoDays.forEach((ago, i) =>
      addThread(accountId, subjects[i % subjects.length], [{
        from,
        ago: ago * D + 3 * H,
        body: subjects[i % subjects.length],
        listUnsubscribe,
        listUnsubscribePost: oneClick ? "List-Unsubscribe=One-Click" : undefined,
      }], { folder: "done" }),
    );
  };
  bulk(2, { name: "Threadline", email: "notifications@threadline.social" },
    ["You appeared in 9 searches this week", "Sofia and 4 others viewed your profile", "New jobs that match your profile"],
    Array.from({ length: 24 }, (_, i) => i * 1.2),
    "<https://threadline.social/unsub?t=mock>", true);
  bulk(1, { name: "Parcelpass", email: "deals@parcelpass.app" },
    ["Free delivery ends tonight", "Your weekend deals are here", "3 stores near you just joined"],
    [1, 4, 7, 10, 13, 17, 20, 24, 28],
    "<https://parcelpass.app/u/mock>", true);
  bulk(2, { name: "Urbanwear", email: "news@urbanwear.shop" },
    ["New arrivals: winter layers", "Last call: 30% off outerwear"],
    [3, 12, 38, 45],
    "<https://urbanwear.shop/unsubscribe?id=mock>", true);
  bulk(2, { name: "Grubline", email: "offers@grubline.com" },
    ["$5 off your next order", "We miss you"],
    [26, 40, 60],
    "<mailto:unsubscribe@grubline.com>");
  bulk(1, { name: "Fieldnotes", email: "hello@fieldnotes.blog" },
    ["Fieldnotes #41: slow software", "Fieldnotes #40: the case for paper"],
    [13, 20],
    "<https://fieldnotes.blog/unsubscribe>");
  mockUnsubscribes.set("2:news@urbanwear.shop", { at: NOW - 30 * D, method: "oneClick" });
  mockUnsubscribes.set("2:offers@grubline.com", { at: NOW - 25 * D, method: "mailto" });
  mockUnsubscribes.set("1:hello@fieldnotes.blog", { at: NOW - 12 * D, method: "browser" });
}
seedSubscriptions();

// ---------------------------------------------------------------------------

const snippets: Snippet[] = [
  {
    id: 1,
    name: "Intro reply",
    shortcut: "intro",
    subject: null,
    bodyText:
      "Thanks for the intro! Moving you to BCC to spare your inbox.\n\n",
    usageCount: 14,
  },
  {
    id: 2,
    name: "Scheduling",
    shortcut: "sched",
    subject: null,
    bodyText:
      "Happy to find time - here are a few slots that work on my end (CET):\n\n- Tue 10:00–10:30\n- Wed 14:00–15:00\n- Thu 09:30–10:00\n\nIf none work, grab anything here: https://cal.com/bdchen",
    usageCount: 31,
  },
  {
    id: 3,
    name: "Bug report ask",
    shortcut: "repro",
    subject: null,
    bodyText:
      "Thanks for the report. To pin this down, could you send:\n\n1. App version (About screen)\n2. Rough time it happened (with timezone)\n3. The log file from Settings → Diagnostics → Export\n",
    usageCount: 8,
  },
  {
    id: 4,
    name: "Polite decline",
    shortcut: "no",
    subject: null,
    bodyText:
      "Thanks for thinking of me - I have to pass on this one, my plate is full through the quarter. Good luck with it!",
    usageCount: 5,
  },
];

const splits: SplitRule[] = [
  {
    id: 1,
    name: "GitHub",
    position: 0,
    query: { senders: ["@github.com", "@linear.app"] },
  },
  {
    id: 2,
    name: "News",
    position: 1,
    query: {
      isAutomated: true,
      senders: [
        "@substack.com",
        "@news.bloomberg.com",
        "@changelog.com",
        "@hackernewsletter.com",
      ],
    },
  },
];

const labels: Label[] = [
  { id: 1, name: "Work", color: "#2563eb", keyword: "Work", position: 0 },
  {
    id: 2,
    name: "Personal",
    color: "#16a34a",
    keyword: "Personal",
    position: 1,
  },
  {
    id: 3,
    name: "Follow up",
    color: "#d97706",
    keyword: "Follow_up",
    position: 2,
  },
  // System auto-categories (007 migration seeds)
  {
    id: 101,
    name: "Marketing",
    color: "#e0708a",
    keyword: "ComailAutoMarketing",
    position: 1000,
    isAuto: true,
  },
  {
    id: 102,
    name: "News",
    color: "#5b9dd9",
    keyword: "ComailAutoNews",
    position: 1001,
    isAuto: true,
  },
  {
    id: 103,
    name: "Social",
    color: "#7bc47f",
    keyword: "ComailAutoSocial",
    position: 1002,
    isAuto: true,
  },
  {
    id: 104,
    name: "Pitch",
    color: "#c9a04e",
    keyword: "ComailAutoPitch",
    position: 1003,
    isAuto: true,
  },
];

// Seed a few labels onto existing fixtures so chips + filtering demo out of the box.
if (threads[0]) threads[0].labels = [1, 3];
if (threads[1]) threads[1].labels = [2];
if (threads[3]) threads[3].labels = [1];

/** Mirror of the Rust auto-label classifier, enough for demo fixtures. */
function autoLabelOf(t: MockThread): number | null {
  const sender = threadSender(t);
  const email = sender.email.toLowerCase();
  const domain = email.split("@")[1] ?? "";
  const subject = t.subject.toLowerCase();
  if (
    /(linkedin\.com|facebookmail\.com|twitter\.com|x\.com|redditmail\.com|discord)/.test(
      domain,
    )
  )
    return 103;
  if (
    /substack\.com|beehiiv\.com|bloomberg\.com|changelog\.com|hackernewsletter\.com/.test(
      domain,
    ) ||
    /^(news|newsletter|digest|weekly)/.test(email)
  )
    return 102;
  if (
    isAutomatedSender(sender) &&
    (/(% off|sale|last chance|free shipping|discount)/.test(subject) ||
      /^(marketing|promo|offers|deals)/.test(email))
  )
    return 101;
  if (
    !isAutomatedSender(sender) &&
    /(quick call|partnership|sponsor|demo|collab)/.test(subject)
  )
    return 104;
  return null;
}

function applyAutoLabels() {
  for (const t of threads) {
    t.labels = t.labels.filter((id) => id < 100);
    const auto = autoLabelOf(t);
    if (auto != null && t.folder === "inbox") t.labels.push(auto);
  }
}
applyAutoLabels();

const MOCK_AUTOMATION_STOP_WORDS = new Set([
  "about",
  "after",
  "before",
  "email",
  "from",
  "into",
  "matches",
  "message",
  "that",
  "their",
  "then",
  "this",
  "when",
  "with",
  "without",
]);

/** Lightweight stand-in for the remote classifier so automation interactions
 * remain testable in browser mock mode. Production uses the configured model. */
function mockAutomationMatches(
  t: MockThread,
  name: string,
  instruction: string,
  readBody = false,
): boolean {
  // What comail-core shows the model: the newest incoming message's preview
  // (its first 140 characters), or up to 4,000 characters of its text for a
  // rule that reads the full email.
  const newest = [...t.messages].reverse().find((m) => !m.isOutgoing && !m.isDraft);
  const text = (newest?.textBody ?? "").split(/\s+/).join(" ");
  const haystack = [t.subject, threadSender(t).email, text.slice(0, readBody ? 4000 : 140)]
    .join(" ")
    .toLowerCase();
  const terms =
    `${name} ${instruction}`
      .toLowerCase()
      .match(/[a-z0-9]{4,}/g)
      ?.filter((term) => !MOCK_AUTOMATION_STOP_WORDS.has(term)) ?? [];
  return terms.some((term) => haystack.includes(term));
}

function applyMockAutomations() {
  for (const t of threads) {
    t.routedTab = null;
    const incoming = [...t.messages]
      .reverse()
      .find((m) => !m.isOutgoing && !m.isDraft);
    t.messages.forEach((m) => {
      m.localSubjectPrefix = "";
      m.automationNote = null;
    });
    for (const rule of settings.aiAutomationRules.filter((r) => r.enabled)) {
      // Condition first (the rule decision API), then the AI instruction.
      if (rule.condition && !conditionMatches(rule.condition, mockConditionSubject(t)))
        continue;
      if (!rule.condition && !rule.instruction.trim()) continue;
      if (
        rule.instruction.trim() &&
        !mockAutomationMatches(t, rule.name, rule.instruction, rule.readBody === true)
      )
        continue;
      for (const action of rule.actions) {
        switch (action.kind) {
          case "route_to":
            t.routedTab = action.value;
            t.labels = t.labels.filter(
              (id) => !labels.find((label) => label.id === id)?.isAuto,
            );
            if (action.value.startsWith("label:")) {
              const labelId = Number(action.value.slice("label:".length));
              if (Number.isFinite(labelId)) t.labels.push(labelId);
            }
            break;
          case "add_label": {
            const labelId = Number(action.value);
            if (Number.isFinite(labelId) && !t.labels.includes(labelId))
              t.labels.push(labelId);
            break;
          }
          case "remove_label":
            t.labels = t.labels.filter((id) => id !== Number(action.value));
            break;
          case "mark_read":
            t.messages.forEach((m) => (m.isRead = true));
            break;
          case "star":
            t.isStarred = true;
            break;
          case "archive":
            t.folder = "done";
            break;
          case "trash":
            t.folder = "trash";
            break;
          case "subject_prefix":
            if (incoming && action.value)
              incoming.localSubjectPrefix += action.value;
            break;
          case "body_note":
            if (incoming && action.value.trim()) {
              incoming.automationNote = [
                incoming.automationNote,
                action.value.trim(),
              ]
                .filter(Boolean)
                .join("\n\n");
            }
            break;
        }
      }
    }
  }
}

/** Rule ids whose webhook has a token. The demo keeps no token and never
 *  posts anywhere. */
const mockWebhookTokens = new Set<string>();

/** As comail-core's store_settings: a token goes with its rule, or when the
 *  rule's webhook goes to another origin. */
function forgetMockWebhookTokens(before: AiAutomationRule[], after: AiAutomationRule[]) {
  const origin = (rule: AiAutomationRule | undefined) => {
    const hook = rule?.actions.find((x) => x.kind === "webhook");
    return hook ? webhookOrigin(hook.value) : "";
  };
  for (const old of before) {
    if (!old.actions.some((x) => x.kind === "webhook")) continue;
    const was = origin(old);
    if (was === "" || origin(after.find((r) => r.id === old.id)) !== was) {
      mockWebhookTokens.delete(old.id);
    }
  }
}

/** Browser-demo planner for the prompt-first automation editor. The desktop
 * app uses the configured AI model and validates the same structured result. */
function mockPlanAutomation(prompt: string): AiAutomationPlan {
  const lower = prompt.toLowerCase();
  const actions: Array<{
    index: number;
    action: AiAutomationPlan["actions"][number];
  }> = [];
  const issues: string[] = [];
  const add = (
    index: number,
    kind: AiAutomationPlan["actions"][number]["kind"],
    value = "",
  ) => {
    if (
      index >= 0 &&
      !actions.some(
        (item) => item.action.kind === kind && item.action.value === value,
      )
    )
      actions.push({ index, action: { kind, value } });
  };
  const userLabels = labels.filter((label) => !label.isAuto);
  const mentionedLabel = userLabels.find((label) =>
    lower.includes(label.name.toLowerCase()),
  );
  if (/\b(remove|clear)\b[^.]*\blabel\b/.test(lower) && mentionedLabel)
    add(lower.indexOf("remove"), "remove_label", String(mentionedLabel.id));
  else if (/\b(add|apply|append)\b[^.]*\blabel\b/.test(lower) && mentionedLabel)
    add(
      Math.max(
        lower.indexOf("add"),
        lower.indexOf("apply"),
        lower.indexOf("append"),
      ),
      "add_label",
      String(mentionedLabel.id),
    );

  if (/\b(move|route|put)\b[^.]*\bimportant\b/.test(lower))
    add(lower.indexOf("important"), "route_to", "important");
  else if (/\b(move|route|put)\b[^.]*\bother\b/.test(lower))
    add(lower.indexOf("other"), "route_to", "other");
  else {
    const split = splits.find((item) =>
      lower.includes(item.name.toLowerCase()),
    );
    const category = labels.find(
      (label) => label.isAuto && lower.includes(label.name.toLowerCase()),
    );
    if (split && /\b(move|route|put)\b/.test(lower))
      add(
        lower.indexOf(split.name.toLowerCase()),
        "route_to",
        `split:${split.id}`,
      );
    else if (category && /\b(move|route|put)\b/.test(lower))
      add(
        lower.indexOf(category.name.toLowerCase()),
        "route_to",
        `label:${category.id}`,
      );
  }
  if (/\bmark(?: it| them| email| mail)? as read\b|\bmark read\b/.test(lower))
    add(lower.indexOf("mark"), "mark_read");
  if (/\bstar\b/.test(lower)) add(lower.indexOf("star"), "star");
  if (/\barchive\b/.test(lower)) add(lower.indexOf("archive"), "archive");
  if (
    /\b(?:move|moving|send|put)\b[^.]*\btrash\b|\btrash (?:it|them|mail|email)\b/.test(
      lower,
    )
  )
    add(lower.indexOf("trash"), "trash");

  const prefix = /\[[^\]]+\]/.exec(prompt);
  if (prefix && /subject/i.test(prompt))
    add(prefix.index, "subject_prefix", `${prefix[0]} `);
  const bodyNote = /(?:add|append)\s+["“]?(.+?)["”]?\s+to (?:the )?body/i.exec(
    prompt,
  );
  if (bodyNote) add(bodyNote.index, "body_note", bodyNote[1].trim());

  if (
    /\b(forward|reply|send a reply|mark unread|create (?:a )?label|delete permanently)\b/.test(
      lower,
    )
  )
    issues.push(
      "One or more requested actions are not supported by AI automations.",
    );
  if (
    /\blabel\b/.test(lower) &&
    !mentionedLabel &&
    !/marketing|news|social|pitch/.test(lower)
  )
    issues.push("The prompt names a label that does not exist yet.");
  if (actions.length === 0)
    issues.push("The prompt does not contain a supported action.");

  actions.sort((a, b) => a.index - b.index);
  const instruction = prompt
    .split(
      /\b(?:then|and (?:add|apply|move|route|mark|star|archive|trash|append|prefix))\b/i,
    )[0]
    .replace(/^\s*when\s+/i, "")
    .trim();
  if (instruction.length < 5)
    issues.push("The prompt does not contain a clear email match condition.");
  const topic =
    /\b(invoice|receipt|newsletter|promotion|social|pitch|meeting|travel)\b/i.exec(
      prompt,
    )?.[1];
  const name = `${topic ? topic[0].toUpperCase() + topic.slice(1) : "Mail"} automation`;
  return {
    supported: issues.length === 0,
    name,
    instruction,
    actions: actions.map((item) => item.action),
    summary:
      actions.length > 0
        ? `Matches the described mail and runs ${actions.length} action${actions.length === 1 ? "" : "s"}.`
        : "",
    issues,
  };
}

const folders: FolderInfo[] = [
  { id: 1, accountId: 1, imapName: "INBOX", displayName: "INBOX", delimiter: "/", role: "inbox" },
  { id: 2, accountId: 1, imapName: "Archive", displayName: "Archive", delimiter: "/", role: "archive" },
  { id: 3, accountId: 1, imapName: "Sent", displayName: "Sent", delimiter: "/", role: "sent" },
  { id: 4, accountId: 1, imapName: "Drafts", displayName: "Drafts", delimiter: "/", role: "drafts" },
  { id: 5, accountId: 1, imapName: "Trash", displayName: "Trash", delimiter: "/", role: "trash" },
  { id: 6, accountId: 1, imapName: "Spam", displayName: "Spam", delimiter: "/", role: "spam" },
  { id: 7, accountId: 2, imapName: "INBOX", displayName: "INBOX", delimiter: "/", role: "inbox" },
  {
    id: 8,
    accountId: 2,
    imapName: "[Gmail]/All Mail", displayName: "[Gmail]/All Mail",
    delimiter: "/",
    role: "archive",
  },
  {
    id: 9,
    accountId: 2,
    imapName: "[Gmail]/Sent Mail", displayName: "[Gmail]/Sent Mail",
    delimiter: "/",
    role: "sent",
  },
  {
    id: 10,
    accountId: 2,
    imapName: "[Gmail]/Drafts", displayName: "[Gmail]/Drafts",
    delimiter: "/",
    role: "drafts",
  },
  {
    id: 11,
    accountId: 2,
    imapName: "[Gmail]/Trash", displayName: "[Gmail]/Trash",
    delimiter: "/",
    role: "trash",
  },
  {
    id: 12,
    accountId: 2,
    imapName: "[Gmail]/Spam", displayName: "[Gmail]/Spam",
    delimiter: "/",
    role: "spam",
  },
  // User-created folders, incl. a nested tree (no role -> shown in the sidebar).
  { id: 13, accountId: 1, imapName: "Filter out", displayName: "Filter out", delimiter: "/", role: null },
  {
    id: 14,
    accountId: 1,
    imapName: "Filter out/AIRBNB", displayName: "Filter out/AIRBNB",
    delimiter: "/",
    role: null,
  },
  {
    id: 15,
    accountId: 1,
    imapName: "Filter out/TopCV", displayName: "Filter out/TopCV",
    delimiter: "/",
    role: null,
  },
  {
    id: 16,
    accountId: 1,
    imapName: "Filter out/Workflow", displayName: "Filter out/Workflow",
    delimiter: "/",
    role: null,
  },
  { id: 17, accountId: 1, imapName: "Later", displayName: "Later", delimiter: "/", role: null },
  { id: 18, accountId: 2, imapName: "Receipts", displayName: "Receipts", delimiter: "/", role: null },
];

const DEFAULT_MOCK_SETTINGS: Settings = {
  theme: "system",
  accentColor: "violet",
  fontFamily: "",
  zoomPercent: DEFAULT_ZOOM_PERCENT,
  higherDarkContrast: false,
  language: "system",
  calendarWeekStart: "monday",
  inboxUi: "avatar", // the seed ships sender photos; show them
  showSenderPhotos: true,
  showBundles: true,
  tabCounts: "unread",
  inlineBundles: false,
  hideTabsWithBundles: false,
  hideEmptyTabs: [],
  undoSendSeconds: 10,
  openTracking: false,
  loadRemoteImages: false,
  aiBaseUrl: "https://openrouter.ai/api/v1",
  aiZeroRetention: true,
  aiModel: "mock/gpt",
  aiModelInstant: "",
  aiModelCheap: "",
  aiModelIntelligent: "",
  aiTierAsk: "intelligent",
  aiTierDraft: "intelligent",
  aiTierSummarize: "instant",
  aiTierVoice: "cheap",
  googleClientId: "",
  googleClientSecret: "",
  zoomClientId: "mock-zoom-app",
  msClientId: "",
  msClientSecret: "",
  embeddingBackend: "local",
  embeddingModel: "bge-small-en-v1.5",
  aiQuickReplies: true,
  voiceDrafting: false,
  voiceProfile: "",
  voiceLearnedAt: 0,
  meetingNotifyLeadMinutes: 10,
  notificationsEnabled: true,
  notificationScope: "important",
  notificationTabs: [],
  soundEnabled: true,
  sendSoundEnabled: true,
  notificationBodyExcerpt: false,
  copyVerificationCodes: true,
  autoAdvance: true,
  archiveMarksRead: false,
  leaveAfterReply: false,
  selectAdvance: true,
  expandAllMessages: false,
  composeInWindow: false,
  hoverActions: true,
  escToPrimaryTab: true,
  dragSelect: true,
  unsubscribeArchiveOffer: true,
  autoLabelsEnabled: true,
  showGmailLabelTabs: false,
  aiCategorize: false,
  aiCategoryPrompt: "",
  aiAutomationRules: [],
  decisionProvider: "off",
  decisionBaseUrl: "",
  decisionFormat: "openrouter",
  decisionModel: "",
  decisionMinConfidence: 0.6,
  decisionBackups: [],
  decisionUseCategories: true,
  decisionUseRules: true,
  decisionUseSplits: true,
  decisionChatFallback: true,
  aiCategoryDescriptions: {},
  mcpEnabled: false,
  mcpPort: 47823,
  mcpAllowDrafts: true,
  mcpAllowSend: false,
  mcpAllowActions: false,
  mcpAllowPermanentDelete: false,
  mcpAllowSettings: false,
  mcpAllowCalendar: false,
  mcpInstructions: "",
  aiTierCategorize: "instant",
  translateEngine: "llm",
  aiTierTranslate: "intelligent",
  translateTarget: "",
  translateOffer: true,
  translateNever: [],
  groupByDate: true,
  contactSuggestAllAccounts: false,
  dockBadgeEnabled: true,
  dockBadgeSource: "inbox",
  trayBadgeEnabled: true,
  signatures: {},
  signatureList: [],
  signatureDefaults: {},
  accountThemes: {},
  showAccountBadges: true,
  accountMarker: "label",
  dateRegion: "",
  hourCycle: "auto",
  startMinimized: false,
  showMessagePreviews: true,
  accountColors: {},
  accountShortNames: {},
  keyboardShortcuts: {},
};

// Simulate a preconfigured account without retaining the key entered in Settings.
let mockHasAiKey = true;

let settings: Settings = (() => {
  try {
    const raw = localStorage.getItem("comail:mock-settings");
    if (raw)
      return {
        ...DEFAULT_MOCK_SETTINGS,
        ...(JSON.parse(raw) as Partial<Settings>),
      };
  } catch {
    /* ignore */
  }
  return { ...DEFAULT_MOCK_SETTINGS };
})();

// ---------------------------------------------------------------------------
// Calendar events (this week, relative to today)
// ---------------------------------------------------------------------------

const startOfToday = (() => {
  const d = new Date();
  d.setHours(0, 0, 0, 0);
  return d.getTime();
})();

type EventSeed = Omit<
  CalendarEvent,
  | "description"
  | "attendees"
  | "joinUrl"
  | "rsvpStatus"
  | "isLocal"
  | "calendarId"
  | "rrule"
> &
  Partial<CalendarEvent>;

const calendarEvents: CalendarEvent[] = (
  [
    {
      id: id(),
      accountId: 1,
      messageId: null,
      summary: "Team standup",
      location: "Fishbowl",
      organizer: "mei@northbeam.com",
      startsAt: startOfToday + 9.5 * H,
      endsAt: startOfToday + 9.75 * H,
      allDay: false,
      status: "CONFIRMED",
      method: "REQUEST",
    },
    {
      id: id(),
      accountId: 1,
      messageId: null,
      summary: "CRDT walkthrough - Quietloop data room",
      location: "Google Meet",
      organizer: "elena@quietloop.dev",
      joinUrl: "https://meet.google.com/abc-defg-hij",
      attendees: [
        { email: "bd@northbeam.com", name: "Dean", partstat: "NEEDS-ACTION" },
        { email: "elena@quietloop.dev", name: "Elena", partstat: "ACCEPTED" },
      ],
      startsAt: startOfToday + 14 * H,
      endsAt: startOfToday + 15 * H,
      allDay: false,
      status: "CONFIRMED",
      method: "REQUEST",
    },
    {
      id: id(),
      accountId: 1,
      messageId: null,
      summary: "Backend hiring sync",
      location: null,
      organizer: "priya@northbeam.com",
      startsAt: startOfToday + 16 * H,
      endsAt: startOfToday + 16.5 * H,
      allDay: false,
      status: "CANCELLED",
      method: "CANCEL",
    },
    {
      id: id(),
      accountId: 1,
      messageId: null,
      summary: "Infra summit - Berlin",
      location: "CityCube Berlin",
      organizer: null,
      startsAt: startOfToday,
      endsAt: startOfToday + D,
      allDay: true,
      status: "CONFIRMED",
      method: "REQUEST",
    },
    {
      id: id(),
      accountId: 1,
      messageId: null,
      summary: "1:1 with Tom - reconnect gate pairing",
      location: "Hallway room",
      organizer: "tom@northbeam.com",
      startsAt: startOfToday + D + 9.5 * H,
      endsAt: startOfToday + D + 10.5 * H,
      allDay: false,
      status: "CONFIRMED",
      method: "REQUEST",
    },
    {
      id: id(),
      accountId: 1,
      messageId: null,
      summary: "Dinner at Nino's",
      location: "Nino's, near Hauptbahnhof",
      organizer: "jonas.wehrli@helvetic.io",
      startsAt: startOfToday + 2 * D + 19 * H,
      endsAt: startOfToday + 2 * D + 21.5 * H,
      allDay: false,
      status: "CONFIRMED",
      method: "REQUEST",
    },
    {
      id: id(),
      accountId: 2,
      messageId: null,
      summary: "Dentist - Praxis Dr. Weber",
      location: "Torstraße 112",
      organizer: null,
      startsAt: startOfToday + 4 * D + 11.5 * H,
      endsAt: startOfToday + 4 * D + 12 * H,
      allDay: false,
      status: "CONFIRMED",
      method: "REQUEST",
    },
    {
      id: id(),
      accountId: 1,
      messageId: null,
      summary: "Pentest remediation deadline (H-2)",
      location: null,
      organizer: "marcus.bell@atlaslegal.com",
      startsAt: startOfToday + 6 * D,
      endsAt: startOfToday + 7 * D,
      allDay: true,
      status: "CONFIRMED",
      method: "REQUEST",
    },
    {
      id: id(),
      accountId: 1,
      messageId: null,
      summary: "Design review - calendar refresh",
      location: "Studio",
      organizer: "bd@northbeam.com",
      isLocal: true,
      calendarId: 9001,
      startsAt: startOfToday + 10 * H,
      endsAt: startOfToday + 11.5 * H,
      allDay: false,
      status: "CONFIRMED",
      method: "REQUEST",
    },
    {
      id: id(),
      accountId: 1,
      messageId: null,
      summary: "Focus time",
      location: null,
      organizer: "bd@northbeam.com",
      isLocal: true,
      calendarId: 9002,
      startsAt: startOfToday + 10.5 * H,
      endsAt: startOfToday + 12 * H,
      allDay: false,
      status: "CONFIRMED",
      method: "REQUEST",
    },
    {
      id: id(),
      accountId: 1,
      messageId: null,
      summary: "Vendor demo - observability",
      location: "Zoom",
      organizer: "sales@obsly.io",
      joinUrl: "https://zoom.us/j/123456789",
      rsvpStatus: "TENTATIVE",
      calendarId: 9001,
      startsAt: startOfToday + D + 13 * H,
      endsAt: startOfToday + D + 14 * H,
      allDay: false,
      status: "CONFIRMED",
      method: "REQUEST",
    },
    {
      id: id(),
      accountId: 1,
      messageId: null,
      summary: "Quarterly all-hands",
      location: "Main hall",
      organizer: "ceo@northbeam.com",
      rsvpStatus: "DECLINED",
      calendarId: 9001,
      startsAt: startOfToday + 2 * D + 15 * H,
      endsAt: startOfToday + 2 * D + 16 * H,
      allDay: false,
      status: "CONFIRMED",
      method: "REQUEST",
    },
    {
      id: id(),
      accountId: 1,
      messageId: null,
      summary: "Offsite - Lisbon",
      location: "Lisbon",
      organizer: null,
      isLocal: true,
      calendarId: 9002,
      startsAt: startOfToday + D,
      endsAt: startOfToday + 4 * D,
      allDay: true,
      status: "CONFIRMED",
      method: "REQUEST",
    },
  ] satisfies EventSeed[]
).map((e) => ({
  description: null,
  attendees: [],
  joinUrl: null,
  rsvpStatus: null,
  isLocal: false,
  calendarId: null,
  rrule: null,
  ...e,
}));

// Zoom starts connected, so mock mode shows both meeting services.
let zoomConnected = true;
const mockZoomStatus = () => ({
  // Like the app itself, which has no official Zoom app yet.
  builtIn: false,
  configured: !!settings.zoomClientId.trim(),
  connected: zoomConnected && !!settings.zoomClientId.trim(),
  redirectUri: "http://127.0.0.1:47823/",
});
const hostedMeeting = (asked: string | null | undefined) =>
  asked === "teams" || asked === "zoom" ? asked : null;
const mockMeetingLink = (asked: string | null | undefined) =>
  asked === "teams"
    ? `https://teams.microsoft.com/meet/mock${Date.now()}?p=demo`
    : asked === "zoom"
      ? `https://example.zoom.us/j/${Date.now()}`
      : null;

// Connected CalDAV calendars: two seeded so the calendar views show colors
// and the sidebar's calendar list in dev; connect_calendar adds more.
const mockCalendars: Calendar[] = [
  {
    id: 9001,
    accountId: 1,
    url: "https://caldav.example.com/work/",
    displayName: "Work",
    color: "#3b82f6",
    readOnly: false,
    enabled: true,
    isDefault: true,
    lastSyncedAt: null,
  },
  {
    id: 9002,
    accountId: 1,
    url: "https://caldav.example.com/personal/",
    displayName: "Personal",
    color: "#16a34a",
    readOnly: false,
    enabled: true,
    isDefault: false,
    lastSyncedAt: null,
  },
];

// CardDAV contacts (read-only). Starts disconnected; connect_contacts adds a
// server with two address books whose cards feed get_contact_card.
const mockContactServers: ContactServer[] = [];
const mockCards: { book: string; card: ContactCard }[] = [
  {
    book: "Contacts",
    card: {
      name: "Elena Marsh",
      nickname: "Lena",
      org: "Quietloop",
      title: "Founder",
      emails: [
        { email: "elena@quietloop.dev", kind: "work" },
        { email: "elena.marsh@fastmail.com", kind: "home" },
      ],
      phones: [{ number: "+44 20 7946 0958", kind: "cell" }],
      addressBook: "Contacts",
    },
  },
  {
    book: "Contacts",
    card: {
      name: "Sofia Lindqvist",
      nickname: null,
      org: "Brightline",
      title: null,
      emails: [{ email: "sofia@brightline.se", kind: null }],
      phones: [
        { number: "+46 8 123 456 78", kind: "work" },
        { number: "+46 70 123 45 67", kind: "cell" },
      ],
      addressBook: "Contacts",
    },
  },
  {
    book: "Work",
    card: {
      name: "Tom Okafor",
      nickname: null,
      org: "Northbeam",
      title: "Staff engineer",
      emails: [{ email: "tom@northbeam.com", kind: "work" }],
      phones: [],
      addressBook: "Work",
    },
  },
];

function mockCardCount(book: string): number {
  return mockCards.filter((c) => c.book === book).length;
}

// Attach the CRDT walkthrough invite to Elena's "Calendar invite sent"
// message so the thread invite card (RSVP) renders in mock mode.
{
  const invite = calendarEvents.find((e) =>
    e.summary?.startsWith("CRDT walkthrough"),
  );
  const msg = threads
    .flatMap((t) => t.messages)
    .find(
      (m) =>
        m.from.email === elena.email &&
        m.textBody.includes("Calendar invite sent"),
    );
  if (invite && msg) invite.messageId = msg.id;
}

// ---------------------------------------------------------------------------
// Derived views + helpers
// ---------------------------------------------------------------------------

function snippetOf(text: string): string {
  return text.replace(/\s+/g, " ").trim().slice(0, 140);
}

function summarize(t: MockThread): ThreadSummary {
  const acc = accounts.find((a) => a.id === t.accountId);
  const seen = new Set<string>();
  const participants: Address[] = [];
  for (const m of t.messages) {
    for (const a of [m.from, ...m.to]) {
      const k = a.email.toLowerCase();
      if (!seen.has(k)) {
        seen.add(k);
        participants.push(a);
      }
    }
  }
  const nonDraft = t.messages.filter((m) => !m.isDraft);
  const last = t.messages[t.messages.length - 1];
  return {
    id: t.id,
    accountId: t.accountId,
    accountEmail: acc?.email ?? "",
    subject: last ? `${last.localSubjectPrefix}${last.subject}` : t.subject,
    snippet: snippetOf(last?.textBody ?? ""),
    participants,
    lastMessageAt: last?.date ?? 0,
    messageCount: Math.max(nonDraft.length, 1),
    unreadCount: t.messages.filter((m) => !m.isRead && !m.isOutgoing).length,
    isStarred: t.isStarred,
    hasAttachments: t.messages.some((m) => m.attachments.length > 0),
    snoozedUntil: t.snoozedUntil,
    followUpAt: t.followUpAt ?? null,
    followUpDue: followUpDue(t),
    sendFrom: t.messages.filter((m) => m.isDraft).map(sendFromOf).find((from) => from != null) ?? null,
    sendState: t.messages.filter((m) => m.isDraft).map(sendStateOf).find((state) => state != null) ?? null,
    labels: [...t.labels],
  };
}

const sendStateOf = (m: MockMessage): SendState | null => {
  if (!pendingSends.has(m.id)) return null;
  const left = mockLeft(m.id);
  return left === "notSent" ? "not_sent" : left === "unsure" ? "may_still_send" : left ? "unconfirmed" : "queued";
};

const sendFromOf = (m: MockMessage) =>
  pendingSends.has(m.id) && (mockLeft(m.id) ?? "server") === "server" ? mockSendFrom(m.id) : null;

/** A follow-up reminder came due with no reply since it was set. */
function followUpDue(t: MockThread): boolean {
  if (t.followUpAt == null || t.followUpAt > Date.now()) return false;
  const last = [...t.messages].reverse().find((m) => !m.isDraft);
  return last?.isOutgoing === true;
}

function toDetail(m: MockMessage): MessageDetail {
  return {
    replyTo: m.replyTo ?? [],
    id: m.id,
    threadId: m.threadId,
    accountId: m.accountId,
    from: m.from,
    to: m.to,
    cc: m.cc,
    subject: `${m.localSubjectPrefix}${m.subject}`,
    date: m.date,
    isRead: m.isRead,
    isStarred: m.isStarred,
    isDraft: m.isDraft,
    sendState: sendStateOf(m),
    sendError: null,
    sendAt: pendingSends.get(m.id)?.dispatchAt ?? null,
    sendFrom: sendFromOf(m),
    isOutgoing: m.isOutgoing,
    snippet: snippetOf(m.textBody),
    bodyState: "cached",
    textBody: m.textBody,
    htmlBody: m.htmlBody,
    automationNote: m.automationNote,
    opens: m.opens ?? null,
    attachments: m.attachments,
    listUnsubscribe: m.listUnsubscribe,
    listUnsubscribePost: m.listUnsubscribePost,
    via: m.via,
  };
}

function threadSender(t: MockThread): Address {
  const incoming = t.messages.filter((m) => !m.isOutgoing);
  return (incoming[incoming.length - 1] ?? t.messages[t.messages.length - 1])
    .from;
}

/** Split gate + AI check, mirroring Rust `decide::gate` / `decide_with_answers`. */
function mockSplitPasses(t: MockThread, rule: SplitRule): boolean {
  const cond = rule.condition ?? queryToCondition(rule.query);
  const gate = isMatchable(cond)
    ? conditionMatches(cond, mockConditionSubject(t))
    : !!rule.ai;
  if (!gate) return false;
  return rule.ai ? mockAutomationMatches(t, rule.name, rule.ai.instruction) : true;
}

function matchesSplitRule(t: MockThread, rule: SplitRule): boolean {
  if (rule.condition || rule.ai) return mockSplitPasses(t, rule);
  const sender = threadSender(t);
  const email = sender.email.toLowerCase();
  const q = rule.query;
  if (
    q.senders?.some(
      (s) => email.endsWith(s.toLowerCase()) || email === s.toLowerCase(),
    )
  )
    return true;
  if (
    q.subjectContains?.some((s) =>
      t.subject.toLowerCase().includes(s.toLowerCase()),
    )
  )
    return true;
  if (q.labels?.some((id) => t.labels.includes(id))) return true;
  if (q.isAutomated && isAutomatedSender(sender)) return true;
  return false;
}

function matchesAnyCustomSplit(t: MockThread): boolean {
  if (t.routedTab?.startsWith("split:")) return true;
  return splits.some((r) => matchesSplitRule(t, r));
}

/**
 * splitId convention (mock + suggested for Rust):
 *   -1 = implicit "Important" (not automated, not matched by any custom split)
 *   -2 = implicit "Other" (automated, not matched by any custom split)
 *   >0 = custom SplitRule id
 *   null/undefined = whole view, no split filtering
 */
function inSplit(t: MockThread, splitId: number | null | undefined): boolean {
  if (splitId == null) return true;
  // A due follow-up sits under Important, as in the core.
  if (followUpDue(t) && t.folder !== "inbox") return splitId === -1;
  if (splitId > 0) {
    if (t.routedTab != null) return t.routedTab === `split:${splitId}`;
    const rule = splits.find((r) => r.id === splitId);
    return rule ? matchesSplitRule(t, rule) : false;
  }
  if (t.routedTab === "important") return splitId === -1;
  if (t.routedTab === "other") return splitId === -2;
  if (t.routedTab?.startsWith("label:")) return false;
  if (matchesAnyCustomSplit(t)) return false;
  const automated = isAutomatedSender(threadSender(t));
  return splitId === -1 ? !automated : automated;
}

function inView(t: MockThread, view: View): boolean {
  const snoozed = t.snoozedUntil != null && t.snoozedUntil > Date.now();
  switch (view) {
    case "inbox":
      return (t.folder === "inbox" || followUpDue(t)) && !snoozed;
    case "starred":
      return t.isStarred && t.folder !== "trash" && t.folder !== "spam";
    case "snoozed":
      return snoozed && t.folder !== "trash" && t.folder !== "spam";
    case "sent":
      return (
        t.messages.some((m) => m.isOutgoing && !m.isDraft) &&
        t.folder !== "trash" &&
        t.folder !== "spam"
      );
    case "drafts":
      // A reply draft shares its conversation with the original inbox or sent message.
      return t.folder !== "trash" && t.folder !== "spam" && t.messages.some((m) => m.isDraft);
    case "aside":
      return t.folder !== "trash" && (t.snoozedUntil ?? 0) >= 32_503_680_000_000;
    case "outbox":
      return t.folder !== "trash" && t.messages.some((m) => m.isDraft && pendingSends.has(m.id));
    case "done":
      return t.folder === "done";
    case "trash":
      return t.folder === "trash";
    case "spam":
      return t.folder === "spam";
    case "all":
      return t.folder !== "trash" && t.folder !== "spam";
  }
}

function delay<T>(v: T, ms = 25 + Math.random() * 45): Promise<T> {
  return new Promise((resolve) => setTimeout(() => resolve(v), ms));
}

// Demo data folder: moves are only recorded (the real one runs at relaunch).
const MOCK_DEFAULT_DATA_DIR = "/Users/demo/Library/Application Support/comail";
let mockDataLocation: DataLocationReport = {
  defaultDir: MOCK_DEFAULT_DATA_DIR,
  dataDir: MOCK_DEFAULT_DATA_DIR,
  configuredDir: null,
  pendingMove: null,
  notice: null,
};

function mockDataTarget(path: string | null): DataTargetCheck {
  if (path === null || path === mockDataLocation.defaultDir) {
    if (mockDataLocation.dataDir === mockDataLocation.defaultDir) {
      throw mockError("other", "comail already uses this folder", "data_location_same");
    }
    return { target: mockDataLocation.defaultDir, isDefault: true, mode: "copy" };
  }
  if (path === mockDataLocation.dataDir) {
    throw mockError("other", "comail already uses this folder", "data_location_same");
  }
  const target = path.endsWith("/comail") ? path : `${path.replace(/\/+$/, "")}/comail`;
  return { target, isDefault: false, mode: "copy" };
}

// ---------------------------------------------------------------------------
// Mutations, undo log, send queue
// ---------------------------------------------------------------------------

interface UndoEntry {
  actionIds: number[];
  restore: () => void;
}
const undoLog: UndoEntry[] = [];

function snapshotThreads(ids: number[]): () => void {
  const snaps = ids
    .map((tid) => threads.find((t) => t.id === tid))
    .filter((t): t is MockThread => !!t)
    .map((t) => ({
      t,
      folder: t.folder,
      customFolderId: t.customFolderId,
      isStarred: t.isStarred,
      snoozedUntil: t.snoozedUntil,
      followUpAt: t.followUpAt,
      labels: [...t.labels],
      routedTab: t.routedTab,
      read: t.messages.map((m) => m.isRead),
    }));
  return () => {
    for (const s of snaps) {
      s.t.folder = s.folder;
      s.t.customFolderId = s.customFolderId;
      s.t.isStarred = s.isStarred;
      s.t.snoozedUntil = s.snoozedUntil;
      s.t.followUpAt = s.followUpAt;
      s.t.labels = [...s.labels];
      s.t.routedTab = s.routedTab;
      s.t.messages.forEach((m, i) => (m.isRead = s.read[i] ?? m.isRead));
    }
  };
}

const queuedDeletions = new Map<number, number[]>();

/** A category while category tabs are on: its label files a thread under
 *  that inbox tab, as in the core. */
function isTabLabel(labelId: number | undefined): boolean {
  return (
    labelId != null &&
    settings.autoLabelsEnabled &&
    labels.some((l) => l.id === labelId && l.isAuto)
  );
}

function performAction(args: PerformActionArgs): ActionResult {
  if (args.kind === "delete_permanently") {
    const selected = [...new Set(args.threadIds)];
    if (!selected.length || selected.some((tid) => !queuedDeletions.has(tid) && !threads.some((t) => t.id === tid && t.folder === "trash"))) {
      throw new Error("Only conversations in Trash can be permanently deleted");
    }
    const actionIds = selected.flatMap((tid) => {
      const existing = queuedDeletions.get(tid);
      if (existing) return existing;
      const index = threads.findIndex((t) => t.id === tid);
      // Mock fixtures have one folder per thread. Hide its Trash messages at
      // enqueue, but emit server completion separately, just like the queue.
      const ids = threads[index].messages.map(() => id());
      queuedDeletions.set(tid, ids);
      threads.splice(index, 1);
      for (const actionId of ids) {
        const emit = (state: "pending" | "inflight" | "done") =>
          emitMockEvent("action:state", { actionId, kind: "delete_permanently", state, error: null });
        emit("pending");
        setTimeout(() => emit("inflight"), 100);
        setTimeout(() => emit("done"), 250);
      }
      return ids;
    });
    return { actionIds };
  }
  const moveTargets = new Map<number, FolderInfo>();
  if (args.kind === "move") {
    const selected = folders.find((f) => f.id === args.params?.targetFolderId);
    const targets = args.threadIds.map((tid) => threads.find((t) => t.id === tid));
    if (!selected || !targets.some((t) => t?.accountId === selected.accountId)) {
      throw mockError("action_rejected", "Invalid destination folder", "move_destination_unavailable");
    }
    for (const thread of targets) {
      const dest = thread && moveDestination(folders, selected, thread.accountId);
      if (!thread || !dest) {
        throw mockError("action_rejected", "Choose a folder available in every selected account", "move_destination_unavailable");
      }
      moveTargets.set(thread.id, dest);
    }
  }
  const restore = snapshotThreads(args.threadIds);
  const actionIds = args.threadIds.map(() => id());
  for (const tid of args.threadIds) {
    const t = threads.find((x) => x.id === tid);
    if (!t) continue;
    if (["archive", "unarchive", "trash", "spam", "not_spam", "move"].includes(args.kind)) t.customFolderId = null;
    switch (args.kind) {
      case "mark_read":
        t.messages.forEach((m) => (m.isRead = true));
        break;
      case "mark_unread": {
        const lastIn =
          [...t.messages].reverse().find((m) => !m.isOutgoing) ??
          t.messages[t.messages.length - 1];
        if (lastIn) lastIn.isRead = false;
        break;
      }
      case "star":
        t.isStarred = true;
        break;
      case "unstar":
        t.isStarred = false;
        break;
      case "archive":
        // A thread back only for its follow-up just drops the reminder.
        if (t.folder !== "inbox" && followUpDue(t)) {
          t.followUpAt = null;
          break;
        }
        t.folder = "done";
        t.snoozedUntil = null;
        // A reminder still waiting survives Send & Done; a due one is dealt with.
        if (followUpDue(t)) t.followUpAt = null;
        break;
      case "unarchive":
        t.folder = "inbox";
        break;
      case "trash":
        t.folder = "trash";
        t.snoozedUntil = null;
        break;
      case "spam":
        t.folder = "spam";
        break;
      case "not_spam":
        t.folder = "inbox";
        break;
      case "snooze":
        t.snoozedUntil = args.params?.wakeAt ?? Date.now() + D;
        if (t.folder !== "inbox") t.folder = "inbox";
        break;
      case "unsnooze":
        t.snoozedUntil = null;
        break;
      case "move": {
        const dest = moveTargets.get(tid)!;
        t.customFolderId = dest.role == null ? dest.id : null;
        t.folder = dest.role == null ? "custom" : dest.role === "archive" ? "done" : dest.role as Folder;
        break;
      }
      case "add_label":
        if (
          args.params?.labelId != null &&
          !t.labels.includes(args.params.labelId)
        ) {
          t.labels = [...t.labels, args.params.labelId];
        }
        // A category is an inbox tab: its label files the thread there.
        if (isTabLabel(args.params?.labelId)) {
          const tab = args.params!.labelId!;
          t.routedTab = `label:${tab}`;
          t.labels = t.labels.filter((l) => l === tab || !isTabLabel(l));
        }
        break;
      case "remove_label":
        if (args.params?.labelId != null) {
          t.labels = t.labels.filter((l) => l !== args.params!.labelId);
          if (t.routedTab === `label:${args.params.labelId}`) t.routedTab = null;
        }
        break;
    }
  }
  undoLog.push({ actionIds, restore });
  return { actionIds };
}

interface PendingSend {
  actionId: number;
  draftId: number;
  dispatchAt: number;
  timer: ReturnType<typeof setTimeout>;
}
const pendingSends = new Map<number, PendingSend>();

setMockScheduleExample((subject) => {
  const body = "Hi Ana,\n\nHere it is. Tell me if I missed anything.";
  const { draftId } = saveDraft({
    draftId: null, mode: "new", accountId: accounts[0].id,
    to: [{ name: "Ana Moreau", email: "ana@example.org" }], cc: [], bcc: [],
    subject, bodyHtml: `<p>${body.replace(/\n\n/g, "</p><p>")}</p>`, bodyText: body,
    inReplyToMessageId: null, attachments: [],
  });
  const dispatchAt = Date.now() + 26 * 3_600_000;
  pendingSends.set(draftId, { actionId: id(), draftId, dispatchAt, timer: setTimeout(() => {}, 0) });
  return draftId;
});

interface DraftLoc {
  threadId: number;
  messageId: number;
}
const draftIndex = new Map<number, DraftLoc>();
const draftArgsById = new Map<number, SaveDraftArgs>();

function saveDraft(args: SaveDraftArgs): { draftId: number } {
  const account = accounts.find((account) => account.id === args.accountId);
  if (!account) throw new Error("Account not found");

  const saved = args.draftId == null ? undefined : getEditableDraft(args.draftId);
  const parentId = saved?.inReplyToMessageId ?? args.inReplyToMessageId;
  const location = args.draftId == null ? undefined : draftIndex.get(args.draftId);
  const oldThread = threads.find((t) => t.id === location?.threadId);
  let msg = oldThread?.messages.find((m) => m.id === args.draftId);
  let thread = oldThread?.accountId === args.accountId
    ? oldThread
    : threads.find((t) =>
        t.accountId === args.accountId && t.messages.some((m) => m.id === parentId),
      );

  if (!thread) {
    thread = {
      id: id(),
      accountId: args.accountId,
      subject: args.subject || "(no subject)",
      folder: "drafts",
      isStarred: false,
      snoozedUntil: null,
      labels: [],
      routedTab: null,
      messages: [],
    };
    threads.push(thread);
  }
  const from = { name: account.displayName, email: account.email };
  if (!msg) {
    msg = {
      id: id(),
      threadId: thread.id,
      accountId: args.accountId,
      from,
      to: args.to,
      cc: args.cc,
      subject: args.subject || thread.subject,
      date: Date.now(),
      isRead: true,
      isStarred: false,
      isDraft: true,
      isOutgoing: true,
      textBody: args.bodyText,
      htmlBody: args.bodyHtml ?? null,
      localSubjectPrefix: "",
      automationNote: null,
      attachments: [],
      listUnsubscribe: null,
      listUnsubscribePost: null,
      via: null,
    };
  } else {
    msg.to = args.to;
    msg.cc = args.cc;
    msg.subject = args.subject || msg.subject;
    msg.textBody = args.bodyText;
    msg.htmlBody = args.bodyHtml ?? null;
    msg.date = Date.now();
    if (thread.folder === "drafts")
      thread.subject = args.subject || thread.subject;
  }
  if (thread !== oldThread) {
    if (oldThread) {
      oldThread.messages = oldThread.messages.filter((m) => m !== msg);
      if (oldThread.messages.length === 0) threads.splice(threads.indexOf(oldThread), 1);
    }
    thread.messages.push(msg);
  }
  msg.threadId = thread.id;
  msg.accountId = account.id;
  msg.from = from;
  draftIndex.set(msg.id, { threadId: thread.id, messageId: msg.id });
  // Staged files replace the draft's attachment set on every save.
  msg.attachments = (args.attachments ?? []).map((a) => ({
    id: id(),
    filename: a.filename,
    mimeType: null,
    size: null,
    isInline: false,
  }));
  draftArgsById.set(msg.id, {
    ...args,
    trackOpens: args.trackOpens === undefined ? saved?.trackOpens : args.trackOpens,
    draftId: msg.id,
    mode: saved?.mode ?? args.mode,
    inReplyToMessageId: parentId,
    to: [...args.to],
    cc: [...args.cc],
    bcc: [...args.bcc],
    attachments: [...(args.attachments ?? [])],
  });
  return { draftId: msg.id };
}

function getDraft(draftId: number): SaveDraftArgs {
  for (const thread of threads) {
    const msg = thread.messages.find((m) => m.id === draftId && m.isDraft);
    if (!msg) continue;
    const saved = draftArgsById.get(draftId);
    if (saved) return saved;
    const args: SaveDraftArgs = {
      draftId,
      accountId: msg.accountId,
      to: [...msg.to],
      cc: [...msg.cc],
      bcc: [],
      subject: msg.subject,
      bodyText: msg.textBody,
      bodyHtml: msg.htmlBody,
      mode: "new",
      inReplyToMessageId: null,
      attachments: [],
    };
    draftIndex.set(draftId, { threadId: thread.id, messageId: draftId });
    draftArgsById.set(draftId, args);
    return args;
  }
  throw new Error(`Draft ${draftId} not found`);
}

function getEditableDraft(draftId: number): SaveDraftArgs {
  const draft = getDraft(draftId);
  if (pendingSends.has(draftId)) throw new Error("Draft already queued");
  return draft;
}

function dispatchSend(draftId: number) {
  const loc = draftIndex.get(draftId);
  if (!loc) return;
  const t = threads.find((x) => x.id === loc.threadId);
  const m = t?.messages.find((x) => x.id === loc.messageId);
  if (!t || !m) return;
  const tracked = draftArgsById.get(draftId)?.trackOpens ?? settings.openTracking;
  if (tracked && m.htmlBody && mockOpenTracking().available) m.opens = { first: null, last: null, count: 0 };
  m.isDraft = false;
  m.date = Date.now();
  if (t.folder === "drafts") t.folder = "sent";
  draftIndex.delete(draftId);
  draftArgsById.delete(draftId);
}

function deleteDraft(draftId: number) {
  const queued = pendingSends.get(draftId);
  if (queued) {
    clearTimeout(queued.timer);
    pendingSends.delete(draftId);
  }
  const loc =
    draftIndex.get(draftId) ??
    threads
      .map((thread) => ({
        thread,
        message: thread.messages.find((message) => message.id === draftId && message.isDraft),
      }))
      .filter(({ message }) => message != null)
      .map(({ thread, message }) => ({ threadId: thread.id, messageId: message!.id }))[0];
  if (!loc) return;
  const t = threads.find((x) => x.id === loc.threadId);
  if (t) {
    t.messages = t.messages.filter((m) => m.id !== loc.messageId);
    if (t.messages.length === 0) {
      const i = threads.indexOf(t);
      if (i >= 0) threads.splice(i, 1);
    }
  }
  draftIndex.delete(draftId);
  draftArgsById.delete(draftId);
}

// ---------------------------------------------------------------------------
// Search
// ---------------------------------------------------------------------------

function searchThreads(args: SearchArgs): ThreadSummary[] {
  const limit = args.limit ?? 50;
  let unreadOnly = false;
  let starredOnly = false;
  let attachOnly = false;
  let fromFilter: string | null = null;
  let viewFilter: View | null = null;
  let sortOrder: "newest" | "oldest" = "newest";
  let afterDate: number | null = null;
  let beforeDate: number | null = null;
  const terms: string[] = [];
  const fieldFilters: FieldFilter[] = [];
  // `label:` values resolved to ids by folded name (or a unique prefix);
  // -1 for an unknown label, which matches nothing.
  const labelIds: number[] = [];

  for (const tok of tokenizeQuery(args.query)) {
    const lower = tok.toLowerCase();
    if (lower.startsWith("subject:") || lower.startsWith("body:")) {
      // Field phrase, e.g. subject:"quarterly report". A leading `!` forces
      // case-insensitive (the default) and `!!` forces case-sensitive; the
      // value may be quoted to hold spaces. Slice from `tok`, not `lower`, so
      // case-sensitive matches keep the original casing.
      const field: "subject" | "body" = lower.startsWith("subject:")
        ? "subject"
        : "body";
      let rest = tok.slice(field.length + 1);
      let caseSensitive = false;
      if (rest.startsWith("!!")) {
        caseSensitive = true;
        rest = rest.slice(2);
      } else if (rest.startsWith("!")) {
        rest = rest.slice(1);
      }
      const phrase = stripQuotes(rest);
      if (phrase) fieldFilters.push({ field, phrase, caseSensitive });
    } else if (lower.startsWith("label:")) {
      const want = foldText(stripQuotes(tok.slice(6))).replace(/[^a-z0-9]/g, "");
      if (want) {
        const key = (n: string) => foldText(n).replace(/[^a-z0-9]/g, "");
        const exactLabel = labels.find((l) => key(l.name) === want);
        const prefixed = labels.filter((l) => key(l.name).startsWith(want));
        labelIds.push(exactLabel?.id ?? (prefixed.length === 1 ? prefixed[0].id : -1));
      }
    } else if (lower.startsWith("from:")) fromFilter = lower.slice(5);
    else if (lower === "is:unread") unreadOnly = true;
    else if (lower === "is:starred") starredOnly = true;
    else if (lower === "has:attachment") attachOnly = true;
    else if (lower.startsWith("in:")) {
      const v = lower.slice(3);
      const map: Record<string, View> = {
        inbox: "inbox",
        starred: "starred",
        snoozed: "snoozed",
        sent: "sent",
        drafts: "drafts",
        done: "done",
        archive: "done",
        trash: "trash",
        spam: "spam",
        all: "all",
      };
      viewFilter = map[v] ?? null;
    } else if (lower.startsWith("sort:")) {
      const v = lower.slice(5);
      if (v === "oldest" || v === "asc" || v === "old") sortOrder = "oldest";
      else if (v === "newest" || v === "latest" || v === "desc" || v === "new")
        sortOrder = "newest";
    } else if (lower.startsWith("last:")) {
      const ms = parseRelative(lower.slice(5));
      if (ms != null) afterDate = Date.now() - ms;
    } else if (lower.startsWith("after:")) {
      const d = parseDay(lower.slice(6));
      if (d != null) afterDate = d;
    } else if (lower.startsWith("before:")) {
      const d = parseDay(lower.slice(7));
      if (d != null) beforeDate = d + DAY_MS;
    } else if (lower.startsWith("between:")) {
      const [a0, b0] = lower.slice(8).split(":");
      const start = parseDay(a0 ?? "");
      const end = parseDay(b0 ?? "");
      if (start != null) afterDate = start;
      if (end != null) beforeDate = end + DAY_MS;
    } else terms.push(foldText(stripQuotes(tok)));
  }

  // Two tiers, like the backend: threads matching every term win; when none
  // do, fall back to threads matching any term.
  const exact: ThreadSummary[] = [];
  const loose: ThreadSummary[] = [];
  const dir = sortOrder === "oldest" ? -1 : 1;
  const sorted = [...threads].sort(
    (a, b) =>
      dir *
      ((b.messages[b.messages.length - 1]?.date ?? 0) -
        (a.messages[a.messages.length - 1]?.date ?? 0)),
  );
  for (const t of sorted) {
    if (exact.length >= limit) break;
    if (args.accountId != null && t.accountId !== args.accountId) continue;
    if (viewFilter && !inView(t, viewFilter)) continue;
    if (!viewFilter && (t.folder === "trash" || t.folder === "spam")) continue;
    const lastDate = t.messages[t.messages.length - 1]?.date ?? 0;
    if (afterDate != null && lastDate < afterDate) continue;
    if (beforeDate != null && lastDate >= beforeDate) continue;
    const s = summarize(t);
    if (unreadOnly && s.unreadCount === 0) continue;
    if (starredOnly && !s.isStarred) continue;
    if (attachOnly && !s.hasAttachments) continue;
    if (!labelIds.every((id) => s.labels.includes(id))) continue;
    if (fromFilter) {
      const hit = t.messages.some(
        (m) =>
          m.from.email.toLowerCase().includes(fromFilter!) ||
          (m.from.name ?? "").toLowerCase().includes(fromFilter!),
      );
      if (!hit) continue;
    }
    if (fieldFilters.length > 0) {
      const subject = t.subject;
      const body = t.messages.map((m) => m.textBody).join("\n");
      const ok = fieldFilters.every((f) => {
        const hay = f.field === "subject" ? subject : body;
        return f.caseSensitive
          ? hay.includes(f.phrase)
          : foldText(hay).includes(foldText(f.phrase));
      });
      if (!ok) continue;
    }
    if (terms.length > 0) {
      const folded = foldText(
        [
          t.subject,
          ...t.messages.map((m) => m.textBody),
          ...t.messages.map((m) => `${m.from.name ?? ""} ${m.from.email}`),
        ].join("\n"),
      );
      if (!terms.every((term) => folded.includes(term))) {
        if (loose.length < limit && terms.some((term) => folded.includes(term)))
          loose.push(s);
        continue;
      }
    }
    exact.push(s);
  }
  return exact.length > 0 ? exact : loose;
}

/** The `search` command's response: ranked threads plus why each matched
 *  and the parsed query. Mirrors comail-core's tiers at mock fidelity. */
function mockSearchResults(args: SearchArgs): SearchResults {
  const threadsOut = searchThreads(args);
  const explain = mockExplain(args.query);
  const terms = explain.terms.map(foldText);
  const hits = threadsOut.map((t): SearchHit => {
    if (terms.length === 0) return { threadId: t.id, tier: 1, reason: "filter" };
    const subject = foldText(t.subject);
    if (terms.every((term) => subject.includes(term)))
      return { threadId: t.id, tier: 1, reason: "subject" };
    const from = foldText(t.participants.map((p) => `${p.name ?? ""} ${p.email}`).join(" "));
    if (terms.every((term) => from.includes(term)))
      return { threadId: t.id, tier: 1, reason: "sender" };
    const all = foldText(`${t.subject} ${t.snippet}`);
    return terms.every((term) => all.includes(term))
      ? { threadId: t.id, tier: 3, reason: "content" }
      : { threadId: t.id, tier: 4, reason: "partial" };
  });
  const order = [...hits.keys()].sort((x, y) => hits[x].tier - hits[y].tier);
  return {
    threads: order.map((i) => threadsOut[i]),
    hits: order.map((i) => hits[i]),
    explain,
  };
}

const MOCK_OPERATORS = [
  "from", "to", "label", "in", "is", "has", "subject", "body", "exclude",
  "after", "before", "between", "last", "older_than", "sort",
];

/** Mock `explain_search`: chips for recognised operators, a warning for a
 *  misspelt one (one edit away, e.g. `lable:`) or an unknown label. */
function mockExplain(query: string): SearchExplain {
  const out: SearchExplain = {
    chips: [],
    warnings: [],
    terms: [],
    afterMs: null,
    beforeMs: null,
    sort: "relevance",
  };
  const re = /(-?)([A-Za-z_]+:)?("([^"]*)"?|\S+)?/g;
  for (const m of query.matchAll(re)) {
    const raw = m[0];
    if (!raw.trim()) continue;
    const start = m.index ?? 0;
    const end = start + raw.length;
    const key = (m[2] ?? "").slice(0, -1).toLowerCase();
    const value = m[4] ?? m[3] ?? "";
    if (m[1] && !key) {
      if (value) out.chips.push({ kind: "exclude", value, start, end });
      continue;
    }
    if (!key) {
      if (value) out.terms.push(value.toLowerCase());
      continue;
    }
    if (!value) continue;
    const kind = key === "newer_than" ? "last" : key;
    if (MOCK_OPERATORS.includes(kind)) {
      if (kind === "label") {
        const want = foldText(value).replace(/[^a-z0-9]/g, "");
        const hit = labels.find((l) => foldText(l.name).replace(/[^a-z0-9]/g, "").startsWith(want));
        if (!hit) {
          out.warnings.push({ kind: "unknown_label", token: value, suggestion: null, start, end });
          continue;
        }
        out.chips.push({ kind: "label", value: hit.name, start, end });
        continue;
      }
      if (kind === "sort") out.sort = value === "oldest" ? "oldest" : value === "newest" ? "newest" : "relevance";
      if (kind === "last") {
        const ms = parseRelative(value.toLowerCase());
        if (ms != null) out.afterMs = Date.now() - ms;
      }
      out.chips.push({ kind: kind as SearchChip["kind"], value, start, end });
      continue;
    }
    const near = MOCK_OPERATORS.find((op) => op.startsWith(key) || editDistance1(op, key));
    if (near) {
      out.warnings.push({
        kind: "unknown_operator",
        token: raw,
        suggestion: `${near}:${value}`,
        start,
        end,
      });
    } else {
      out.terms.push(raw.toLowerCase());
    }
  }
  return out;
}

/** True when `a` and `b` differ by at most one edit or one adjacent swap. */
function editDistance1(a: string, b: string): boolean {
  if (a === b) return true;
  if (Math.abs(a.length - b.length) > 1) return false;
  let i = 0;
  while (i < a.length && i < b.length && a[i] === b[i]) i++;
  if (a.length === b.length) {
    return (
      a.slice(i + 1) === b.slice(i + 1) ||
      (a[i] === b[i + 1] && a[i + 1] === b[i] && a.slice(i + 2) === b.slice(i + 2))
    );
  }
  return a.length > b.length ? a.slice(i + 1) === b.slice(i) : a.slice(i) === b.slice(i + 1);
}

// ---------------------------------------------------------------------------
// Ask: natural-language retrieval over the mailbox
//
// There's no model in this mock, so "Ask" is grounded, not generative: it
// translates the question into the same operator query the manual search
// understands, retrieves with the shared `searchThreads` path, then assembles a
// cited answer from the sentences that actually match. That makes it behave
// like a real RAG answer - precise filters in, sourced text out - without an
// LLM.
// ---------------------------------------------------------------------------

const ASK_STOPWORDS = new Set([
  "what", "when", "where", "which", "who", "whom", "whose", "why", "how", "did",
  "does", "do", "done", "is", "are", "was", "were", "the", "a", "an", "of", "to",
  "in", "on", "for", "from", "by", "with", "about", "that", "this", "these",
  "those", "my", "me", "we", "our", "us", "you", "your", "and", "or", "but",
  "not", "any", "all", "some", "show", "find", "get", "tell", "give", "list",
  "see", "read", "email", "emails", "mail", "mails", "message", "messages",
  "thread", "threads", "inbox", "sent", "draft", "drafts", "archive", "archived",
  "spam", "trash", "unread", "starred", "flagged", "attachment", "attachments",
  "attached", "file", "files", "last", "past", "previous", "week", "weeks",
  "month", "months", "year", "years", "day", "days", "today", "yesterday",
  "recent", "recently", "lately", "between", "before", "after", "since", "sort",
  "oldest", "newest", "earliest", "latest", "said", "say", "says", "saying",
  "regarding", "please", "can", "could", "would", "should", "need", "want",
  "anything", "everything", "something",
]);

/** Content words from the question, minus stopwords and operator triggers. */
function questionKeywords(question: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const w of question
    .toLowerCase()
    .replace(/[^\w\s]/g, " ")
    .split(/\s+/)) {
    if (out.length >= 6) break;
    if (w.length >= 3 && !ASK_STOPWORDS.has(w) && !seen.has(w)) {
      seen.add(w);
      out.push(w);
    }
  }
  return out;
}

/** Map a fuzzy date phrase in the question to a `last:` operator, or null. */
function relativeFromText(q: string): string | null {
  let m: RegExpExecArray | null;
  if (/\btoday\b/.test(q)) return "last:1day";
  if (/\byesterday\b/.test(q)) return "last:2days";
  if ((m = /\b(?:past|last|previous)\s+(\d+)\s*(day|week|month|year)s?\b/.exec(q)))
    return `last:${m[1]}${m[2]}s`;
  if (/\b(?:last|this|past)\s+week\b/.test(q)) return "last:7days";
  if (/\b(?:last|this|past)\s+month\b/.test(q)) return "last:month";
  if (/\b(?:last|this|past)\s+year\b/.test(q)) return "last:year";
  if (/\brecent(?:ly)?\b|\blately\b/.test(q)) return "last:month";
  return null;
}

/** Pull a sender out of the question: an explicit email, or a name after "from". */
function senderFromText(question: string): string | null {
  const email = /[\w.+-]+@[\w.-]+\.\w+/.exec(question);
  if (email) return email[0];
  const m = /\b(?:from|by|sender|sent by)\s+([A-Za-z][\w'-]+)/i.exec(question);
  if (!m) return null;
  const name = m[1];
  return /^(the|my|us|them|our|an?|this|that|someone|anyone)$/i.test(name)
    ? null
    : name;
}

/**
 * Translate a natural-language question into an operator query: folder, the
 * unread/starred/attachment flags, a recency window, a sender, and the leftover
 * content words as free text. `searchThreads` does the rest.
 */
function buildAskQuery(question: string): string {
  const q = question.toLowerCase();
  const ops: string[] = [];
  if (/\binbox\b/.test(q)) ops.push("in:inbox");
  else if (/\bsent\b/.test(q)) ops.push("in:sent");
  else if (/\barchiv/.test(q)) ops.push("in:archive");
  else if (/\bdraft/.test(q)) ops.push("in:drafts");
  else if (/\bspam\b|\bjunk\b/.test(q)) ops.push("in:spam");
  else if (/\btrash\b|\bdeleted\b/.test(q)) ops.push("in:trash");
  if (/\bunread\b/.test(q)) ops.push("is:unread");
  if (/\bstarred\b|\bflagged\b/.test(q)) ops.push("is:starred");
  if (/\battach\w*|\bfiles?\b/.test(q)) ops.push("has:attachment");
  const rel = relativeFromText(q);
  if (rel) ops.push(rel);
  const from = senderFromText(question);
  if (from) ops.push(`from:${from}`);
  if (/\boldest\b|\bearliest\b|\bchronological\b/.test(q)) ops.push("sort:oldest");
  // Drop keywords that are just pieces of the sender we already matched (e.g.
  // "alice", "acme", "com" from an extracted email address).
  const fromLower = from?.toLowerCase();
  const kw = questionKeywords(question).filter(
    (k) => !fromLower || !fromLower.includes(k),
  );
  return [...ops, ...kw].join(" ").trim();
}

/** The sentence in a thread that best covers the question's keywords. */
function bestSnippet(t: MockThread, keywords: string[]): string {
  const clean = (s: string) => s.replace(/\s+/g, " ").trim();
  const segments = t.messages
    .flatMap((m) => m.textBody.split(/(?<=[.!?])\s+|\n+/))
    .map(clean)
    .filter((s) => s.length > 0);
  if (segments.length === 0) return clean(t.subject).slice(0, 160);
  if (keywords.length === 0) return segments[segments.length - 1].slice(0, 160);
  let best = segments[0];
  let bestScore = -1;
  for (const s of segments) {
    const low = s.toLowerCase();
    const score = keywords.reduce((n, k) => n + (low.includes(k) ? 1 : 0), 0);
    if (score > bestScore) {
      bestScore = score;
      best = s;
    }
  }
  return best.slice(0, 160);
}

/** A grounded, cited answer assembled from the retrieved threads (Markdown). */
function composeAskAnswer(
  question: string,
  citations: AskCitation[],
  query: string,
): string {
  const q = question.trim() || "your question";
  const n = citations.length;
  const searched = query
    ? `_Searched \`${query}\` — ${n} relevant thread${n === 1 ? "" : "s"}._`
    : `_Scanned your most recent mail — ${n} thread${n === 1 ? "" : "s"}._`;
  const points = citations
    .map((c, i) => `- ${c.snippet} — ${c.from}, "${c.subject}" [${i + 1}]`)
    .join("\n");
  return `${searched}\n\nHere's what your mail says about **${q}**:\n\n${points}`;
}

function askMailbox(
  question: string,
  accountId: number | null,
): { answer: string; citations: AskCitation[]; query: string } {
  const query = buildAskQuery(question);
  const hits = searchThreads({ query, accountId, limit: 6 });
  const top = hits.slice(0, 5);
  if (top.length === 0) {
    return {
      answer:
        "I couldn't find anything in your mailbox that matches that. Try naming a sender, a date range, or a distinctive keyword.",
      citations: [],
      query,
    };
  }
  const keywords = questionKeywords(question);
  const citations: AskCitation[] = top.map((s) => {
    const t = threads.find((x) => x.id === s.id)!;
    const last = t.messages[t.messages.length - 1];
    return {
      messageId: last?.id ?? t.id,
      threadId: t.id,
      subject: t.subject,
      from: threadSender(t).name ?? threadSender(t).email,
      date: last?.date ?? NOW,
      snippet: bestSnippet(t, keywords),
    };
  });
  return { answer: composeAskAnswer(question, citations, query), citations, query };
}

const mockAssistant = createMockAssistant({
  ask: askMailbox,
  saveReply: (c, body) => {
    const t = threads.find((x) => x.id === c.threadId);
    const from = t ? threadSender(t) : { name: c.from, email: "" };
    return saveDraft({
      draftId: null,
      accountId: t?.accountId ?? 1,
      to: [from],
      cc: [],
      bcc: [],
      subject: c.subject.startsWith("Re:") ? c.subject : `Re: ${c.subject}`,
      bodyText: body,
      mode: "reply",
      inReplyToMessageId: c.messageId,
      attachments: [],
    }).draftId;
  },
  archive: (threadIds) => {
    performAction({ kind: "archive", threadIds });
  },
});

// ---------------------------------------------------------------------------
// Contacts
// ---------------------------------------------------------------------------

function allContacts(accountId?: number): Address[] {
  const seen = new Map<string, Address>();
  for (const t of threads) {
    if (accountId != null && t.accountId !== accountId) continue;
    for (const m of t.messages) {
      for (const a of [m.from, ...m.to, ...m.cc]) {
        const k = a.email.toLowerCase();
        if (
          !seen.has(k) &&
          !accounts.some((acc) => acc.email.toLowerCase() === k)
        ) {
          seen.set(k, a);
        } else if (seen.has(k) && a.name && !seen.get(k)!.name) {
          seen.set(k, a);
        }
      }
    }
  }
  return [...seen.values()];
}

const DAY_MS = 86_400_000;

/** A `subject:`/`body:` phrase constraint parsed out of the query. */
type FieldFilter = {
  field: "subject" | "body";
  phrase: string;
  caseSensitive: boolean;
};

/**
 * Split a query into tokens on whitespace, but keep a double-quoted run intact
 * so `subject:"quarterly report"` stays one token instead of two. Quote
 * characters are preserved; `stripQuotes` unwraps the value later.
 */
function tokenizeQuery(q: string): string[] {
  const tokens: string[] = [];
  let cur = "";
  let inQuote = false;
  for (const ch of q) {
    if (ch === '"') {
      inQuote = !inQuote;
      cur += ch;
    } else if (!inQuote && /\s/.test(ch)) {
      if (cur) {
        tokens.push(cur);
        cur = "";
      }
    } else {
      cur += ch;
    }
  }
  if (cur) tokens.push(cur);
  return tokens;
}

/** Unwrap a `"double-quoted"` value; leave anything else untouched. */
function stripQuotes(s: string): string {
  return s.length >= 2 && s.startsWith('"') && s.endsWith('"')
    ? s.slice(1, -1)
    : s;
}

/** Parse a `YYYY-MM-DD` token to local start-of-day ms, or null if malformed. */
function parseDay(s: string): number | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(s);
  if (!m) return null;
  const t = new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3])).getTime();
  return Number.isNaN(t) ? null : t;
}

/**
 * Parse a relative window like `7days`, `24h`, `week`, `3months` to a duration
 * in ms, or null. A bare unit (`month`, `week`) counts as one. Months/years use
 * fixed 30/365-day approximations, which is plenty for a recency filter.
 */
function parseRelative(s: string): number | null {
  const m =
    /^(\d+)?(hours?|h|days?|d|weeks?|w|months?|m|years?|y)$/.exec(s);
  if (!m) return null;
  const n = m[1] ? Number(m[1]) : 1;
  const unit = m[2];
  if (unit === "m" || unit.startsWith("month")) return n * 30 * DAY_MS;
  if (unit[0] === "h") return n * (DAY_MS / 24);
  if (unit[0] === "d") return n * DAY_MS;
  if (unit[0] === "w") return n * 7 * DAY_MS;
  return n * 365 * DAY_MS; // years
}

/** Lowercase + strip diacritics, mirroring the backend's accent-insensitive fold. */
function foldText(s: string): string {
  return s
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .replace(/đ/g, "d")
    .replace(/Đ/g, "D")
    .toLowerCase();
}

/** Contacts where every folded query token matches, ranked by message count. */
function suggestContacts(query: string, limit: number, accountId?: number): ContactSuggestion[] {
  const tokens = foldText(query).split(/\s+/).filter(Boolean);
  if (tokens.length === 0) return [];
  const counts = new Map<string, number>();
  for (const t of threads) {
    if (accountId != null && t.accountId !== accountId) continue;
    for (const m of t.messages) {
      const k = m.from.email.toLowerCase();
      counts.set(k, (counts.get(k) ?? 0) + 1);
    }
  }
  return allContacts(accountId)
    .map((c) => ({
      name: c.name,
      email: c.email,
      interactions: counts.get(c.email.toLowerCase()) ?? 1,
    }))
    .filter((c) => {
      const hay = foldText(`${c.name ?? ""} ${c.email}`);
      return tokens.every((tok) => hay.includes(tok));
    })
    .sort((x, y) => y.interactions - x.interactions)
    .slice(0, limit);
}

// ---------------------------------------------------------------------------
// Command dispatch
// ---------------------------------------------------------------------------

type CmdName = keyof Commands;

function mockError(code: string, message: string, messageKey?: string) {
  return new Error(JSON.stringify({ code, message, messageKey }));
}

function checkExpectedSplit(expected: unknown, current: SplitRule | undefined) {
  if (expected && replaceEqualDeep(expected, current) !== expected) {
    throw mockError("other", "This inbox rule changed. Reopen it and try again.", "split_rule_changed");
  }
}

export async function mockInvoke(
  cmd: CmdName,
  args: unknown,
): Promise<unknown> {
  const a = (args ?? {}) as Record<string, unknown>;
  switch (cmd) {
    case "list_accounts":
      return delay(mockComputerIsEmpty() ? [] : accounts.map((x) => ({ ...x })));

    case "test_connection": {
      const t = (a.args ?? {}) as AddPasswordAccountArgs;
      if (!t.imapHost || !t.password) {
        return delay<ConnectionTestResult>(
          { ok: false, error: "Missing host or password" },
          500,
        );
      }
      if (/fail/i.test(t.password)) {
        return delay<ConnectionTestResult>(
          {
            ok: false,
            error: "IMAP authentication failed (AUTHENTICATIONFAILED)",
          },
          700,
        );
      }
      return delay<ConnectionTestResult>({ ok: true, error: null }, 700);
    }

    case "add_account_password": {
      const t = (a.args ?? {}) as AddPasswordAccountArgs;
      const acc: Account = {
        id: accounts.length + 1,
        email: t.email,
        displayName: t.displayName,
        provider: "imap",
        authKind: "password",
        syncState: "syncing",
      };
      accounts.push(acc);
      SELF[acc.id] = { name: t.displayName, email: t.email };
      setTimeout(() => (acc.syncState = "idle"), 4000);
      return delay({ ...acc }, 400);
    }

    case "reauth_account": {
      const acc = accounts.find((account) => account.id === a.accountId);
      if (!acc) throw new Error("account not found");
      if (acc.provider === "imap") throw new Error("not an oauth provider");
      acc.syncState = "idle";
      emitMockEvent("account:state", { accountId: acc.id, syncState: acc.syncState });
      return delay({ ...acc });
    }

    case "set_account_password": {
      const acc = accounts.find((x) => x.id === a.accountId);
      if (!acc) throw new Error("account not found");
      acc.syncState = "idle";
      return delay({ ...acc }, 400);
    }

    case "set_account_display_name": {
      const acc = accounts.find((x) => x.id === a.accountId);
      if (!acc) throw new Error("account not found");
      acc.displayName = ((a.name as string) ?? "").trim() || null;
      return delay({ ...acc });
    }

    case "remove_account": {
      const i = accounts.findIndex((x) => x.id === a.accountId);
      if (i >= 0) accounts.splice(i, 1);
      return delay(undefined);
    }

    case "start_oauth":
      await delay(null, 600);
      throw new Error(
        "OAuth sign-in isn't available in this build yet - use IMAP/SMTP for now.",
      );

    case "cancel_oauth":
      return delay(undefined);

    case "list_threads": {
      const view = (a.view as View) ?? "inbox";
      const splitId = a.splitId as number | null | undefined;
      const accountId = a.accountId as number | null | undefined;
      const labelId = a.labelId as number | null | undefined;
      const folderId = a.folderId as number | null | undefined;
      const cursor = (a.cursor as number | null | undefined) ?? 0;
      const limit = (a.limit as number | undefined) ?? 30;
      const folder =
        folderId == null ? null : folders.find((f) => f.id === folderId);
      const matched = threads
        .filter((t) => inView(t, view))
        .filter((t) => (view === "inbox" ? inSplit(t, splitId) : true))
        .filter((t) => (accountId == null ? true : t.accountId === accountId))
        .filter((t) => (labelId == null ? true : t.labels.includes(labelId)))
        // Mock has no per-user-folder membership; show a deterministic sample so
        // the folder view demonstrates real content instead of being empty.
        .filter((t) =>
          folder == null || folder.role != null
            ? true
            : t.accountId === folder.accountId && (t.customFolderId === undefined
              ? t.id % 5 === folder.id % 5 : t.customFolderId === folder.id),
        )
        .map(summarize)
        .sort((x, y) =>
          view === "snoozed"
            ? (x.snoozedUntil ?? 0) - (y.snoozedUntil ?? 0)
            : y.lastMessageAt - x.lastMessageAt,
        );
      const page = matched.slice(cursor, cursor + limit);
      const next = cursor + limit < matched.length ? cursor + limit : null;
      return delay<ThreadPage>({ threads: page, nextCursor: next });
    }

    case "get_thread": {
      const t = threads.find((x) => x.id === a.threadId);
      if (!t) throw new Error(`Thread ${a.threadId} not found`);
      return delay<ThreadDetail>({
        thread: summarize(t),
        messages: t.messages.map(toDetail),
      });
    }

    case "prepare_compose_source":
    case "get_body": {
      for (const t of threads) {
        const m = t.messages.find((x) => x.id === a.messageId);
        if (m) return delay(toDetail(m));
      }
      throw new Error(`Message ${a.messageId} not found`);
    }

    case "thread_unsubscribe_message": {
      const t = threads.find((x) => x.id === a.threadId);
      const withHeader = (t?.messages ?? []).filter((m) => m.listUnsubscribe);
      if (withHeader.length === 0) return delay(null);
      return delay(withHeader.reduce((x, y) => (y.date >= x.date ? y : x)).id);
    }

    case "unsubscribe_message": {
      for (const t of threads) {
        const m = t.messages.find((x) => x.id === a.messageId);
        if (!m?.listUnsubscribe) continue;
        // Mirror the backend's preference order: one-click POST, mailto, browser.
        const uris = [...m.listUnsubscribe.matchAll(/<([^>]+)>/g)].map((x) => x[1].trim());
        const https = uris.find((u) => /^https:\/\//i.test(u));
        const record = (method: UnsubscribeRecord["method"]) =>
          mockUnsubscribes.set(`${m.accountId}:${m.from.email.toLowerCase()}`, { at: Date.now(), method });
        if (https && m.listUnsubscribePost?.trim().toLowerCase() === "list-unsubscribe=one-click") {
          record("oneClick");
          return delay({ kind: "oneClick" as const });
        }
        if (uris.some((u) => /^mailto:/i.test(u))) {
          record("mailto");
          return delay({ kind: "mailtoSent" as const });
        }
        const web = uris.find((u) => /^https?:\/\//i.test(u));
        if (web) {
          record("browser");
          return delay({ kind: "needsBrowser" as const, url: web });
        }
      }
      throw new Error(`Message ${a.messageId} has no unsubscribe link`);
    }

    case "sender_inbox_threads": {
      const source = threads.flatMap((t) => t.messages).find((m) => m.id === a.messageId);
      if (!source) return delay<number[]>([]);
      const sender = source.from.email.toLowerCase();
      return delay(
        threads
          .filter((t) => t.accountId === source.accountId && inView(t, "inbox") && !t.isStarred)
          .filter((t) => t.messages.some((m) => m.listUnsubscribe && m.from.email.toLowerCase() === sender))
          .map((t) => t.id),
      );
    }

    case "list_subscriptions": {
      const now = Date.now();
      const groups = new Map<string, { latest: MockMessage; monthCount: number }>();
      for (const t of threads) {
        if (t.folder === "drafts") continue;
        for (const m of t.messages) {
          if (!m.listUnsubscribe || m.isDraft || m.isOutgoing) continue;
          if (a.accountId != null && m.accountId !== a.accountId) continue;
          const key = `${m.accountId}:${m.from.email.toLowerCase()}`;
          const g = groups.get(key) ?? { latest: m, monthCount: 0 };
          if (m.date > g.latest.date) g.latest = m;
          if (m.date >= now - 30 * D) g.monthCount++;
          groups.set(key, g);
        }
      }
      const out: SubscriptionSender[] = [];
      for (const [key, { latest, monthCount }] of groups) {
        const unsub = mockUnsubscribes.get(key);
        if (!unsub && latest.date < now - 90 * D) continue;
        out.push({
          accountId: latest.accountId,
          address: latest.from.email.toLowerCase(),
          name: latest.from.name ?? null,
          monthCount,
          latestSubject: latest.subject,
          latestAt: latest.date,
          latestMessageId: latest.id,
          unsubscribed: unsub
            ? { ...unsub, stillSending: latest.date > unsub.at + 14 * D }
            : null,
        });
      }
      out.sort((x, y) =>
        (x.unsubscribed ? 1 : 0) - (y.unsubscribed ? 1 : 0)
        || (y.unsubscribed?.at ?? 0) - (x.unsubscribed?.at ?? 0)
        || y.monthCount - x.monthCount
        || y.latestAt - x.latestAt);
      return delay(out);
    }

    case "get_attachment":
      return delay(`/tmp/comail-mock/attachment-${a.attachmentId}`);

    case "open_attachment": {
      if (!threads.some((thread) => thread.messages.some((msg) =>
        msg.attachments.some((att) => att.id === a.attachmentId)))) throw new Error("attachment not found");
      return delay(undefined);
    }

    case "save_attachment":
      return delay(undefined);

    case "preview_attachment":
      return delay(mockPreview(a.attachmentId as number));

    case "list_folders":
      return delay(
        folders.filter((f) =>
          a.accountId == null ? true : f.accountId === a.accountId,
        ),
      );

    case "create_archive_folder": {
      const accountId = a.accountId as number;
      const hasOne = folders.some(
        (f) => f.accountId === accountId && (f.role === "archive" || f.role === "all"),
      );
      if (!hasOne) {
        folders.push({
          id: Math.max(...folders.map((f) => f.id)) + 1,
          accountId,
          imapName: "Archive",
          displayName: "Archive",
          delimiter: "/",
          role: "archive",
        });
      }
      return delay(undefined);
    }

    case "perform_action":
      return delay(performAction(a.args as PerformActionArgs));

    case "undo_last": {
      const e = undoLog.pop();
      if (e) e.restore();
      return delay({ undone: !!e });
    }

    case "cancel_send": {
      const p = [...pendingSends.values()].find(
        (x) => x.actionId === a.actionId,
      );
      if (p) {
        clearTimeout(p.timer);
        pendingSends.delete(p.draftId);
        return delay({ cancelled: true });
      }
      return delay({ cancelled: false });
    }

    case "send_now": {
      const pending = [...pendingSends.values()].find((item) => item.actionId === a.actionId);
      if (!pending) return delay({ sent: false });
      clearTimeout(pending.timer);
      dispatchSend(pending.draftId);
      pendingSends.delete(pending.draftId);
      emitMockEvent("action:state", { actionId: pending.actionId, kind: "send", state: "done", error: null });
      return delay({ sent: true });
    }

    case "save_draft":
      return delay(saveDraft(a.args as SaveDraftArgs));

    case "get_draft":
      return delay(getDraft(a.draftId as number));

    case "reopen_draft": {
      const draftId = a.draftId as number;
      const draft = getDraft(draftId);
      const pending = pendingSends.get(draftId);
      if (mockLeft(draftId) === "server" || mockLeft(draftId) === "unsure") {
        throw new Error(JSON.stringify({ code: "draft_delivery_review", message: "The server sends this message" }));
      }
      if (pending) {
        clearTimeout(pending.timer);
        pendingSends.delete(draftId);
        forgetMockSend(draftId);
      }
      return delay(draft);
    }

    case "delete_draft":
      deleteDraft(a.draftId as number);
      return delay(undefined);

    case "queue_send": {
      const q = a.args as QueueSendArgs;
      const existing = pendingSends.get(q.draftId);
      if (existing) {
        return delay<QueueSendResult>({
          actionId: existing.actionId, dispatchAt: existing.dispatchAt, sendFrom: mockSendFrom(q.draftId),
        });
      }
      getEditableDraft(q.draftId);
      if (q.followUpAt != null) {
        const loc = draftIndex.get(q.draftId);
        const ft = threads.find((x) => x.id === loc?.threadId);
        if (ft) ft.followUpAt = q.followUpAt;
      }
      const dispatchAt =
        q.sendAt ?? Date.now() + settings.undoSendSeconds * 1000;
      const actionId = id();
      const timer = setTimeout(
        () => {
          // After disconnecting, nothing goes out by itself from here.
          if (mockLeft(q.draftId)) return;
          dispatchSend(q.draftId);
          pendingSends.delete(q.draftId);
        },
        Math.max(0, dispatchAt - Date.now()),
      );
      pendingSends.set(q.draftId, { actionId, draftId: q.draftId, dispatchAt, timer });
      return delay<QueueSendResult>({ actionId, dispatchAt, sendFrom: mockSendFrom(q.draftId) });
    }

    case "list_contacts": {
      const prefix = ((a.prefix as string) ?? "").toLowerCase();
      const limit = (a.limit as number | undefined) ?? 8;
      const hits = allContacts(a.accountId as number | undefined).filter(
        (c) =>
          c.email.toLowerCase().includes(prefix) ||
          (c.name ?? "").toLowerCase().includes(prefix),
      );
      hits.sort((x, y) => {
        const xs =
          x.email.toLowerCase().startsWith(prefix) ||
          (x.name ?? "").toLowerCase().startsWith(prefix)
            ? 0
            : 1;
        const ys =
          y.email.toLowerCase().startsWith(prefix) ||
          (y.name ?? "").toLowerCase().startsWith(prefix)
            ? 0
            : 1;
        return xs - ys;
      });
      return delay(hits.slice(0, limit));
    }

    case "org_photos_status": {
      const acct = accounts.find((x) => x.id === a.accountId);
      if (!acct || acct.provider !== "microsoft" || acct.authKind !== "oauth2") return delay("unavailable");
      return delay(orgPhotosAllowed.has(acct.id) ? "on" : "off");
    }

    case "allow_org_photos":
      orgPhotosAllowed.add(a.accountId as number);
      return delay(undefined, 600);

    case "cancel_follow_up": {
      const t = threads.find((x) => x.id === a.threadId);
      if (t) t.followUpAt = null;
      return delay(undefined);
    }

    case "last_sending_account": {
      // The preview answers from its seeded sent mail: the latest account
      // that wrote to this address.
      const email = String(a.email ?? "").toLowerCase();
      const last = threads
        .flatMap((t) => t.messages)
        .filter((m) => m.isOutgoing && !m.isDraft && [...m.to, ...m.cc].some((x) => x.email.toLowerCase() === email))
        .sort((x, y) => y.date - x.date)[0];
      return delay(last?.accountId ?? null);
    }

    case "suggest_contacts":
      return delay(
        suggestContacts(
          (a.query as string) ?? "",
          (a.limit as number | undefined) ?? 4,
          typeof a.accountId === "number" ? a.accountId : undefined,
        ),
      );

    case "search":
      return delay(mockSearchResults(a.args as SearchArgs), 60);

    case "explain_search":
      return delay(mockExplain((a.query as string) ?? ""), 5);

    case "record_search_open":
    case "clear_search_history":
      return delay(undefined);

    case "warm_search_embedding":
      return delay(undefined);

    case "list_snippets":
      return delay(snippets.map((s) => ({ ...s })));

    case "save_snippet": {
      const s = a.snippet as Omit<Snippet, "id" | "usageCount"> & {
        id: number | null;
      };
      if (s.id != null) {
        const ex = snippets.find((x) => x.id === s.id);
        if (ex) Object.assign(ex, s);
        return delay({
          ...(snippets.find((x) => x.id === s.id) ?? s),
          id: s.id,
          usageCount: 0,
        });
      }
      const created: Snippet = { ...s, id: id(), usageCount: 0 };
      snippets.push(created);
      return delay({ ...created });
    }

    case "delete_snippet": {
      const i = snippets.findIndex((x) => x.id === a.snippetId);
      if (i >= 0) snippets.splice(i, 1);
      return delay(undefined);
    }

    case "use_snippet": {
      const s = snippets.find((x) => x.id === a.snippetId);
      if (s) s.usageCount++;
      return delay(undefined);
    }

    case "list_splits":
      return delay(splits.map((s) => ({ ...s, query: { ...s.query } })));

    case "save_split": {
      const s = a.split as Omit<SplitRule, "id"> & { id: number | null };
      const ex = splits.find((rule) => rule.id === s.id);
      if (s.id != null) {
        checkExpectedSplit(a.expected, ex);
        if (!ex) throw mockError("not_found", "Inbox rule not found");
      }
      if (s.query.labelTabId != null && splits.some((rule) => rule.id !== s.id && rule.query.labelTabId === s.query.labelTabId)) {
        throw mockError("db", "This label already has an inbox tab.", "label_tab_exists");
      }
      if (ex && s.id != null) {
        splits[splits.indexOf(ex)] = { ...s, id: s.id };
        return delay({ ...s, id: s.id });
      }
      const created: SplitRule = { ...s, id: id() };
      splits.push(created);
      return delay({ ...created });
    }

    case "set_split_color": {
      const split = splits.find((item) => item.id === a.splitId);
      if (split) split.color = a.color as string | null;
      return delay(undefined);
    }

    case "delete_split": {
      const i = splits.findIndex((x) => x.id === a.splitId);
      checkExpectedSplit(a.expected, splits[i]);
      if (i >= 0) splits.splice(i, 1);
      return delay(undefined);
    }

    case "move_to_tab": {
      const { threadIds, tab } = a as { threadIds: number[]; tab: string };
      for (const id of threadIds) {
        const t = threads.find((x) => x.id === id);
        if (!t) continue;
        t.routedTab = tab;
        const label = tab.startsWith("label:") ? Number(tab.slice(6)) : null;
        t.labels = t.labels.filter((l) => l === label || !isTabLabel(l));
        if (label != null && !t.labels.includes(label)) t.labels = [...t.labels, label];
      }
      return delay(undefined);
    }

    case "find_matching_split": {
      const t = threads.find((x) => x.id === a.threadId);
      if (!t) return delay(null);
      const hit = mockDecide(t).find((r) => r.matched);
      const rule = hit && splits.find((s) => s.id === hit.splitId);
      return delay(rule ? { ...rule, query: { ...rule.query } } : null);
    }

    case "explain_route": {
      const t = threads.find((x) => x.id === a.threadId);
      const rules = t ? mockDecide(t) : [];
      const hit = rules.find((r) => r.matched);
      const rule = hit && splits.find((s) => s.id === hit.splitId);
      return delay({
        current: t?.routedTab ?? null,
        decision: {
          route: rule ? (rule.target ?? `split:${rule.id}`) : null,
          matchedSplit: rule?.id ?? null,
          rules,
        },
      });
    }

    case "preview_split_condition": {
      const cond = a.condition as RuleCondition;
      const recent = [...threads]
        .sort((x, y) => lastDate(y) - lastDate(x))
        .slice(0, 2000);
      const hits = recent.filter((t) => conditionMatches(cond, mockConditionSubject(t)));
      return delay({
        total: hits.length,
        scanned: recent.length,
        samples: hits.slice(0, (a.limit as number | undefined) ?? 5).map((t) => ({
          id: t.id,
          subject: t.subject,
          fromAddr: t.messages[t.messages.length - 1]?.from.email ?? "",
          lastMessageAt: lastDate(t),
        })),
      });
    }

    case "reorder_tabs": {
      const order = a.order as { kind: "split" | "label"; id: number }[];
      order.forEach((ref, i) => {
        const row =
          ref.kind === "split"
            ? splits.find((x) => x.id === ref.id)
            : labels.find((x) => x.id === ref.id);
        if (row) row.position = i;
      });
      return delay(undefined);
    }

    case "unread_counts": {
      const accId = (a.accountId ?? null) as number | null;
      const pool = threads.filter(
        (t) => accId == null || t.accountId === accId,
      );
      const isUnread = (t: MockThread) =>
        t.messages.some((m) => !m.isRead && !m.isOutgoing);
      const inInbox = (t: MockThread) => inView(t, "inbox");
      const unreadInbox = pool.filter((t) => inInbox(t) && isUnread(t));

      const splitsMap: Record<string, number> = {};
      for (const r of splits) {
        // A split can badge everything it holds instead of unread only.
        const source = r.countAll ? pool.filter(inInbox) : unreadInbox;
        splitsMap[String(r.id)] = source.filter((t) => inSplit(t, r.id)).length;
      }
      const labelsMap: Record<string, number> = {};
      for (const l of labels) {
        labelsMap[String(l.id)] = unreadInbox.filter((t) =>
          t.labels.includes(l.id),
        ).length;
      }
      return delay({
        inbox: unreadInbox.length,
        important: unreadInbox.filter((t) => inSplit(t, -1)).length,
        other: unreadInbox.filter((t) => inSplit(t, -2)).length,
        splits: splitsMap,
        labels: labelsMap,
        views: {
          starred: pool.filter((t) => inView(t, "starred") && isUnread(t))
            .length,
          snoozed: pool.filter((t) => inView(t, "snoozed") && isUnread(t))
            .length,
          spam: pool.filter((t) => inView(t, "spam") && isUnread(t)).length,
          drafts: pool.filter((t) => inView(t, "drafts")).length,
          outbox: pool.filter((t) => inView(t, "outbox")).length,
          aside: pool.filter((t) => inView(t, "aside")).length,
        },
      });
    }

    case "tab_totals": {
      const accId = (a.accountId ?? null) as number | null;
      const inbox = threads.filter(
        (t) => (accId == null || t.accountId === accId) && inView(t, "inbox"),
      );
      const splitsMap: Record<string, number> = {};
      for (const r of splits) {
        splitsMap[String(r.id)] = inbox.filter((t) => inSplit(t, r.id)).length;
      }
      const labelsMap: Record<string, number> = {};
      for (const l of labels) {
        labelsMap[String(l.id)] = inbox.filter((t) => t.labels.includes(l.id)).length;
      }
      return delay({
        inbox: inbox.length,
        important: inbox.filter((t) => inSplit(t, -1)).length,
        other: inbox.filter((t) => inSplit(t, -2)).length,
        splits: splitsMap,
        labels: labelsMap,
      });
    }

    case "relabel_auto": {
      applyAutoLabels();
      return delay(
        threads.filter((t) => t.labels.some((id) => id >= 100)).length,
        400,
      );
    }
    case "reroute_all": {
      applyAutoLabels();
      applyMockAutomations();
      return delay(threads.length, 400);
    }

    case "list_labels":
      return delay(labels.map((l) => ({ ...l })));

    case "save_label": {
      const l = a.label as Omit<Label, "id" | "keyword"> & {
        id: number | null;
      };
      if (labels.some((label) => label.id !== l.id && label.name === l.name)) {
        throw mockError("db", "A label with that name already exists", "label_name_exists");
      }
      if (l.id != null) {
        const existing = labels.find((label) => label.id === l.id);
        if (!existing) throw mockError("not_found", "Label no longer exists");
        existing.name = l.name;
        existing.color = l.color;
        existing.position = l.position;
        return delay({ ...existing });
      }
      const base =
        l.name.replace(/[() {%*"\\\]\p{Cc}]/gu, "_").replace(/^_+|_+$/g, "") ||
        "Label";
      const foldKeyword = (value: string) =>
        value.replace(/[A-Z]/g, (letter) => letter.toLowerCase());
      const used = new Set(labels.filter((label) => !label.isAuto)
        .map((label) => foldKeyword(label.keyword)));
      let keyword = base;
      for (let suffix = 2; used.has(foldKeyword(keyword)); suffix++) {
        keyword = `${base}_${suffix}`;
      }
      const created: Label = {
        id: id(),
        name: l.name,
        color: l.color,
        position: l.position,
        keyword,
      };
      labels.push(created);
      return delay({ ...created });
    }

    case "delete_label": {
      const i = labels.findIndex((x) => x.id === a.labelId);
      if (i >= 0) labels.splice(i, 1);
      const tab = splits.findIndex((s) => s.query.labelTabId === a.labelId &&
        s.condition?.kind === "label" && s.condition.id === a.labelId && !s.target && !s.ai);
      if (tab >= 0) {
        const [removed] = splits.splice(tab, 1);
        for (const rule of splits) {
          if (rule.target === `split:${removed.id}`) rule.target = null;
        }
      }
      for (const t of threads)
        t.labels = t.labels.filter((x) => x !== a.labelId);
      return delay(undefined);
    }

    case "restore_auto_labels": {
      const defaults: Label[] = [
        {
          id: 101,
          name: "Marketing",
          color: "#e0708a",
          keyword: "ComailAutoMarketing",
          position: 1000,
          isAuto: true,
        },
        {
          id: 102,
          name: "News",
          color: "#5b9dd9",
          keyword: "ComailAutoNews",
          position: 1001,
          isAuto: true,
        },
        {
          id: 103,
          name: "Social",
          color: "#7bc47f",
          keyword: "ComailAutoSocial",
          position: 1002,
          isAuto: true,
        },
        {
          id: 104,
          name: "Pitch",
          color: "#c9a04e",
          keyword: "ComailAutoPitch",
          position: 1003,
          isAuto: true,
        },
      ];
      let restored = 0;
      for (const label of defaults) {
        if (
          labels.some(
            (existing) => existing.keyword === label.keyword && existing.isAuto,
          )
        )
          continue;
        labels.push({ ...label });
        restored += 1;
      }
      applyAutoLabels();
      return delay(restored, 250);
    }

    case "open_logs_dir":
      return delay(undefined);

    case "fetch_notice":
      return delay(mockNotice, 300);

    case "data_location_status":
      return delay({ ...mockDataLocation });

    case "data_location_usage":
      return delay(1_842_000_000, 200);

    case "data_location_check": {
      const { path } = args as { path: string | null };
      return delay(mockDataTarget(path));
    }

    case "data_location_schedule": {
      const { path, deleteOld } = args as { path: string | null; deleteOld: boolean };
      const check = mockDataTarget(path);
      mockDataLocation = {
        ...mockDataLocation,
        pendingMove: { to: check.isDefault ? null : check.target, mode: check.mode, deleteOld },
      };
      return delay({ ...mockDataLocation });
    }

    case "data_location_cancel":
      mockDataLocation = { ...mockDataLocation, pendingMove: null };
      return delay({ ...mockDataLocation });

    case "data_location_forget":
      mockDataLocation = { ...mockDataLocation, configuredDir: null, pendingMove: null, notice: null };
      return delay({ ...mockDataLocation });

    case "open_data_dir":
      return delay(undefined);

    case "focus_main_window":
      return delay(undefined);

    case "main_window_stays_hidden":
      return delay(false);

    case "set_tray_unread":
      return delay(undefined);

    case "autostart_enabled":
      return delay(mockAutostart);

    case "set_autostart":
      mockAutostart = (args as { enabled: boolean }).enabled;
      return delay(mockAutostart);

    case "sync_now":
      return delay(undefined, 300);

    case "get_sync_status":
      return delay<SyncStatus[]>(
        accounts.map((x) => ({
          accountId: x.id,
          state: x.syncState,
          foregroundPhase: x.syncState === "syncing" ? "inbox" : "idle",
          background:
            x.id === 1
              ? { phase: "content", done: 12_637, total: 16_280, failed: 0 }
              : null,
        })),
      );

    case "sender_avatar":
      // Offline SVG portraits and brand tiles; a few senders stay initials.
      return delay(mockAvatar(a.email as string), 30);
    case "print_page":
      return delay(undefined);
    case "get_settings":
      return delay({ ...settings });

    case "export_settings": {
      const { path, kind, password, includeSecrets } = args as Parameters<Commands["export_settings"]>[0];
      return exportMockSettings(path, kind, settings, mockHasAiKey, includeSecrets, password);
    }
    case "inspect_settings_file": {
      const { path, password } = args as Parameters<Commands["inspect_settings_file"]>[0];
      return inspectMockSettings(path, password);
    }
    case "import_settings": {
      const { path, password, includeSecrets } = args as Parameters<Commands["import_settings"]>[0];
      const imported = await importMockSettings(path, password, includeSecrets);
      if (imported.summary.secretsApplied) mockHasAiKey = true;
      await mockInvoke("set_settings", { settings: { ...settings, ...imported.settings } });
      return imported.summary;
    }

    case "set_settings": {
      const next = a.settings as Settings;
      forgetMockWebhookTokens(settings.aiAutomationRules, next.aiAutomationRules);
      settings = { ...next };
      try {
        localStorage.setItem("comail:mock-settings", JSON.stringify(settings));
      } catch {
        /* ignore */
      }
      return delay(undefined);
    }

    case "list_events": {
      const startMs = (a.startMs as number) ?? 0;
      const endMs = (a.endMs as number) ?? Number.MAX_SAFE_INTEGER;
      const off = new Set(mockCalendars.filter((c) => !c.enabled).map((c) => c.id));
      const hits = calendarEvents
        .filter(
          (ev) => !(ev.calendarId != null && off.has(ev.calendarId)) && ev.startsAt < endMs &&
            (ev.startsAt >= startMs || (ev.endsAt ?? ev.startsAt + 30 * 60_000) > startMs),
        )
        .sort((x, y) => x.startsAt - y.startsAt)
        .map((ev) => ({ ...ev }));
      return delay(hits, 60);
    }

    case "events_for_message": {
      const messageId = a.messageId as number;
      const hits = calendarEvents
        .filter((ev) => ev.messageId === messageId)
        .map((ev) => ({ ...ev }));
      return delay(hits, 40);
    }

    case "create_event": {
      const args = a.args as import("./types").CreateEventArgs;
      const ev: CalendarEvent = {
        id: id(),
        accountId: args.accountId,
        messageId: null,
        summary: args.summary,
        location: args.location ?? null,
        organizer:
          accounts.find((acc) => acc.id === args.accountId)?.email ?? null,
        description: args.description ?? null,
        attendees: (args.attendees ?? []).map((at) => ({
          email: at.email,
          name: at.name ?? null,
          partstat: "NEEDS-ACTION",
        })),
        joinUrl: mockMeetingLink(args.onlineMeeting) ?? args.joinUrl ?? null,
        meetingProvider: hostedMeeting(args.onlineMeeting),
        rsvpStatus: null,
        isLocal: true,
        calendarId: args.calendarId ?? null,
        rrule: null,
        startsAt: args.startsAt,
        endsAt: args.endsAt,
        allDay: args.allDay ?? false,
        status: "CONFIRMED",
        method: "REQUEST",
      };
      calendarEvents.push(ev);
      return delay({ ...ev }, 120);
    }

    case "rsvp_event": {
      const { eventId, response } = a.args as {
        eventId: number;
        response: string;
      };
      const ev = calendarEvents.find((e) => e.id === eventId);
      if (!ev) throw new Error("event not found");
      ev.rsvpStatus =
        response === "accepted"
          ? "ACCEPTED"
          : response === "tentative"
            ? "TENTATIVE"
            : "DECLINED";
      return delay({ ...ev }, 120);
    }

    case "update_event": {
      const args = a.args as import("./types").UpdateEventArgs;
      const ev = calendarEvents.find((e) => e.id === args.eventId);
      if (!ev) throw new Error("event not found");
      if (!ev.isLocal)
        throw new Error("only events you organize can be edited");
      if (args.expected) {
        const current = calendarEditSnapshot(ev);
        const expected = args.expected;
        const changed = (Object.keys(current) as (keyof typeof current)[]).some((field) => {
          if (field !== "attendees") return current[field] !== expected[field];
          return current.attendees.length !== expected.attendees.length || current.attendees.some((guest, index) => {
            const other = expected.attendees[index];
            return guest.email !== other.email || guest.name !== other.name;
          });
        });
        if (changed) throw new Error(JSON.stringify({ code: "calendar_event_changed", message: "Calendar event changed" }));
      }
      ev.summary = args.summary;
      ev.description = args.description ?? null;
      ev.location = args.location ?? null;
      if (args.onlineMeeting) {
        ev.meetingProvider = hostedMeeting(args.onlineMeeting);
        ev.joinUrl = mockMeetingLink(args.onlineMeeting);
      } else if (!ev.meetingProvider) {
        ev.joinUrl = args.joinUrl ?? null;
      }
      ev.startsAt = args.startsAt;
      ev.endsAt = args.endsAt;
      ev.allDay = args.allDay ?? false;
      ev.attendees = (args.attendees ?? []).map((at) => ({
        email: at.email,
        name: at.name ?? null,
        partstat:
          ev.attendees.find(
            (old) => old.email.toLowerCase() === at.email.toLowerCase(),
          )?.partstat ?? "NEEDS-ACTION",
      }));
      return delay({ ...ev }, 120);
    }

    case "delete_event": {
      const eventId = a.eventId as number;
      const idx = calendarEvents.findIndex((e) => e.id === eventId);
      if (idx === -1) throw new Error("event not found");
      calendarEvents.splice(idx, 1);
      return delay(null, 120);
    }

    case "connect_calendar": {
      const args = a.args as { accountId: number; kind: string; url?: string };
      const base = args.url ?? "https://calendar.mock/";
      const cal: Calendar = {
        id: id(),
        accountId: args.accountId,
        url: `${base.replace(/\/$/, "")}/personal/`,
        displayName:
          args.kind === "google"
            ? "Google Calendar"
            : args.kind === "microsoft"
              ? "Calendar (Outlook)"
              : "Personal",
        color: null,
        readOnly: false,
        enabled: true,
        isDefault: true,
        lastSyncedAt: Date.now(),
      };
      mockCalendars.push(cal);
      return delay(
        [...mockCalendars.filter((c) => c.accountId === args.accountId)],
        400,
      );
    }

    case "disconnect_calendar": {
      const accountId = a.accountId as number;
      for (let i = mockCalendars.length - 1; i >= 0; i--) {
        if (mockCalendars[i].accountId === accountId)
          mockCalendars.splice(i, 1);
      }
      return delay(undefined, 100);
    }

    case "list_stuck_changes":
      return delay([], 20);
    case "open_tracking_status":
      return delay(mockOpenTracking());

    case "zoom_status":
      return delay(mockZoomStatus(), 40);
    case "connect_zoom":
      zoomConnected = true;
      return delay(mockZoomStatus(), 400);
    case "disconnect_zoom":
      zoomConnected = false;
      return delay(mockZoomStatus(), 100);

    case "list_calendars": {
      const accountId = a.accountId as number | null | undefined;
      const hits =
        accountId == null
          ? [...mockCalendars]
          : mockCalendars.filter((c) => c.accountId === accountId);
      return delay(hits.map((calendar) => ({ ...calendar })), 40);
    }

    case "set_calendar_enabled": {
      const cal = mockCalendars.find((c) => c.id === (a.calendarId as number));
      if (cal) cal.enabled = a.enabled as boolean;
      return delay(undefined, 60);
    }

    case "set_calendar_color": {
      const cal = mockCalendars.find((c) => c.id === (a.calendarId as number));
      if (cal) cal.color = a.color as string | null;
      return delay(undefined, 60);
    }

    case "set_default_calendar": {
      const cal = mockCalendars.find((c) => c.id === (a.calendarId as number));
      if (cal) {
        for (const c of mockCalendars) {
          if (c.accountId === cal.accountId) c.isDefault = c.id === cal.id;
        }
      }
      return delay(undefined, 60);
    }

    case "calendar_sync_now": {
      const { accountId } = a;
      await delay(undefined, 150);
      const syncedAt = Date.now();
      for (const calendar of mockCalendars) {
        if (calendar.enabled && (accountId == null || calendar.accountId === accountId)) {
          calendar.lastSyncedAt = syncedAt;
        }
      }
      return;
    }

    case "connect_contacts": {
      const args = a.args as {
        accountId: number;
        url: string;
        username?: string;
        password?: string;
        reuseCalendarAccountId?: number | null;
      };
      const url = args.url.trim();
      if (!url) throw new Error("server URL is required");
      if (args.reuseCalendarAccountId == null && !args.password) {
        throw new Error("password is required");
      }
      const base = (url.includes("://") ? url : `https://${url}`).replace(/\/$/, "");
      const now = Date.now();
      const server: ContactServer = {
        accountId: args.accountId,
        baseUrl: base,
        username:
          args.reuseCalendarAccountId != null
            ? (accounts.find((x) => x.id === args.reuseCalendarAccountId)?.email ?? null)
            : (args.username ?? null),
        lastError: null,
        lastSyncedAt: now,
        addressBooks: ["Contacts", "Work"].map((name) => ({
          id: id(),
          accountId: args.accountId,
          url: `${base}/addressbooks/${name.toLowerCase()}/`,
          displayName: name,
          enabled: true,
          cardCount: mockCardCount(name),
          lastSyncedAt: now,
        })),
      };
      const at = mockContactServers.findIndex((s) => s.accountId === args.accountId);
      if (at === -1) mockContactServers.push(server);
      else mockContactServers[at] = server;
      return delay(structuredClone(server), 500);
    }

    case "disconnect_contacts": {
      const accountId = a.accountId as number;
      const at = mockContactServers.findIndex((s) => s.accountId === accountId);
      if (at !== -1) mockContactServers.splice(at, 1);
      emitMockEvent("contacts:updated", { accountId, changed: true });
      return delay(undefined, 100);
    }

    case "list_contact_servers":
      return delay(structuredClone(mockContactServers), 40);

    case "set_address_book_enabled": {
      for (const s of mockContactServers) {
        const book = s.addressBooks.find((b) => b.id === (a.addressBookId as number));
        if (book) {
          book.enabled = a.enabled as boolean;
          emitMockEvent("contacts:updated", { accountId: s.accountId, changed: true });
        }
      }
      return delay(undefined, 60);
    }

    case "contacts_sync_now": {
      const accountId = a.accountId as number | null | undefined;
      for (const s of mockContactServers) {
        if (accountId != null && s.accountId !== accountId) continue;
        s.lastSyncedAt = Date.now();
        s.lastError = null;
        // The real backend reports back when the pull finishes.
        setTimeout(() => emitMockEvent("contacts:updated", { accountId: s.accountId, changed: false }), 600);
      }
      return delay(undefined, 150);
    }

    case "get_contact_card": {
      const email = ((a.email as string) ?? "").toLowerCase();
      const enabled = new Set(
        mockContactServers.flatMap((s) =>
          s.addressBooks.filter((b) => b.enabled).map((b) => b.displayName),
        ),
      );
      const hit = mockCards.find(
        (c) => enabled.has(c.book) && c.card.emails.some((e) => e.email === email),
      );
      return delay(hit ? structuredClone(hit.card) : null, 30);
    }

    case "list_calendar_logins": {
      const logins: CalendarLogin[] = [];
      for (const cal of mockCalendars) {
        const origin = new URL(cal.url).origin;
        let login = logins.find((l) => l.accountId === cal.accountId);
        if (!login) {
          login = {
            accountId: cal.accountId,
            username: accounts.find((x) => x.id === cal.accountId)?.email ?? "",
            origin,
          };
          logins.push(login);
        }
      }
      return delay(logins, 30);
    }

    case "take_pending_mailtos":
      return [];

    case "ui_ready":
      return delay(undefined, 10);

    case "cinema_close":
      return delay(undefined, 10);

    // No second window in the browser fixture; `?composeWindow` (dev) previews
    // the compose-only page with a blank message instead.
    case "open_compose_window":
      throw new Error("Separate windows need the desktop app.");

    case "take_compose_payload":
      return delay({ mode: "new" }, 10);

    case "mcp_status":
      return delay<McpStatus>(
        {
          running: settings.mcpEnabled,
          port: settings.mcpPort,
          url: `http://127.0.0.1:${settings.mcpPort}/mcp`,
          error: null,
          clientCount: settings.mcpEnabled ? 1 : 0,
        },
        40,
      );

    case "mcp_get_token":
    case "mcp_regenerate_token":
      return delay("mock-mcp-token-0123456789abcdef", 40);

    case "mcp_activity":
      return delay<McpCall[]>(
        settings.mcpEnabled
          ? [
              { at: Date.now() - 60_000, client: "claude-code", tool: "search_emails", ok: true, error: null },
              { at: Date.now() - 45_000, client: "claude-code", tool: "get_thread", ok: true, error: null },
            ]
          : [],
        40,
      );

    case "mcp_list_clients":
      return delay<McpClientInfo[]>(
        [
          ["claude-code", "Claude Code", "command", true, "shell"],
          ["claude-desktop", "Claude Desktop", "write", true, "json"],
          ["cursor", "Cursor", "deeplink", true, "json"],
          ["vscode", "VS Code", "deeplink", true, "json"],
          ["vscode-insiders", "VS Code Insiders", "deeplink", false, "json"],
          ["windsurf", "Windsurf", "write", false, "json"],
          ["codex", "Codex CLI", "write", true, "toml"],
          ["gemini", "Gemini CLI", "write", false, "json"],
          ["opencode", "opencode", "write", false, "json"],
          ["lmstudio", "LM Studio", "deeplink", false, "json"],
          ["zed", "Zed", "copy", false, "json"],
          ["cline", "Cline", "copy", false, "json"],
          ["continue", "Continue", "copy", false, "yaml"],
          ["goose", "Goose", "copy", false, "yaml"],
          ["chatgpt", "ChatGPT", "copy", true, "text"],
          ["generic", "Other MCP client", "copy", false, "json"],
        ].map(([id, name, method, detected, snippetLang]) => ({
          id,
          name,
          method,
          detected,
          configPath: null,
          snippetLang,
        })) as McpClientInfo[],
        60,
      );

    case "mcp_client_snippet":
      return delay(
        JSON.stringify(
          {
            mcpServers: {
              comail: {
                url: `http://127.0.0.1:${settings.mcpPort}/mcp`,
                headers: { Authorization: "Bearer mock-mcp-token-0123456789abcdef" },
              },
            },
          },
          null,
          2,
        ),
        40,
      );

    case "mcp_install_client":
      return delay<McpInstallResult>(
        { ok: true, message: "Added (mock)", path: null, openUrl: null },
        200,
      );

    case "ai_status":
      return delay<AiStatus>(
        {
          configured: mockHasAiKey || settings.aiBaseUrl.startsWith("http://")
            || settings.aiBaseUrl.trim().toLowerCase().startsWith("apple:"),
          model: settings.aiModel || "mock/gpt",
          baseUrl: settings.aiBaseUrl,
          appleIntelligence: "available",
          decisionConfigured: settings.decisionProvider !== "off",
          decisionModel:
            settings.decisionProvider === "off"
              ? ""
              : settings.decisionModel ||
                (settings.decisionProvider === "openai"
                  ? "gpt-6-luna"
                  : "typesafe/jev-1.14"),
        },
        80,
      );

    case "latest_verification_code":
      return delay<VerificationCode | null>(
        {
          code: "482913",
          messageId: 1,
          threadId: 1,
          sender: "Acme",
          subject: "Your Acme verification code",
          receivedAt: Date.now() - 60_000,
        },
        40,
      );

    case "set_ai_key":
      mockHasAiKey = typeof a.apiKey === "string" && a.apiKey.trim().length > 0;
      return delay(undefined, 150);

    case "set_decision_key":
      return delay(undefined, 150);

    case "test_decision_provider": {
      const chain = [
        {
          provider: settings.decisionProvider,
          model: settings.decisionModel,
        },
        ...settings.decisionBackups,
      ].filter((e) => e.provider !== "off");
      // The mock pretends Jev is down so the fallback path is visible.
      return delay(
        chain.map((e, i) => {
          const model =
            e.model ||
            (e.provider === "openai" ? "gpt-6-luna" : "typesafe/jev-1.14");
          const down = i === 0 && chain.length > 1;
          return {
            provider: e.provider,
            model,
            ok: !down,
            latencyMs: down ? 0 : 142 + i * 60,
            probability: down ? 0 : 0.97,
            error: down ? "decision api error 503: service unavailable" : "",
          };
        }),
        300,
      );
    }

    case "create_category": {
      const created: Label = {
        id: id(),
        name: String(a.name),
        color: String(a.color),
        position: 1000 + labels.filter((l) => l.isAuto).length,
        keyword: `ComailAutoC${String(a.name).replace(/[^A-Za-z0-9]+/g, "_")}`,
        isAuto: true,
      };
      labels.push(created);
      if (String(a.description).trim())
        settings.aiCategoryDescriptions = {
          ...settings.aiCategoryDescriptions,
          [created.keyword]: String(a.description).trim(),
        };
      return delay({ ...created });
    }

    case "ai_list_models":
      return delay(
        [
          "anthropic/claude-sonnet-5.5",
          "mock/gpt",
          "openai/gpt-6-luna",
          "openai/gpt-6.1-sol",
        ],
        200,
      );

    case "ai_usage_stats": {
      const localDate = (date: Date) =>
        `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
      const days = Array.from({ length: 91 }, (_, index) => {
        const ago = 90 - index;
        const date = new Date();
        date.setHours(12, 0, 0, 0);
        date.setDate(date.getDate() - ago);
        const active = (ago * 17 + 11) % 9 > 1;
        const totalTokens = active ? 900 + ((ago * 7919) % 18_000) : 0;
        return {
          date: localDate(date),
          totalTokens,
          requests: active ? 1 + (ago % 6) : 0,
        };
      });
      const sumLast = (count: number) =>
        days.slice(-count).reduce((n, day) => n + day.totalTokens, 0);
      const out: AiUsageStats = {
        totalTokens: 684_200 + sumLast(91),
        totalRequests: 412 + days.reduce((n, day) => n + day.requests, 0),
        todayTokens: sumLast(1),
        yesterdayTokens: days[days.length - 2]?.totalTokens ?? 0,
        last7DaysTokens: sumLast(7),
        last30DaysTokens: sumLast(30),
        days,
      };
      return delay(out, 100);
    }

    case "email_stats": {
      const localDate = (date: Date) =>
        `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
      const days = Array.from({ length: 365 }, (_, index) => {
        const ago = 364 - index;
        const date = new Date();
        date.setHours(12, 0, 0, 0);
        date.setDate(date.getDate() - ago);
        const weekday = date.getDay();
        const active = weekday !== 0 && (ago * 13 + 5) % 11 > 1;
        return {
          date: localDate(date),
          sent: active ? (ago * 7 + 3) % 6 : 0,
          received: active ? 2 + ((ago * 17 + 9) % 18) : 0,
        };
      });
      const sum = (count: number, key: "sent" | "received") =>
        days.slice(-count).reduce((total, day) => total + day[key], 0);
      const out: EmailStats = {
        totalSent: 1_284 + sum(365, "sent"),
        totalReceived: 8_946 + sum(365, "received"),
        todaySent: sum(1, "sent"),
        todayReceived: sum(1, "received"),
        last7DaysSent: sum(7, "sent"),
        last7DaysReceived: sum(7, "received"),
        last30DaysSent: sum(30, "sent"),
        last30DaysReceived: sum(30, "received"),
        days,
      };
      return delay(out, 100);
    }

    case "ai_plan_automation":
      return delay(mockPlanAutomation(String(a.prompt ?? "")), 450);

    case "set_rule_webhook_token": {
      const ruleId = String(a.ruleId ?? "");
      if (String(a.token ?? "").trim()) mockWebhookTokens.add(ruleId);
      else mockWebhookTokens.delete(ruleId);
      return delay(undefined, 150);
    }

    case "has_rule_webhook_token":
      return delay(mockWebhookTokens.has(String(a.ruleId ?? "")), 40);

    case "test_rule_webhook": {
      // The demo posts nowhere: a URL with "fail" in it is refused, one with
      // "down" is unreachable, anything else answers 200.
      const url = String(a.url ?? "");
      if (!isWebhookUrl(url)) throw new Error("enter the full webhook URL, starting with https://");
      // As comail-core: the saved token goes only where the saved rule posts.
      const ruleId = String(a.ruleId ?? "");
      const savedHook = settings.aiAutomationRules
        .find((r) => r.id === ruleId)
        ?.actions.find((x) => x.kind === "webhook");
      const sentToken =
        String(a.token ?? "").trim() !== "" ||
        (a.useSavedToken === true &&
          mockWebhookTokens.has(ruleId) &&
          savedHook != null &&
          webhookOrigin(savedHook.value) === webhookOrigin(url));
      const result: WebhookTestResult = url.includes("down")
        ? { ok: false, status: null, latencyMs: 0, failure: "connect", detail: "tcp connect error: Connection refused", sentToken }
        : url.includes("fail")
          ? { ok: false, status: 401, latencyMs: 85, failure: null, detail: null, sentToken }
          : { ok: true, status: 200, latencyMs: 140, failure: null, detail: null, sentToken };
      return delay(result, 400);
    }

    case "ai_search_filter": {
      // Resolve sender names against this mailbox and ask only if ambiguous.
      const req = String(a.request ?? "");
      const history = (a.history as { question: string; answer: string }[] | undefined) ?? [];
      const name = /\bfrom\s+([\p{L}.@-]+)/iu.exec(req)?.[1];
      const subject = /"([^"]+)"/.exec(req)?.[1];
      let from = history[history.length - 1]?.answer ?? name;
      if (name && !name.includes("@") && history.length === 0) {
        const contacts = suggestContacts(name, 6, typeof a.accountId === "number" ? a.accountId : undefined);
        if (contacts.length > 1) {
          return delay({
            kind: "ask",
            question: `Which ${name}?`,
            options: contacts.map((c) => ({
              label: c.name ? `${c.name} <${c.email}>` : c.email,
              value: c.email,
            })),
          }, 400);
        }
        from = contacts[0]?.email ?? name;
      }
      const parts = [from && `from:${from}`, subject && `subject:"${subject}"`].filter(Boolean);
      return delay({ kind: "query", query: parts.join(" ") || req }, 400);
    }

    case "ai_command": {
      // Tiny offline stand-in for the intent parser.
      const q = String(a.query ?? "");
      const none = {
        kind: "none",
        summary: null,
        location: null,
        startsAt: null,
        endsAt: null,
        allDay: null,
        to: null,
        subject: null,
        body: null,
        query: null,
        view: null,
      };
      if (/meeting|event|schedule|lunch|dinner|call with/i.test(q)) {
        const place = /\s+(?:at|in)\s+([a-z][^,]*)$/i.exec(q);
        const location = place && !/^(?:noon|midnight|\d)/i.test(place[1]) ? place[1].trim() : null;
        const text = (place && location ? q.slice(0, place.index) : q)
          .replace(/all-day/i, "all day")
          // "create meeting …" → "meeting …": the verb isn't part of the title.
          .replace(/^\s*(?:create|schedule|make|add|book|set ?up|plan)\s+(?:an?\s+)?/i, "");
        const parsed = parseQuickAdd(text);
        const nextHour = new Date();
        nextHour.setHours(nextHour.getHours() + 1, 0, 0, 0);
        const startsAt = parsed?.startsAt ?? nextHour.getTime();
        return delay(
          {
            ...none,
            kind: "create_event",
            summary: parsed?.summary ?? text.trim(),
            startsAt,
            endsAt: parsed?.endsAt ?? startsAt + 60 * 60_000,
            allDay: parsed?.allDay ?? false,
            location,
          },
          500,
        );
      }
      if (/^(email|write|mail)\b/i.test(q)) {
        return delay(
          {
            ...none,
            kind: "compose",
            subject: q.replace(/^(email|write|mail)\s*/i, ""),
          },
          500,
        );
      }
      return delay({ ...none, kind: "search", query: q }, 500);
    }

    case "ai_summarize": {
      const t = threads.find((x) => x.id === a.threadId);
      if (!t) throw new Error(`Thread ${a.threadId} not found`);
      const msgs = t.messages.filter((m) => !m.isDraft);
      const firstLine = (s: string) =>
        (s.split("\n").find((l) => l.trim()) ?? "")
          .trim()
          .replace(/\s+/g, " ")
          .slice(0, 90);
      const timeline = msgs.slice(0, 6).map((m) => ({
        actor: m.isOutgoing ? "You" : (m.from.name ?? m.from.email),
        event: firstLine(m.textBody) || "(no text)",
      }));
      const other = threadSender(t);
      const lastIncoming = [...msgs].reverse().find((m) => !m.isOutgoing);
      const summary = {
        timeline,
        keyPoints: [
          `${msgs.length} message${msgs.length === 1 ? "" : "s"} on "${t.subject}".`,
          `Main correspondent: ${other.name ?? other.email}.`,
          "The thread converges on next steps, with one open question left for you.",
        ],
        nextAction: lastIncoming
          ? `Reply to ${lastIncoming.from.name ?? lastIncoming.from.email} with a decision on the open question.`
          : null,
        proposedReply: lastIncoming
          ? `Thanks for the detail - this looks good to me. Let's go ahead with the plan as outlined; I'll follow up if anything changes on my end.`
          : null,
        calendarSuggestion: null,
      };
      return delay(summary, 900);
    }

    case "ai_quick_replies": {
      if (!settings.aiQuickReplies) return delay([] as string[], 0);
      const t = threads.find((x) => x.id === a.threadId);
      if (!t) throw new Error(`Thread ${a.threadId} not found`);
      return delay(["Sounds good", "Not this week", "Ask for details"], 700);
    }

    case "ai_draft": {
      const instruction = ((a.instruction as string) ?? "").trim();
      const senderName = (a.senderName as string | null) ?? "me";
      const tone = (a.tone as string | undefined) ?? "friendly";
      const length = (a.length as string | undefined) ?? "medium";
      const t = threads.find((x) => x.id === a.threadId);
      const full = t ? (threadSender(t).name ?? threadSender(t).email) : "";
      const first = full.split(" ")[0];
      const greeting = tone === "formal" ? (full ? `Dear ${full},` : "Hello,") : first ? `Hi ${first},` : "Hi,";
      const lower = instruction.toLowerCase();
      const intent = lower.includes("not this week") ? "decline" : lower.includes("ask for details") ? "ask" : "agree";
      const lines: Record<string, Record<string, string[]>> = {
        agree: {
          friendly: ["Thanks for sending this over, it looks great.", "Happy to go ahead as you described.", "I'll take a closer look at the details tonight and flag anything that needs a second pass.", "Let me know if there's anything else you need from me before then."],
          concise: ["Looks good, let's go ahead.", "I'll review the details tonight.", "I'll flag anything that needs changes.", "Nothing else needed from my side."],
          formal: ["Thank you for sending this over.", "I am happy to proceed as you described.", "I will review the details this evening and let you know if anything requires further attention.", "Please let me know if you need anything further from me in the meantime."],
        },
        decline: {
          friendly: ["Thanks for thinking of me here.", "This week is packed on my end, so I can't take it on right now.", "Could we pick it back up early next week instead?", "I'll send over a couple of times that work."],
          concise: ["This week won't work for me.", "Can we move it to early next week?", "I'll send a few times.", "Thanks for understanding."],
          formal: ["Thank you for reaching out.", "Unfortunately, I am unable to take this on this week.", "Would it be possible to revisit it early next week?", "I will follow up with a few times that suit my schedule."],
        },
        ask: {
          friendly: ["Thanks for this, it's a helpful start.", "Could you share a bit more detail before I sign off on it?", "In particular, I'd love to see the numbers behind the main changes.", "Once I have those I can get back to you quickly."],
          concise: ["Thanks.", "Can you send more detail first?", "Mainly the numbers behind the changes.", "I'll reply once I have them."],
          formal: ["Thank you for sending this.", "Before I approve it, could you please share some additional detail?", "In particular, I would appreciate the figures behind the main changes.", "I will respond promptly once I have reviewed them."],
        },
      };
      const sentences = lines[intent][tone] ?? lines[intent].friendly;
      const count = length === "short" ? 2 : length === "long" ? 4 : 3;
      const picked = sentences.slice(0, count);
      const body = length === "long" ? `${picked.slice(0, 2).join(" ")}\n\n${picked.slice(2).join(" ")}` : picked.join(" ");
      const closing = tone === "formal" ? "Kind regards," : tone === "concise" ? "Thanks," : "Best,";
      // With a signature to append, the mock ends at the last paragraph (the
      // real prompt tells the model to skip its own sign-off).
      const signOff = a.hasSignature ? "" : `\n\n${closing}\n${senderName.split(" ")[0]}`;
      const text = `${greeting}\n\n${body}${signOff}`;
      const requestId = a.requestId as string | undefined;
      if (!requestId) return delay(text, 900);
      // Stream like the desktop app: a short think, then word chunks.
      return new Promise<string>((resolve) => {
        const words = text.split(/(?<=\s)/);
        let i = 0;
        const tick = () => {
          if (i >= words.length) return resolve(text);
          const chunk = words.slice(i, i + 3).join("");
          i += 3;
          emitMockEvent("ai:draft:token", { requestId, delta: chunk });
          setTimeout(tick, 45);
        };
        setTimeout(tick, 600);
      });
    }

    case "detect_language": {
      // The desktop app asks Apple's on-device recognizer; the preview guesses
      // from scripts and common words.
      const text = ((a.text as string) ?? "").toLowerCase();
      const scripts: [RegExp, string][] = [[/[\u3040-\u30ff]/, "ja"], [/[\uac00-\ud7af]/, "ko"], [/[\u4e00-\u9fff]/, "zh-Hans"], [/[\u0400-\u04ff]/, "ru"], [/[\u0600-\u06ff]/, "ar"], [/[\u0e00-\u0e7f]/, "th"]];
      for (const [re, code] of scripts) if (re.test(text)) return delay({ code, confidence: 0.95 }, 20);
      const words = text.match(/[\p{L}']+/gu) ?? [];
      const lists: Record<string, string[]> = {
        en: ["the", "and", "is", "you", "of", "to", "with", "for", "this", "that"],
        fr: ["le", "la", "les", "et", "est", "pour", "avec", "une", "des", "vous", "nous"],
        es: ["el", "los", "las", "y", "es", "para", "con", "una", "del", "por", "que"],
        de: ["der", "die", "das", "und", "ist", "nicht", "mit", "ihr", "für", "wir"],
        vi: ["và", "của", "là", "không", "được", "các", "những", "cho", "với", "bạn", "anh", "chị"],
      };
      let best = "en";
      let bestScore = 0;
      for (const [code, list] of Object.entries(lists)) {
        const score = words.filter((w) => list.includes(w)).length;
        if (score > bestScore) [best, bestScore] = [code, score];
      }
      return delay(bestScore >= 2 ? { code: best, confidence: Math.min(0.99, 0.5 + bestScore / 20) } : null, 20);
    }

    case "ai_translate": {
      const text = ((a.text as string) ?? "").trim();
      const target = a.targetName as string;
      const requestId = a.requestId as string | undefined;
      // A stand-in: the preview has no model, so each paragraph is marked as
      // translated rather than really translated.
      const out = text
        .split(/\n\n+/)
        .map((p) => `[${target}] ${p}`)
        .join("\n\n");
      const result = { text: out, source: (a.source as string | null) ?? "fr", engine: "mock/gpt" };
      if (!requestId) return delay(result, 700);
      return new Promise((resolve) => {
        const parts = out.split(/(?<=\s)/);
        let i = 0;
        const tick = () => {
          if (i >= parts.length) return resolve(result);
          emitMockEvent("ai:translate:token", { requestId, delta: parts.slice(i, i + 4).join("") });
          i += 4;
          setTimeout(tick, 40);
        };
        setTimeout(tick, 450);
      });
    }

    case "ai_draft_actions": {
      // Suggest an event when the draft mentions a day or time, so the
      // calendar chip is visible in dev.
      const draft = (a.draft as string) ?? "";
      if (!/\b(mon|tue|wed|thu|fri|sat|sun)[a-z]*day\b|\btomorrow\b|\b\d{1,2}(:\d{2})?\s?(am|pm)\b/i.test(draft)) {
        return delay([], 600);
      }
      const d = new Date(Date.now() + 86_400_000);
      const day = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
      return delay(
        [
          {
            kind: "create_event",
            title: "Follow-up call",
            start: `${day}T15:00`,
            end: `${day}T15:30`,
            allDay: false,
            location: null,
            description: null,
          },
        ],
        600,
      );
    }

    case "ai_proofread": {
      // Naive copy-edit so the flow is visible in dev: fix a few classic
      // typos, double spaces, and lowercase standalone "i".
      const body = (a.body as string) ?? "";
      const fixed = body
        .replace(/\bteh\b/g, "the")
        .replace(/\brecieve\b/g, "receive")
        .replace(/\bdont\b/g, "don't")
        .replace(/\bim\b/gi, "I'm")
        .replace(/\bi\b/g, "I")
        .replace(/ {2,}/g, " ");
      return delay(fixed, 900);
    }

    case "ai_signature": {
      const name = ((a.name as string) ?? "").trim();
      const email = ((a.email as string) ?? "").trim();
      return delay(
        `Best,\n${name || "Your name"}${email ? `\n${email}` : ""}`,
        900,
      );
    }

    case "assistant_send":
      return delay(
        mockAssistant.send(
          (a.chatId as string | null) ?? null,
          (a.text as string) ?? "",
          (a.accountId as number | null | undefined) ?? null,
        ),
      );

    case "assistant_stop":
      mockAssistant.stop(a.turnId as string);
      return delay(undefined);

    case "assistant_decide":
      mockAssistant.decide(
        a.turnId as string,
        a.stepId as string,
        a.approve as boolean,
        (a.note as string | null | undefined) ?? null,
      );
      return delay(undefined);

    case "assistant_list":
      return delay(mockAssistant.list());

    case "assistant_get":
      return delay(mockAssistant.get(a.chatId as string));

    case "assistant_rename":
      mockAssistant.rename(a.chatId as string, a.title as string);
      return delay(undefined);

    case "assistant_delete":
      mockAssistant.remove(a.chatId as string);
      return delay(undefined);

    case "embedding_status": {
      // After a Rebuild, pretend to re-embed the mailbox over ~12s so the
      // indexing indicator and progress bar can be seen in the browser.
      const total = threads.length;
      const elapsed = mockReindexStartedAt ? Date.now() - mockReindexStartedAt : Infinity;
      const done = Math.min(total, Math.floor((elapsed / MOCK_REINDEX_MS) * total));
      const enabled = settings.embeddingBackend === "local";
      const model = settings.embeddingModel || "bge-small-en-v1.5";
      const download = enabled
        ? mockModelDownload(model)
        : { modelOnDisk: model === "bge-small-en-v1.5", downloading: false, downloadBytes: 0, downloadTotal: 0 };
      return delay(
        {
          enabled,
          model,
          total,
          embedded: done,
          pending: total - done,
          ready: enabled && !download.downloading,
          ...download,
        },
        30,
      );
    }

    case "semantic_reindex":
      mockReindexStartedAt = Date.now();
      return delay(threads.length, 50);

    case "ai_learn_voice": {
      const profile =
        "- Greets by first name, signs off with “Cheers”\n" +
        "- Warm but brief; 1–2 short paragraphs\n" +
        "- Rarely uses exclamation marks; no emoji\n" +
        "- Often opens with a quick thanks";
      settings = {
        ...settings,
        voiceProfile: profile,
        voiceLearnedAt: Date.now(),
      };
      return delay(profile, 900);
    }

    case "server_status":
    case "server_check":
    case "server_connect":
    case "server_connect_link":
    case "server_set_up":
    case "server_recovery_key":
    case "server_recovery_key_save":
    case "server_recovery_key_confirm":
    case "server_opens_check":
    case "server_pairing_code":
    case "server_devices":
    case "server_revoke_device":
    case "server_move_preview":
    case "server_move_start":
    case "server_move_progress":
    case "server_move_cancel":
    case "server_move_give_up":
    case "server_disconnect":
    case "server_host_status":
    case "server_host_start":
    case "server_host_stop":
      return mockServer(cmd, a, {
        accounts: mockComputerIsEmpty() ? [] : accounts,
        drafts: threads.flatMap((t) => t.messages).filter((m) => m.isDraft && !pendingSends.has(m.id)).length,
        scheduled: [...pendingSends.values()].map((p) => ({
          draftId: p.draftId, subject: getDraft(p.draftId).subject, sendAt: p.dispatchAt,
        })),
        snoozed: threads.filter((t) => t.snoozedUntil != null).length,
      });

    default:
      throw new Error(`mockInvoke: unimplemented command "${cmd satisfies never}"`);
  }
}

/** Mock "Start comail when I sign in" login item. */
let mockAutostart = false;

/** Mock semantic index rebuild: when it started, and how long it takes. */
let mockReindexStartedAt = 0;
const MOCK_REINDEX_MS = 12_000;

/** Mock model downloads: picking a non-bundled model "downloads" it over
 *  ~10s the first time, so the Settings notice and progress can be seen. */
const mockModelDownloads = new Map<string, number>();
const MOCK_DOWNLOAD_MS = 10_000;
const MOCK_DOWNLOAD_BYTES = 91_000_000;
function mockModelDownload(model: string) {
  if (model === "bge-small-en-v1.5") return { modelOnDisk: true, downloading: false, downloadBytes: 0, downloadTotal: 0 };
  if (!mockModelDownloads.has(model)) mockModelDownloads.set(model, Date.now());
  const elapsed = Date.now() - mockModelDownloads.get(model)!;
  if (elapsed >= MOCK_DOWNLOAD_MS) return { modelOnDisk: true, downloading: false, downloadBytes: 0, downloadTotal: 0 };
  return {
    modelOnDisk: false,
    downloading: true,
    downloadBytes: Math.floor((elapsed / MOCK_DOWNLOAD_MS) * MOCK_DOWNLOAD_BYTES),
    downloadTotal: MOCK_DOWNLOAD_BYTES,
  };
}

// Tiny embedded fixtures so the preview modal demos every payload kind in a
// plain browser: a valid six-page PDF (page 1 has a web link, a link to
// page 3, a sticky-note comment and a highlighted comment) and a 320x200
// gradient PNG.
const MOCK_PDF_B64 =
  "JVBERi0xLjQKMSAwIG9iago8PCAvVHlwZSAvQ2F0YWxvZyAvUGFnZXMgMiAwIFIgPj4KZW5kb2JqCjIgMCBvYmoKPDwgL1R5cGUgL1BhZ2VzIC9LaWRzIFszIDAgUiA1IDAgUiA3IDAgUiA5IDAgUiAxMSAwIFIgMTMgMCBSXSAvQ291bnQgNiA+PgplbmRvYmoKMyAwIG9iago8PCAvVHlwZSAvUGFnZSAvUGFyZW50IDIgMCBSIC9NZWRpYUJveCBbMCAwIDYxMiA3OTJdIC9Db250ZW50cyA0IDAgUiAvQW5ub3RzIFsxNiAwIFIgMTcgMCBSIDE4IDAgUiAxOSAwIFJdIC9SZXNvdXJjZXMgPDwgL0ZvbnQgPDwgL0YxIDE1IDAgUiA+PiA+PiA+PgplbmRvYmoKNCAwIG9iago8PCAvTGVuZ3RoIDg1NiA+PgpzdHJlYW0KQlQgL0YxIDMwIFRmIDcyIDcwMCBUZCAoUTMgUm9hZG1hcCBSZXZpZXcpIFRqIEVUIEJUIC9GMSAxNCBUZiA3MiA2NjAgVGQgKFBhZ2UgMSBvZiA2IC0gTm9ydGhiZWFtIHByb2R1Y3QgdGVhbSkgVGogRVQgMC40NCAwLjMwIDAuNzEgcmcgNzIgNjAwIDQ2OCA2IHJlIGYgQlQgL0YxIDEyIFRmIDcyIDU2MCBUZCAoLSBTaGlwIHRoZSBwZXItYWNjb3VudCByZWNvbm5lY3QgZ2F0ZSBpbiBPY3RvYmVyKSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgNTMyIFRkICgtIEN1dCBzZWFyY2ggbGF0ZW5jeSB0byB1bmRlciA1MCBtcykgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDUwNCBUZCAoLSBDb25maXJtIHR3byBiYWNrZW5kIGhpcmVzKSAgICAgICAgICAgICBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgNDc2IFRkICgtIE1vdmUgYmlsbGluZyB3b3JrIHRvIFE0KSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgNDQ4IFRkICgtIEJldGEgZm9yIDIwMCB0ZWFtcyBpbiBOb3ZlbWJlcikgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDQyMCBUZCAoLSBPZmZsaW5lIGVkaXRzIGZvciBzaGFyZWQgZHJhZnRzKSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgMzkyIFRkICgtIFNlY3VyaXR5IHJldmlldyB3aXRoIGFuIG91dHNpZGUgZmlybSkgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDM2NCBUZCAoLSBSZXRpcmUgdGhlIG9sZCBpbXBvcnQgc2VydmljZSkgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDMzNiBUZCAoLSBXZWVrbHkgbnVtYmVycyBpbiB0aGUgdGVhbSBjaGFubmVsKSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgMzA4IFRkICgtIEZpbmFsIGdvIG9yIG5vLWdvIG9uIDE4IERlY2VtYmVyKSBUaiBFVCBCVCAvRjEgMTAgVGYgMjkwIDQwIFRkICgxKSBUaiBFVAplbmRzdHJlYW0KZW5kb2JqCjUgMCBvYmoKPDwgL1R5cGUgL1BhZ2UgL1BhcmVudCAyIDAgUiAvTWVkaWFCb3ggWzAgMCA2MTIgNzkyXSAvQ29udGVudHMgNiAwIFIgL1Jlc291cmNlcyA8PCAvRm9udCA8PCAvRjEgMTUgMCBSID4+ID4+ID4+CmVuZG9iago2IDAgb2JqCjw8IC9MZW5ndGggODU3ID4+CnN0cmVhbQpCVCAvRjEgMzAgVGYgNzIgNzAwIFRkIChTeW5jIGVuZ2luZSBtaWxlc3RvbmVzKSBUaiBFVCBCVCAvRjEgMTQgVGYgNzIgNjYwIFRkIChQYWdlIDIgb2YgNiAtIE5vcnRoYmVhbSBwcm9kdWN0IHRlYW0pIFRqIEVUIDAuNDQgMC4zMCAwLjcxIHJnIDcyIDYwMCA0NjggNiByZSBmIEJUIC9GMSAxMiBUZiA3MiA1NjAgVGQgKC0gT25lIHJlY29ubmVjdCBnYXRlIHBlciBhY2NvdW50KSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgNTMyIFRkICgtIFJhbmRvbSB3YWl0IG9mIDAgdG8gMyBzZWNvbmRzIGJlZm9yZSBhIHJldHJ5KSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgNTA0IFRkICgtIEF0IG1vc3QgdGhyZWUgY29ubmVjdGlvbnMgcGVyIHNlcnZlcikgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDQ3NiBUZCAoLSBBcmNoaXZlIGJhY2tmaWxsIHJ1bnMgYWZ0ZXIgdGhlIGluYm94KSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgNDQ4IFRkICgtIEFsZXJ0IHdoZW4gYSBmb2xkZXIgaXMgYW4gaG91ciBiZWhpbmQpIFRqIEVUIEJUIC9GMSAxMiBUZiA3MiA0MjAgVGQgKC0gUmVwbGF5IHF1ZXVlZCBhY3Rpb25zIGluIG9yZGVyKSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgMzkyIFRkICgtIFRlc3Qgb24gc2xvdyBhbmQgZHJvcHBlZCBuZXR3b3JrcykgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDM2NCBUZCAoLSBSb2xsIG91dCB0byAxMCBwZXJjZW50IGZpcnN0KSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgMzM2IFRkICgtIFdhdGNoIGJhdHRlcnkgdXNlIG9uIGxhcHRvcHMpIFRqIEVUIEJUIC9GMSAxMiBUZiA3MiAzMDggVGQgKC0gV3JpdGUgdXAgd2hhdCB3ZSBsZWFybmVkKSBUaiBFVCBCVCAvRjEgMTAgVGYgMjkwIDQwIFRkICgyKSBUaiBFVAplbmRzdHJlYW0KZW5kb2JqCjcgMCBvYmoKPDwgL1R5cGUgL1BhZ2UgL1BhcmVudCAyIDAgUiAvTWVkaWFCb3ggWzAgMCA2MTIgNzkyXSAvQ29udGVudHMgOCAwIFIgL1Jlc291cmNlcyA8PCAvRm9udCA8PCAvRjEgMTUgMCBSID4+ID4+ID4+CmVuZG9iago4IDAgb2JqCjw8IC9MZW5ndGggODE3ID4+CnN0cmVhbQpCVCAvRjEgMzAgVGYgNzIgNzAwIFRkIChIZWFkY291bnQgYXNrKSBUaiBFVCBCVCAvRjEgMTQgVGYgNzIgNjYwIFRkIChQYWdlIDMgb2YgNiAtIE5vcnRoYmVhbSBwcm9kdWN0IHRlYW0pIFRqIEVUIDAuNDQgMC4zMCAwLjcxIHJnIDcyIDYwMCA0NjggNiByZSBmIEJUIC9GMSAxMiBUZiA3MiA1NjAgVGQgKC0gVHdvIHNlbmlvciBiYWNrZW5kIGVuZ2luZWVycykgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDUzMiBUZCAoLSBPbmUgY29udHJhY3RvciBmb3IgdGhlIGJpbGxpbmcgbW92ZSkgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDUwNCBUZCAoLSBObyBjaGFuZ2UgdG8gdGhlIGRlc2lnbiB0ZWFtKSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgNDc2IFRkICgtIEludGVydmlld3MgZmluaXNoIGluIE5vdmVtYmVyKSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgNDQ4IFRkICgtIE9mZmVycyBvdXQgYnkgMSBEZWNlbWJlcikgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDQyMCBUZCAoLSBCdWRnZXQgaGVsZCBhdCB0aGUgUTIgbGV2ZWwpIFRqIEVUIEJUIC9GMSAxMiBUZiA3MiAzOTIgVGQgKC0gT25ib2FyZGluZyBwbGFuIHJlYWR5IGJlZm9yZSBkYXkgb25lKSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgMzY0IFRkICgtIE9uZSBvbi1jYWxsIHJvdGF0aW9uLCBub3QgdHdvKSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgMzM2IFRkICgtIFJldmlldyB0aGUgcGxhbiBhZ2FpbiBpbiBKYW51YXJ5KSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgMzA4IFRkICgtIE9wZW4gcXVlc3Rpb246IHN1cHBvcnQgaG91cnMpIFRqIEVUIEJUIC9GMSAxMCBUZiAyOTAgNDAgVGQgKDMpIFRqIEVUCmVuZHN0cmVhbQplbmRvYmoKOSAwIG9iago8PCAvVHlwZSAvUGFnZSAvUGFyZW50IDIgMCBSIC9NZWRpYUJveCBbMCAwIDYxMiA3OTJdIC9Db250ZW50cyAxMCAwIFIgL1Jlc291cmNlcyA8PCAvRm9udCA8PCAvRjEgMTUgMCBSID4+ID4+ID4+CmVuZG9iagoxMCAwIG9iago8PCAvTGVuZ3RoIDg0NCA+PgpzdHJlYW0KQlQgL0YxIDMwIFRmIDcyIDcwMCBUZCAoTGF0ZW5jeSBiZW5jaG1hcmtzKSBUaiBFVCBCVCAvRjEgMTQgVGYgNzIgNjYwIFRkIChQYWdlIDQgb2YgNiAtIE5vcnRoYmVhbSBwcm9kdWN0IHRlYW0pIFRqIEVUIDAuNDQgMC4zMCAwLjcxIHJnIDcyIDYwMCA0NjggNiByZSBmIEJUIC9GMSAxMiBUZiA3MiA1NjAgVGQgKC0gSW5ib3ggb3BlbnMgaW4gMzggbXMgb24gYXZlcmFnZSkgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDUzMiBUZCAoLSBTZWFyY2g6IDQ2IG1zIGZvciBvbmUgd29yZCkgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDUwNCBUZCAoLSBTZWFyY2g6IDcxIG1zIGZvciBhIHF1ZXN0aW9uKSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgNDc2IFRkICgtIFNsb3dlc3QgNSBwZXJjZW50IHN0YXkgd2l0aGluIDMgcGVyY2VudCkgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDQ0OCBUZCAoLSBGaXJzdCBzeW5jIG9mIDUwLDAwMCBlbWFpbHM6IDkgbWludXRlcykgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDQyMCBUZCAoLSBNZW1vcnkgc3RlYWR5IGFmdGVyIDI0IGhvdXJzKSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgMzkyIFRkICgtIE1lYXN1cmVkIG9uIGEgZm91ci15ZWFyLW9sZCBsYXB0b3ApIFRqIEVUIEJUIC9GMSAxMiBUZiA3MiAzNjQgVGQgKC0gTWFyY2ggbnVtYmVycyBmb3IgY29tcGFyaXNvbikgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDMzNiBUZCAoLSBOZXh0IHJ1biBpbiB0aGUgZmlyc3Qgd2VlayBvZiBOb3ZlbWJlcikgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDMwOCBUZCAoLSBSYXcgZGF0YSBpbiB0aGUgYXR0YWNoZWQgbG9nKSBUaiBFVCBCVCAvRjEgMTAgVGYgMjkwIDQwIFRkICg0KSBUaiBFVAplbmRzdHJlYW0KZW5kb2JqCjExIDAgb2JqCjw8IC9UeXBlIC9QYWdlIC9QYXJlbnQgMiAwIFIgL01lZGlhQm94IFswIDAgNjEyIDc5Ml0gL0NvbnRlbnRzIDEyIDAgUiAvUmVzb3VyY2VzIDw8IC9Gb250IDw8IC9GMSAxNSAwIFIgPj4gPj4gPj4KZW5kb2JqCjEyIDAgb2JqCjw8IC9MZW5ndGggODMwID4+CnN0cmVhbQpCVCAvRjEgMzAgVGYgNzIgNzAwIFRkIChCaWxsaW5nIC0gbW92ZWQgdG8gUTQpIFRqIEVUIEJUIC9GMSAxNCBUZiA3MiA2NjAgVGQgKFBhZ2UgNSBvZiA2IC0gTm9ydGhiZWFtIHByb2R1Y3QgdGVhbSkgVGogRVQgMC40NCAwLjMwIDAuNzEgcmcgNzIgNjAwIDQ2OCA2IHJlIGYgQlQgL0YxIDEyIFRmIDcyIDU2MCBUZCAoLSBIaXJpbmcgdGFrZXMgbG9uZ2VyIHRoYW4gcGxhbm5lZCkgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDUzMiBUZCAoLSBBIHByb3ZpZGVyIGNoYW5nZXMgaXRzIHNpZ24taW4pIFRqIEVUIEJUIC9GMSAxMiBUZiA3MiA1MDQgVGQgKC0gQmlsbGluZyBtb3ZlIHNsaXBzIGludG8gUTEpIFRqIEVUIEJUIC9GMSAxMiBUZiA3MiA0NzYgVGQgKC0gVG9vIG1hbnkgYWxlcnRzLCB0b28gZmV3IHBlb3BsZSkgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDQ0OCBUZCAoLSBTZWFyY2ggaW5kZXggZ3Jvd3MgZmFzdGVyIHRoYW4gZXhwZWN0ZWQpIFRqIEVUIEJUIC9GMSAxMiBUZiA3MiA0MjAgVGQgKC0gQSBzZWN1cml0eSBmaW5kaW5nIGNsb3NlIHRvIGxhdW5jaCkgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDM5MiBUZCAoLSBIb2xpZGF5IHdlZWtzIGluIERlY2VtYmVyKSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgMzY0IFRkICgtIE9uZSBwZXJzb24ga25vd3MgdGhlIGltcG9ydCBjb2RlKSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgMzM2IFRkICgtIENvc3RzIG9mIHRoZSBuZXcgdGVzdCBtYWNoaW5lcykgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDMwOCBUZCAoLSBFYWNoIHJpc2sgaGFzIGFuIG93bmVyKSBUaiBFVCBCVCAvRjEgMTAgVGYgMjkwIDQwIFRkICg1KSBUaiBFVAplbmRzdHJlYW0KZW5kb2JqCjEzIDAgb2JqCjw8IC9UeXBlIC9QYWdlIC9QYXJlbnQgMiAwIFIgL01lZGlhQm94IFswIDAgNjEyIDc5Ml0gL0NvbnRlbnRzIDE0IDAgUiAvUmVzb3VyY2VzIDw8IC9Gb250IDw8IC9GMSAxNSAwIFIgPj4gPj4gPj4KZW5kb2JqCjE0IDAgb2JqCjw8IC9MZW5ndGggNzgxID4+CnN0cmVhbQpCVCAvRjEgMzAgVGYgNzIgNzAwIFRkIChOZXh0IHN0ZXBzKSBUaiBFVCBCVCAvRjEgMTQgVGYgNzIgNjYwIFRkIChQYWdlIDYgb2YgNiAtIE5vcnRoYmVhbSBwcm9kdWN0IHRlYW0pIFRqIEVUIDAuNDQgMC4zMCAwLjcxIHJnIDcyIDYwMCA0NjggNiByZSBmIEJUIC9GMSAxMiBUZiA3MiA1NjAgVGQgKC0gQ29tbWVudHMgZnJvbSBldmVyeW9uZSBieSA2IHBtKSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgNTMyIFRkICgtIExvY2sgdGhlIGRlY2sgdG9uaWdodCkgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDUwNCBUZCAoLSBTaGFyZSBpdCB3aXRoIHRoZSBib2FyZCBvbiBNb25kYXkpIFRqIEVUIEJUIC9GMSAxMiBUZiA3MiA0NzYgVGQgKC0gQm9vayB0aGUgb2Zmc2l0ZSBpbiBTaW50cmEpIFRqIEVUIEJUIC9GMSAxMiBUZiA3MiA0NDggVGQgKC0gU2VuZCBvZmZlcnMgdG8gYm90aCBjYW5kaWRhdGVzKSBUaiBFVCBCVCAvRjEgMTIgVGYgNzIgNDIwIFRkICgtIFN0YXJ0IHRoZSByZWNvbm5lY3QgZ2F0ZSkgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDM5MiBUZCAoLSBNb3ZlIHRoZSBiaWxsaW5nIHRpY2tldHMpIFRqIEVUIEJUIC9GMSAxMiBUZiA3MiAzNjQgVGQgKC0gU2V0IHRoZSBkYXRlIGZvciB0aGUgYmV0YSkgVGogRVQgQlQgL0YxIDEyIFRmIDcyIDMzNiBUZCAoLSBUZWxsIHN1cHBvcnQgd2hhdCBpcyBjb21pbmcpIFRqIEVUIEJUIC9GMSAxMiBUZiA3MiAzMDggVGQgKC0gTWVldCBhZ2FpbiBpbiB0d28gd2Vla3MpIFRqIEVUIEJUIC9GMSAxMCBUZiAyOTAgNDAgVGQgKDYpIFRqIEVUCmVuZHN0cmVhbQplbmRvYmoKMTUgMCBvYmoKPDwgL1R5cGUgL0ZvbnQgL1N1YnR5cGUgL1R5cGUxIC9CYXNlRm9udCAvSGVsdmV0aWNhID4+CmVuZG9iagoxNiAwIG9iago8PCAvVHlwZSAvQW5ub3QgL1N1YnR5cGUgL0xpbmsgL1JlY3QgWzcwIDU1NSAyNTAgNTc0XSAvQm9yZGVyIFswIDAgMF0gL0EgPDwgL1MgL1VSSSAvVVJJIChodHRwczovL2V4YW1wbGUuY29tL3EzLXJvYWRtYXApID4+ID4+CmVuZG9iagoxNyAwIG9iago8PCAvVHlwZSAvQW5ub3QgL1N1YnR5cGUgL0xpbmsgL1JlY3QgWzcwIDUyNyAyNTAgNTQ2XSAvQm9yZGVyIFswIDAgMF0gL0Rlc3QgWzcgMCBSIC9GaXRdID4+CmVuZG9iagoxOCAwIG9iago8PCAvVHlwZSAvQW5ub3QgL1N1YnR5cGUgL1RleHQgL1JlY3QgWzUwMCA2OTIgNTIwIDcxMl0gL05hbWUgL0NvbW1lbnQgL09wZW4gZmFsc2UgL0MgWzEgMC44NSAwLjJdIC9UIChBbmEgTW9yZWF1KSAvTSAoRDoyMDI2MTEyOTEwMTUwMCkgL0NvbnRlbnRzIChDYW4gd2UgY29uZmlybSB0aGUgaGVhZGNvdW50IG51bWJlcnMgb24gc2xpZGUgMyBiZWZvcmUgVGh1cnNkYXk/KSA+PgplbmRvYmoKMTkgMCBvYmoKPDwgL1R5cGUgL0Fubm90IC9TdWJ0eXBlIC9IaWdobGlnaHQgL1JlY3QgWzcwIDQ5OSAyNTAgNTE4XSAvUXVhZFBvaW50cyBbNzAgNTE4IDI1MCA1MTggNzAgNDk5IDI1MCA0OTldIC9DIFsxIDAuODUgMC4yXSAvVCAoVG9tIE9rYWZvcikgL00gKEQ6MjAyNjExMjkxNDMwMDApIC9Db250ZW50cyAoVGhlc2UgbGF0ZW5jeSBudW1iZXJzIGFyZSBmcm9tIHRoZSBNYXJjaCBiZW5jaG1hcmsgLSBzdGlsbCBjdXJyZW50PykgPj4KZW5kb2JqCnhyZWYKMCAyMAowMDAwMDAwMDAwIDY1NTM1IGYgCjAwMDAwMDAwMDkgMDAwMDAgbiAKMDAwMDAwMDA1OCAwMDAwMCBuIAowMDAwMDAwMTQ3IDAwMDAwIG4gCjAwMDAwMDAzMTIgMDAwMDAgbiAKMDAwMDAwMTIxOSAwMDAwMCBuIAowMDAwMDAxMzQ2IDAwMDAwIG4gCjAwMDAwMDIyNTQgMDAwMDAgbiAKMDAwMDAwMjM4MSAwMDAwMCBuIAowMDAwMDAzMjQ5IDAwMDAwIG4gCjAwMDAwMDMzNzcgMDAwMDAgbiAKMDAwMDAwNDI3MyAwMDAwMCBuIAowMDAwMDA0NDAyIDAwMDAwIG4gCjAwMDAwMDUyODQgMDAwMDAgbiAKMDAwMDAwNTQxMyAwMDAwMCBuIAowMDAwMDA2MjQ2IDAwMDAwIG4gCjAwMDAwMDYzMTcgMDAwMDAgbiAKMDAwMDAwNjQ2MSAwMDAwMCBuIAowMDAwMDA2NTY5IDAwMDAwIG4gCjAwMDAwMDY4MDEgMDAwMDAgbiAKdHJhaWxlcgo8PCAvU2l6ZSAyMCAvUm9vdCAxIDAgUiA+PgpzdGFydHhyZWYKNzA1NwolJUVPRgo=";
const MOCK_PNG_B64 =
  "iVBORw0KGgoAAAANSUhEUgAAAUAAAADICAIAAAAWZq/8AAACgElEQVR4nO3VQQ2AAAADsUHQhgiEoo8nGi5pXzOw3PHc77Ztx2YYRmucA7Ku/9FAjQJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJDmAJD2AeZcwR5nq+niwAAAABJRU5ErkJggg==";

/** Kind-appropriate mock preview, keyed off the attachment's file extension. */
function mockPreview(attachmentId: number): AttachmentPreview {
  let meta: AttachmentMeta | undefined;
  for (const t of threads) {
    for (const m of t.messages) {
      meta = m.attachments.find((x) => x.id === attachmentId);
      if (meta) break;
    }
    if (meta) break;
  }
  const ext = meta?.filename?.split(".").pop()?.toLowerCase() ?? "";
  if (ext === "pdf") return { kind: "pdf", base64: MOCK_PDF_B64 };
  if (["png", "jpg", "jpeg", "gif", "webp", "heic", "svg"].includes(ext)) {
    return { kind: "image", dataUri: meta?.filename ? mockImage(meta.filename) : `data:image/png;base64,${MOCK_PNG_B64}` };
  }
  if (["csv", "tsv", "xlsx", "xls", "ods", "numbers"].includes(ext)) {
    const named = meta?.filename ? mockSheet(meta.filename) : null;
    if (named) return { kind: "sheet", sheets: named };
    return {
      kind: "sheet",
      sheets: [
        {
          name: "Summary",
          rows: [
            ["Region", "Q1", "Q2", "Q3", "Q4 (plan)", "YoY", "Owner", "Notes"],
            ["EMEA", "1,204", "1,380", "1,512", "1,640", "+18%", "Ana Moreau", "Paris office opening pushed to November; hiring two AEs in Berlin"],
            ["Americas", "2,010", "2,144", "2,391", "2,560", "+22%", "Tom Becker", "Enterprise pipeline strong"],
            ["APAC", "845", "930", "1,004", "1,120", "+31%", "Mei Lin", "Singapore partner channel ramping"],
            ["LATAM", "312", "340", "377", "410", "+12%", "Diego Ruiz", ""],
            ["Total", "4,371", "4,794", "5,284", "5,730", "+21%", "", ""],
          ],
          truncated: false,
        },
        {
          name: "Raw",
          rows: [
            ["id", "value"],
            ["1", "42"],
          ],
          truncated: true,
        },
      ],
    };
  }
  if (["md", "markdown", "html", "htm", "docx", "doc", "odt", "rtf", "pages"].includes(ext)) {
    return { kind: "html", html: mockDocHtml(meta?.filename ?? "") };
  }
  if (["pptx", "ppsx"].includes(ext)) {
    return {
      kind: "slides",
      slides: [
        { lines: ["Q3 Roadmap Review", "Northbeam product team", "October 2026"] },
        { lines: ["Sync engine milestones", "Per-account reconnect gate shipped to beta", "IDLE storms down 94% on flaky networks", "Offline outbox GA in November"] },
        { lines: ["Headcount ask", "Two backend hires for sync + search", "Alternative: one hire plus contractor budget", "Decision needed by Oct 30"] },
        { lines: ["Latency benchmarks", "p50 open-thread: 38 ms (was 61 ms)", "p95 search: 140 ms (was 290 ms)"] },
        { lines: ["Billing - moved to Q4"] },
        { lines: [] },
      ],
    };
  }
  if (
    ["txt", "log", "json", "xml", "ics", "eml"].includes(ext) ||
    meta?.mimeType?.startsWith("text/")
  ) {
    const named = meta?.filename ? mockText(meta.filename) : null;
    if (named) return { kind: "text", text: named, truncated: false };
    return {
      kind: "text",
      text: Array.from({ length: 140 }, (_, i) => {
        const ts = `2026-10-17T09:${String(12 + Math.floor(i / 6)).padStart(2, "0")}:${String((i * 7) % 60).padStart(2, "0")}.${String((i * 137) % 1000).padStart(3, "0")}Z`;
        return i % 9 === 4
          ? `${ts} WARN  imap::watcher{account=1 folder="INBOX"} reconnect: idle timeout after 29m59s, retrying with backoff=${(i % 5) + 1}s jitter=${(i * 311) % 3000}ms (gate held by folder="[Gmail]/All Mail")`
          : `${ts} INFO  sync::engine{account=1} ${["fetched 12 headers", "flags updated", "uidnext=48211", "idle started", "condstore modseq=991823"][i % 5]}`;
      }).join("\n"),
      truncated: false,
    };
  }
  if ((meta?.size ?? 0) > 25 * 1024 * 1024) return { kind: "unsupported", reason: "too_large" };
  return { kind: "unsupported", reason: "unsupported_type" };
}

const lastDate = (t: MockThread) => Math.max(0, ...t.messages.map((m) => m.date));

/** Facts a split condition can test, mirroring Rust `RuleSubject::load`. */
function mockConditionSubject(t: MockThread): ConditionSubject {
  const inbound = t.messages
    .filter((m) => !m.isDraft && !m.isOutgoing)
    .sort((x, y) => y.date - x.date);
  return {
    senders: t.messages.map((m) => m.from.email.toLowerCase()),
    recipients: t.messages.flatMap((m) => [...m.to, ...m.cc].map((r) => r.email.toLowerCase())),
    subjects: inbound.map((m) => m.localSubjectPrefix + m.subject),
    labelIds: t.labels,
    isAutomated: inbound[0] ? inbound[0].listUnsubscribe != null : null,
    hasAttachment: t.messages.some((m) => !m.isDraft && m.attachments.length > 0),
  };
}

/** Rules in position order up to (and including) the first match. */
function mockDecide(t: MockThread): RuleTrace[] {
  const subject = mockConditionSubject(t);
  const out: RuleTrace[] = [];
  for (const s of [...splits].sort((x, y) => x.position - y.position || x.id - y.id)) {
    const cond = s.condition ?? queryToCondition(s.query);
    const leaves: RuleTrace["leaves"] = [];
    const walk = (c: RuleCondition) => {
      if (c.kind === "all" || c.kind === "any") c.of.forEach(walk);
      else if (c.kind === "not") walk(c.cond);
      else leaves.push({ condition: c, passed: evaluateCondition(c, subject) });
    };
    walk(cond);
    const matchable = isMatchable(cond);
    const passed = matchable ? conditionMatches(cond, subject) : !!s.ai;
    const aiCheck = !!s.ai && passed;
    const matched = passed && (!s.ai || mockSplitPasses(t, s));
    out.push({
      splitId: s.id,
      name: s.name,
      matched,
      matchable: matchable || !!s.ai,
      leaves,
      aiCheck,
    });
    if (matched) break;
  }
  return out;
}
