// Extra seed for the browser mock: hand-written threads that stress the reader
// (long multi-party threads, nested quotes, code, diffs, RTL and CJK text,
// heavy HTML) and ~9 months of generated history so lists, date groups,
// paging and search have real volume. Deterministic: same data every load.

import type { Address } from "./types";
import { mockAvatar, mockBanner, mockImage } from "./mockMedia";

export interface CorpusMsg {
  from: Address;
  to?: Address[];
  cc?: Address[];
  ago: number;
  body: string;
  html?: string;
  unread?: boolean;
  outgoing?: boolean;
  attachments?: Array<{ name: string; mime: string; size: number }>;
  listUnsubscribe?: string;
  listUnsubscribePost?: string;
  via?: string;
}
type CorpusFolder = "inbox" | "done" | "sent" | "spam" | "trash";
export type AddThread = (
  accountId: number,
  subject: string,
  msgs: CorpusMsg[],
  opts?: { starred?: boolean; folder?: CorpusFolder; snoozedUntil?: number | null },
) => unknown;

const H = 3_600_000;
const D = 24 * H;

const p = (name: string, email: string): Address => ({ name, email });

// Cast (repeats addresses from mock.ts so avatars and contacts line up).
const ana = p("Ana Moreau", "ana@northbeam.com");
const priya = p("Priya Raman", "priya@northbeam.com");
const tom = p("Tom Okafor", "tom@northbeam.com");
const mei = p("Mei Nakamura", "mei@northbeam.com");
const noor = p("Noor Haddad", "noor.haddad@northbeam.com");
const kenji = p("Kenji Watanabe", "kenji@studio-ma.jp");
const sofia = p("Sofia Lindqvist", "sofia@brightline.se");
const elena = p("Elena Petrova", "elena@quietloop.dev");
const marcus = p("Marcus Bell", "marcus.bell@atlaslegal.com");
const ines = p("Inês Duarte", "ines@northbeam.com");
const oskar = p("Oskar Brandt", "oskar@northbeam.com");
const fatima = p("Fatima Zahra El Idrissi", "fatima@northbeam.com");
const diego = p("Diego Ruiz", "diego.ruiz@meridianhealth.org");
const layla = p("Layla Haddad", "layla.haddad@gmail.com");
const minhAnh = p("Nguyễn Minh Anh", "minhanh.nguyen@saigonlabs.vn");
const yuki = p("Yuki Tanaka", "yuki@studio-ma.jp");
const allHands = p("Northbeam All", "all@northbeam.com");
const oncall = p("Pager Bot", "alerts@pulsewatch.io");
const githubBot = p("GitHub", "notifications@github.com");
const metrics = p("Northbeam Metrics", "metrics@northbeam.com");
const parcel = p("Parcelroute", "updates@parcelroute.eu");
const ledger = p("Ledgerline Bank", "statements@ledgerline.bank");

const ME_CONTACTS = [ana, priya, tom, mei, noor, oskar, fatima, ines];

const MIME = {
  pdf: "application/pdf",
  docx: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  xlsx: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
  pptx: "application/vnd.openxmlformats-officedocument.presentationml.presentation",
  png: "image/png",
  jpg: "image/jpeg",
  csv: "text/csv",
  txt: "text/plain",
  zip: "application/zip",
  gz: "application/gzip",
  json: "application/json",
  md: "text/markdown",
} as const;

const shell = (inner: string, bg = "#f4f4f5", width = 600) =>
  `<table width="100%" cellpadding="0" cellspacing="0" style="background:${bg};padding:24px 0;font-family:-apple-system,Segoe UI,Helvetica,Arial,sans-serif"><tr><td align="center">` +
  `<table width="${width}" cellpadding="0" cellspacing="0" style="background:#fff;border-radius:12px;overflow:hidden;border:1px solid #e4e4e7;text-align:left">${inner}</table></td></tr></table>`;

/** "On Tue, 17 Nov 2026 at 09:12, Tom Okafor <tom@…> wrote:" + "> " lines. */
function quote(now: number, ago: number, who: Address, text: string): string {
  const d = new Date(now - ago);
  const when = d.toLocaleString("en-GB", {
    weekday: "short",
    day: "numeric",
    month: "short",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
  const quoted = text
    .split("\n")
    .map((l) => (l.startsWith(">") ? `>${l}` : `> ${l}`))
    .join("\n");
  return `\n\nOn ${when}, ${who.name} <${who.email}> wrote:\n${quoted}`;
}

// ---------------------------------------------------------------------------
// Hand-written complex threads
// ---------------------------------------------------------------------------

function seedComplex(add: AddThread, SELF: Record<number, Address>, now: number) {
  const me = SELF[1]!;
  const me2 = SELF[2]!;

  // 1. Incident thread: 12 messages, code, logs, nested quotes, many files.
  {
    const t0 = 11 * D;
    const m1 = "EU-West sync is degraded. ~38% of accounts stuck in 'connecting'. Paging the sync rotation.\n\nDashboard: https://grafana.northbeam.internal/d/sync-eu\nRunbook: https://runbooks.northbeam.internal/sync/connect-storm";
    const m2 = "Ack, on it. First look: the reconnect gate is held by a folder watcher that never releases it.\n\n```\n2026-11-19T02:14:07.331Z WARN imap::watcher{account=88231 folder=\"[Gmail]/All Mail\"} gate held 300.02s, forcing release\n2026-11-19T02:14:07.332Z ERROR sync::engine{account=88231} reconnect failed: Io(ConnectionReset)\n2026-11-19T02:14:07.519Z WARN imap::watcher{account=88231 folder=\"INBOX\"} waiting on gate (queue=14)\n```\n\nSo the gate is fair but not bounded. One slow folder starves everything else on the account.";
    const m3 = "Confirmed on 3 more accounts. All Gmail, all with All Mail > 400k messages. The SELECT on All Mail takes 280s+ on a cold connection, and we hold the gate across it.";
    const m4 = "Mitigation idea: drop the gate before SELECT, only hold it for LOGIN + capability negotiation. Patch:\n\n```rust\n- let _permit = gate.acquire().await?;\n- let session = connect(&account).await?;\n- session.select(&folder).await?;\n+ let session = {\n+     let _permit = gate.acquire().await?;\n+     connect(&account).await?\n+ }; // permit dropped here\n+ session.select(&folder).await?;\n```\n\nCanary in 10 min if nobody objects.";
    add(
      1,
      "Incident 2026-11-19: EU-West sync outage (SEV-2) - timeline + postmortem",
      [
        { from: oncall, to: [me, tom, mei], ago: t0, body: m1 },
        { from: tom, to: [me, mei, noor], cc: [priya], ago: t0 - 0.2 * H, body: m2 },
        { from: mei, to: [tom, me, noor], cc: [priya], ago: t0 - 0.45 * H, body: m3 + quote(now, t0 - 0.2 * H, tom, m2) },
        { from: me, outgoing: true, to: [tom, mei, noor], cc: [priya], ago: t0 - 0.6 * H, body: m4 + quote(now, t0 - 0.45 * H, mei, m3) },
        {
          from: tom,
          to: [me, mei, noor],
          cc: [priya],
          ago: t0 - 0.7 * H,
          body: "+1, ship the canary. One nit: keep the jitter inside the permit scope or we lose the thundering-herd protection.",
        },
        {
          from: noor,
          to: [me, tom, mei],
          cc: [priya, ana],
          ago: t0 - 1.1 * H,
          body: "Customer comms: Meridian Health and two other enterprise accounts opened tickets. I've posted a status page update. Can someone give me a plain-language ETA?",
        },
        {
          from: me,
          outgoing: true,
          to: [noor, tom, mei],
          cc: [priya, ana],
          ago: t0 - 1.3 * H,
          body: "Canary looks good: connect p95 back to 1.8s, no gate timeouts in 20 min. Full rollout in the next hour. Plain-language ETA for the status page: 'Mail sync is recovering and should be fully back by 05:00 CET.'",
        },
        {
          from: oncall,
          to: [me, tom, mei],
          ago: t0 - 2.4 * H,
          body: "RESOLVED: EU-West sync connect success rate back above 99.5% for 30 minutes.",
        },
        {
          from: mei,
          to: [me, tom, noor, priya, ana],
          ago: t0 - 1 * D,
          body: "Postmortem draft attached, plus the timeline and the heap profile from the worst node. Please comment in the doc by Monday.\n\nTL;DR\n- Trigger: Gmail accounts with very large All Mail folders\n- Root cause: reconnect gate held across a slow SELECT\n- Detection: 14 min (alert threshold too lax)\n- Fix: narrower gate scope (shipped), bounded wait (in review)",
          attachments: [
            { name: "postmortem-2026-11-19.docx", mime: MIME.docx, size: 142_330 },
            { name: "incident-timeline.csv", mime: MIME.csv, size: 4_410 },
            { name: "sync-eu-dashboard-chart.png", mime: MIME.png, size: 388_120 },
            { name: "heap-profile-node7.pb.gz", mime: MIME.gz, size: 9_880_204 },
          ],
        },
        {
          from: priya,
          to: [mei, me, tom, noor, ana],
          ago: t0 - 1.2 * D,
          body: "Thanks Mei. Two asks for the action items:\n\n1. Owner + date for the bounded-wait change\n2. Alert threshold change should go through the alert review, not straight to prod\n\nAlso: let's do the blameless review on Tuesday at 11.",
        },
        {
          from: ana,
          to: [priya, mei, me, tom, noor],
          ago: t0 - 1.4 * D,
          body: "Customer view: Diego from Meridian was actually happy with the comms. Asked for the postmortem summary, I'll send the external version once it's approved.",
        },
        {
          from: tom,
          to: [ana, priya, mei, me, noor],
          ago: t0 - 2 * D,
          body: "Bounded wait is merged (#644). Owner: me, done. Closing my action items." +
            quote(now, t0 - 1.2 * D, priya, "Thanks Mei. Two asks for the action items:\n\n1. Owner + date for the bounded-wait change\n2. Alert threshold change should go through the alert review, not straight to prod"),
        },
      ],
      { starred: true },
    );
  }

  // 2. Code review notification with an HTML diff.
  {
    const line = (kind: " " | "+" | "-", n: string, code: string) => {
      const bg = kind === "+" ? "#e6ffec" : kind === "-" ? "#ffebe9" : "#fff";
      return `<tr style="background:${bg}"><td style="color:#8c959f;padding:0 8px;text-align:right;user-select:none">${n}</td><td style="padding:0 8px;white-space:pre">${kind} ${code.replace(/</g, "&lt;")}</td></tr>`;
    };
    const diff =
      `<table cellpadding="0" cellspacing="0" style="width:100%;font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12px;line-height:20px;border:1px solid #d0d7de;border-radius:6px;overflow:hidden">` +
      `<tr><td colspan="2" style="background:#f6f8fa;padding:6px 10px;border-bottom:1px solid #d0d7de;font-weight:600">src/outbox/retry.rs</td></tr>` +
      line(" ", "41", "pub async fn send_with_retry(job: &Job) -> Result<()> {") +
      line("-", "42", "    for attempt in 0..MAX_ATTEMPTS {") +
      line("+", "42", "    let key = job.idempotency_key();") +
      line("+", "43", "    for attempt in 0..MAX_ATTEMPTS {") +
      line("-", "43", "        match smtp.send(&job.message).await {") +
      line("+", "44", "        match smtp.send_idempotent(&job.message, &key).await {") +
      line(" ", "45", "            Ok(()) => return Ok(()),") +
      line(" ", "46", "            Err(e) if e.is_transient() => backoff(attempt).await,") +
      `</table>`;
    add(1, "[northbeam/sync-engine] Review on PR #640: Outbox retries with idempotency keys", [
      {
        from: githubBot,
        ago: 1 * D + 3 * H,
        body: "@tom-okafor requested changes on this pull request.\n\nsrc/outbox/retry.rs line 44: send_idempotent needs the key persisted before the first attempt, otherwise a crash between attempts sends twice.",
        html: shell(
          `<tr><td style="padding:20px 24px;font-size:14px;color:#1f2328"><p style="margin:0 0 12px"><b>tom-okafor</b> requested changes on this pull request.</p>${diff}` +
            `<div style="border-left:3px solid #d0d7de;padding:8px 12px;margin:12px 0;color:#1f2328"><b>tom-okafor</b> on line 44<br>The key has to be persisted <i>before</i> the first attempt, otherwise a crash between attempts sends twice.</div>` +
            `<p style="font-size:12px;color:#57606a;margin:16px 0 0">Reply to this email directly or <a href="https://github.com/northbeam/sync-engine/pull/640">view it on GitHub</a>.</p></td></tr>`,
          "#ffffff",
        ),
      },
      {
        from: githubBot,
        ago: 1 * D,
        body: "@bd-chen pushed 2 commits.\n\n9f2c1e4 Persist idempotency key before first attempt\n41ab09d Add crash-between-attempts test",
      },
      {
        from: githubBot,
        ago: 20 * H,
        unread: true,
        body: "@tom-okafor approved these changes.\n\nLGTM. Nice test, the crash injection via the fault hook is neat.",
      },
    ]);
  }

  // 3. HTML reply chain, four levels of gmail_quote nesting.
  {
    const bq = (who: string, when: string, inner: string) =>
      `<div class="gmail_quote"><div dir="ltr" class="gmail_attr">On ${when}, ${who} wrote:<br></div><blockquote class="gmail_quote" style="margin:0 0 0 .8ex;border-left:1px solid #ccc;padding-left:1ex">${inner}</blockquote></div>`;
    const lvl4 = `<p>Hi all, v7 of the pricing copy is in the doc. Biggest change: we lead with "your mail stays on your machine" instead of the AI features.</p><ul><li>Free: 1 account, local search</li><li>Pro €8/mo: unlimited accounts, AI, sync</li><li>Team: per-seat, shared splits</li></ul><p>Ana</p>`;
    const lvl3 = `<p>I like the privacy lead. But "stays on your machine" isn't true for sync - can we say <b>"stays yours"</b>?</p>${bq("Ana Moreau &lt;ana@northbeam.com&gt;", "Mon, 23 Nov 2026 at 10:02", lvl4)}`;
    const lvl2 = `<p>Legal is fine with "stays yours" as long as the footnote links the data processing page.</p>${bq("B.D. Chen &lt;bd@northbeam.com&gt;", "Mon, 23 Nov 2026 at 11:40", lvl3)}`;
    const lvl1 = `<p>Great - shipping v7 with "stays yours" Thursday. Last call for comments on the Team tier wording, I'm still not sure "shared splits" means anything to a buyer.</p><p>Ana</p>${bq("Marcus Bell &lt;marcus.bell@atlaslegal.com&gt;", "Tue, 24 Nov 2026 at 16:15", lvl2)}`;
    add(1, "Re: Re: Re: Pricing page copy - v7 (please read before Thursday)", [
      { from: ana, to: [me, marcus, priya], ago: 7 * D, body: "Hi all, v7 of the pricing copy is in the doc.", html: `<div dir="ltr">${lvl4}</div>` },
      { from: me, outgoing: true, to: [ana, marcus, priya], ago: 7 * D - 1.6 * H, body: "I like the privacy lead.", html: `<div dir="ltr">${lvl3}</div>` },
      { from: marcus, to: [me, ana, priya], ago: 6 * D, body: "Legal is fine with 'stays yours'.", html: `<div dir="ltr">${lvl2}</div>` },
      { from: ana, to: [me, marcus, priya], ago: 5 * D + 20 * H, unread: true, body: "Shipping v7 Thursday.", html: `<div dir="ltr">${lvl1}</div>` },
    ]);
  }

  // 4. Invoice with line items, VAT and payment details.
  {
    const rows = [
      ["Focus layout - design rounds 1-3", "3", "2,400.00", "7,200.00"],
      ["Component library (kit mapping)", "1", "3,800.00", "3,800.00"],
      ["Motion study + prototypes", "12 h", "120.00", "1,440.00"],
      ["Usability sessions (5 participants)", "5", "180.00", "900.00"],
    ];
    add(1, "Invoice INV-2026-1142 from Studio Ma - due 15 Dec 2026", [
      {
        from: yuki,
        ago: 2 * D + 5 * H,
        body: "Hello B.D.,\n\nPlease find attached invoice INV-2026-1142 for November (EUR 13,340.00 + VAT reverse charge). Payment terms 14 days.\n\nThank you,\nYuki Tanaka\nStudio Ma · Operations",
        html: shell(
          `<tr><td style="padding:28px 32px"><table width="100%"><tr><td><div style="font-size:20px;font-weight:600">Studio Ma</div><div style="font-size:12px;color:#71717a">2-11-4 Jingumae, Shibuya, Tokyo</div></td>` +
            `<td align="right"><div style="font-size:12px;color:#71717a">Invoice</div><div style="font-size:16px;font-weight:600">INV-2026-1142</div><div style="font-size:12px;color:#71717a">Due 15 Dec 2026</div></td></tr></table>` +
            `<table width="100%" cellpadding="8" style="border-collapse:collapse;margin-top:24px;font-size:13px"><tr style="background:#fafafa;color:#52525b"><th align="left">Description</th><th align="right">Qty</th><th align="right">Rate (EUR)</th><th align="right">Amount</th></tr>` +
            rows.map((r) => `<tr style="border-top:1px solid #f4f4f5"><td>${r[0]}</td><td align="right">${r[1]}</td><td align="right">${r[2]}</td><td align="right">${r[3]}</td></tr>`).join("") +
            `<tr style="border-top:1px solid #e4e4e7"><td colspan="3" align="right" style="color:#52525b">Subtotal</td><td align="right">13,340.00</td></tr>` +
            `<tr><td colspan="3" align="right" style="color:#52525b">VAT (reverse charge)</td><td align="right">0.00</td></tr>` +
            `<tr><td colspan="3" align="right" style="font-weight:600">Total due</td><td align="right" style="font-weight:600;font-size:16px">EUR 13,340.00</td></tr></table>` +
            `<div style="margin-top:20px;padding:12px 14px;background:#fafafa;border-radius:8px;font-size:12px;color:#52525b">Pay by bank transfer, reference <b>INV-2026-1142</b>. Bank details are on the PDF.</div></td></tr>`,
        ),
        attachments: [
          { name: "INV-2026-1142.pdf", mime: MIME.pdf, size: 98_204 },
          { name: "timesheet-november.xlsx", mime: MIME.xlsx, size: 31_200 },
        ],
      },
    ]);
  }

  // 5. Multi-column newsletter with chart image, code, table and sponsor box.
  add(1, "Systems Digest #48: CRDTs in production, IMAP IDLE at scale, and a 40% faster SQLite FTS", [
    {
      from: p("Systems Digest", "digest@systemsdigest.dev"),
      ago: 3 * D + 8 * H,
      body: "Systems Digest #48. This week: CRDTs in production, IMAP IDLE at scale, a 40% faster SQLite FTS.",
      listUnsubscribe: "<https://systemsdigest.dev/u/48>",
      listUnsubscribePost: "List-Unsubscribe=One-Click",
      html: shell(
        `<tr><td><img src="${mockBanner("systems-digest-48", "Systems Digest #48")}" width="640" style="display:block;width:100%;height:auto" alt=""></td></tr>` +
          `<tr><td style="padding:24px 28px;font-size:15px;line-height:1.6;color:#27272a">` +
          `<h2 style="margin:0 0 8px;font-size:20px">1. CRDTs in production, three years later</h2><p>The team behind a popular notes app shares what broke: tombstone growth, clock skew and the day a 40MB document took down sync.</p>` +
          `<blockquote style="margin:16px 0;padding:12px 16px;border-left:4px solid #6e4fd6;background:#f5f3ff;font-style:italic">"The algorithm was never the problem. Garbage collection was."</blockquote>` +
          `<table width="100%" cellpadding="0" cellspacing="0" style="margin:20px 0"><tr>` +
          `<td width="50%" valign="top" style="padding-right:12px"><h3 style="margin:0 0 6px;font-size:16px">2. IMAP IDLE at scale</h3><p style="font-size:14px">One connection per folder doesn't scale past ~200k accounts. NOTIFY (RFC 5465) and a shared connection pool do.</p></td>` +
          `<td width="50%" valign="top" style="padding-left:12px"><h3 style="margin:0 0 6px;font-size:16px">3. Faster SQLite FTS</h3><p style="font-size:14px">Trigram tokenizer + contentless tables cut index size by 38% and p95 query time by 41%.</p></td></tr></table>` +
          `<img src="${mockImage("fts-benchmark-chart.png")}" width="584" style="width:100%;border:1px solid #e4e4e7;border-radius:8px" alt="Benchmark chart">` +
          `<pre style="background:#18181b;color:#e4e4e7;padding:14px;border-radius:8px;font-size:12px;overflow:auto">CREATE VIRTUAL TABLE mail_fts USING fts5(\n  subject, body,\n  content='', tokenize='trigram'\n);</pre>` +
          `<table width="100%" cellpadding="6" style="border-collapse:collapse;font-size:13px;margin:16px 0"><tr style="background:#fafafa"><th align="left">Setup</th><th align="right">Index size</th><th align="right">p95 query</th></tr>` +
          `<tr><td>unicode61</td><td align="right">1.9 GB</td><td align="right">212 ms</td></tr><tr><td>trigram</td><td align="right">2.6 GB</td><td align="right">96 ms</td></tr><tr><td>trigram, contentless</td><td align="right">1.2 GB</td><td align="right">125 ms</td></tr></table>` +
          `<div style="border:1px dashed #d4d4d8;border-radius:8px;padding:14px;font-size:13px;color:#52525b"><b>Sponsor</b> · Tracing that doesn't sample away the one request you need. Try Spanwise free for 30 days.</div>` +
          `<p style="font-size:12px;color:#a1a1aa;margin-top:24px">Forwarded by a friend? <a href="#">Subscribe</a> · <a href="https://systemsdigest.dev/u/48">Unsubscribe</a></p></td></tr>`,
        "#f4f4f5",
        640,
      ),
    },
  ]);

  // 6. Japanese.
  add(1, "来週のデザインレビューについて", [
    {
      from: kenji,
      ago: 1 * D + 6 * H,
      body: "B.D.さん\n\nお疲れさまです。スタジオ・マの渡辺です。\n\n来週木曜日のデザインレビューですが、以下の3点を中心に確認させてください。\n\n1. リーダー画面の開閉アニメーション（0.24秒→0.18秒に短縮）\n2. コマンドバーのヒント表示のタイミング\n3. 空の状態のコピー（英語・日本語）\n\n資料は前日までに共有します。ご都合が悪ければお知らせください。\n\nよろしくお願いいたします。\n渡辺 健二",
    },
    {
      from: me,
      outgoing: true,
      to: [kenji],
      ago: 1 * D + 2 * H,
      body: "渡辺さん\n\nありがとうございます。木曜日で大丈夫です。3点目のコピーは英語版を先に確定させたいので、日本語版は次回でも構いません。\n\nB.D.",
    },
  ]);

  // 7. Arabic, right-to-left (HTML with dir="rtl").
  add(2, "مبروك المولود الجديد! 🎉", [
    {
      from: layla,
      ago: 2 * D + 9 * H,
      body: "مرحباً B.D.،\n\nأردت أن أخبرك أن نور أنجبت طفلة جميلة صباح اليوم! اسمها سلمى، والأم والطفلة بصحة جيدة.\n\nنخطط لزيارة صغيرة يوم السبت القادم إن كنت في المدينة.\n\nمع خالص المحبة،\nليلى",
      html: `<div dir="rtl" style="font-family:'Geeza Pro','Noto Naskh Arabic',Tahoma,sans-serif;font-size:16px;line-height:1.8"><p>مرحباً B.D.،</p><p>أردت أن أخبرك أن نور أنجبت طفلة جميلة صباح اليوم! اسمها <b>سلمى</b>، والأم والطفلة بصحة جيدة.</p><p>نخطط لزيارة صغيرة يوم السبت القادم إن كنت في المدينة.</p><p>مع خالص المحبة،<br>ليلى</p></div>`,
      attachments: [{ name: "salma-first-photo.jpg", mime: MIME.jpg, size: 2_204_118 }],
    },
  ]);

  // 8. Vietnamese.
  add(1, "Lịch họp đối tác tuần sau + tài liệu tích hợp", [
    {
      from: minhAnh,
      ago: 4 * D + 2 * H,
      body: "Chào anh B.D.,\n\nEm gửi anh lịch họp với bên đối tác Saigon Labs tuần sau:\n\n- Thứ Ba 8/12, 15:00 (giờ Việt Nam): demo tích hợp đồng bộ lịch\n- Thứ Năm 10/12, 10:00: thống nhất phạm vi giai đoạn 2\n\nTài liệu API và bảng so sánh tính năng em để trong file đính kèm. Anh xem giúp em phần xác thực OAuth nhé, bên em còn vướng ở bước làm mới token.\n\nCảm ơn anh,\nMinh Anh",
      attachments: [
        { name: "tai-lieu-tich-hop-v2.pdf", mime: MIME.pdf, size: 1_204_330 },
        { name: "so-sanh-tinh-nang.xlsx", mime: MIME.xlsx, size: 44_102 },
      ],
    },
  ]);

  // 9. Company-wide email: list sender, many recipients, long structured body.
  add(1, "All-hands: 2027 planning, org changes and the offsite (please read)", [
    {
      from: ines,
      to: [allHands],
      cc: [ana, priya, tom, mei, noor, oskar, fatima],
      via: "all@northbeam.com",
      ago: 5 * D + 4 * H,
      body: [
        "Hi everyone,",
        "",
        "Three things ahead of Thursday's all-hands.",
        "",
        "1) 2027 PLANNING",
        "We're committing to three bets: (a) local-first sync everywhere, (b) AI that runs on your machine by default, (c) teams. Each bet gets one owner and a quarterly check-in. Details in the planning doc.",
        "",
        "2) ORG CHANGES",
        "- Priya moves to Head of Engineering, Platform (sync, search, infra).",
        "- Oskar joins from Ledgerline as our first Security lead; he starts 1 December.",
        "- Fatima leads the new Teams pod (3 engineers + design).",
        "",
        "3) OFFSITE",
        "Sintra, 9-11 December. If you haven't answered Priya's form yet, please do it today. Partners welcome for the dinner on day 2.",
        "",
        "Questions you'd rather ask anonymously: the form is open until Wednesday noon.",
        "",
        "Thank you for an extraordinary year.",
        "Inês",
        "",
        "--",
        "Inês Duarte · CEO, Northbeam",
        "This email and any attachments are confidential and intended solely for Northbeam employees.",
      ].join("\n"),
      attachments: [
        { name: "2027-planning-overview.pdf", mime: MIME.pdf, size: 3_210_440 },
        { name: "org-chart-dec-2026.png", mime: MIME.png, size: 402_118 },
      ],
    },
  ]);

  // 10. Parcel tracking with a progress bar.
  {
    const steps = ["Ordered", "Shipped", "In transit", "Out for delivery", "Delivered"];
    const at = 3;
    add(2, "Your package is out for delivery (PR-88231-LX)", [
      {
        from: parcel,
        ago: 3 * H,
        unread: true,
        body: "Your package PR-88231-LX is out for delivery today between 13:00 and 17:00. Driver: Joana. You can leave delivery instructions in the app.",
        html: shell(
          `<tr><td style="padding:28px"><div style="font-size:13px;color:#71717a">Tracking PR-88231-LX</div><h1 style="font-size:22px;margin:6px 0 18px">Arriving today, 13:00 - 17:00</h1><table width="100%" cellpadding="0" cellspacing="0"><tr>` +
            steps.map((s, i) => `<td align="center" style="font-size:11px;color:${i <= at ? "#16a34a" : "#a1a1aa"}"><div style="height:6px;border-radius:3px;margin:0 3px 8px;background:${i <= at ? "#22c55e" : "#e4e4e7"}"></div>${s}</td>`).join("") +
            `</tr></table><img src="${mockImage("delivery-route-map.png")}" width="544" style="width:100%;border-radius:8px;margin-top:20px" alt="Route map"></td></tr>`,
        ),
      },
    ]);
  }

  // 11. Metrics report: KPI tiles, chart and table.
  {
    const kpi = (label: string, value: string, delta: string, up: boolean) =>
      `<td width="25%" style="padding:12px;border:1px solid #f4f4f5;border-radius:8px"><div style="font-size:12px;color:#71717a">${label}</div><div style="font-size:22px;font-weight:600">${value}</div><div style="font-size:12px;color:${up ? "#16a34a" : "#dc2626"}">${delta}</div></td>`;
    add(1, "Weekly metrics: week 48 (WAU +6.1%, churn down, p95 open-thread 41 ms)", [
      {
        from: metrics,
        ago: 1 * D + 1 * H,
        body: "Week 48: WAU 10,412 (+6.1%), paid conversion 4.2% (+0.3pt), churn 1.9% (-0.4pt), p95 open-thread 41 ms.",
        html: shell(
          `<tr><td style="padding:24px"><h2 style="margin:0 0 16px;font-size:18px">Week 48 at a glance</h2><table width="100%" cellspacing="8"><tr>` +
            kpi("Weekly active", "10,412", "+6.1%", true) +
            kpi("Paid conversion", "4.2%", "+0.3 pt", true) +
            kpi("Churn", "1.9%", "-0.4 pt", true) +
            kpi("Crash-free", "99.71%", "-0.08 pt", false) +
            `</tr></table><img src="${mockImage("wau-chart-week48.png")}" width="552" style="width:100%;margin:16px 0;border:1px solid #f4f4f5;border-radius:8px" alt="">` +
            `<table width="100%" cellpadding="6" style="border-collapse:collapse;font-size:13px"><tr style="background:#fafafa"><th align="left">Platform</th><th align="right">WAU</th><th align="right">Δ</th><th align="right">p95 open</th></tr>` +
            `<tr><td>macOS</td><td align="right">6,804</td><td align="right">+5.2%</td><td align="right">38 ms</td></tr><tr><td>Windows</td><td align="right">2,911</td><td align="right">+8.9%</td><td align="right">47 ms</td></tr><tr><td>Linux</td><td align="right">697</td><td align="right">+3.1%</td><td align="right">44 ms</td></tr></table></td></tr>`,
        ),
        attachments: [{ name: "metrics-week48.csv", mime: MIME.csv, size: 12_330 }],
      },
    ]);
  }

  // 12. Very long plain-text email.
  {
    const sections = [
      "1. WHAT'S CHANGING",
      "We're updating our Terms of Service and Privacy Notice, effective 1 January 2027. The main changes clarify how optional AI features process data, introduce a new Teams plan, and update our list of sub-processors.",
      "2. AI FEATURES",
      "AI features remain off by default. When you turn them on, you can choose an on-device model or a provider of your choice. When you use a third-party provider, the content you send (for example, the text of an email you ask to summarize) is processed by that provider under their terms. We never use your mail to train models.",
      "3. TEAMS",
      "Team administrators can manage seats and shared splits. Administrators cannot read members' mail. Shared splits contain only routing rules, never message content.",
      "4. SUB-PROCESSORS",
      "We added a payment processor for Teams invoicing and removed a legacy analytics vendor. The full list is on our website.",
      "5. YOUR CHOICES",
      "If you don't agree with the updated terms, you can export your data and close your account at any time before 1 January 2027. Continuing to use the service after that date means you accept the new terms.",
    ];
    const filler =
      "This section is provided for completeness. It restates obligations that already applied under the previous version and does not change your rights. ";
    add(2, "Updates to our Terms of Service and Privacy Notice (effective 1 January 2027)", [
      {
        from: p("Slim Email", "legal@comail.app"),
        ago: 8 * D,
        body: sections
          .map((s, i) => (i % 2 === 1 ? `${s}\n\n${filler.repeat(6)}` : s))
          .join("\n\n"),
      },
    ]);
  }

  // 13. Out-of-office auto-replies mixed into a real thread.
  add(1, "Re: Q4 vendor review - need your numbers by Wednesday", [
    {
      from: me,
      outgoing: true,
      to: [oskar, fatima, diego],
      ago: 6 * D + 2 * H,
      body: "Hi all, for the Q4 vendor review I need each of your annual spend estimates and renewal dates by Wednesday. A rough number is fine.",
    },
    {
      from: oskar,
      ago: 6 * D + 1.9 * H,
      body: "Automatic reply: I'm out of office until 1 December with limited access to email. For security incidents, page the on-call via #sec-oncall.",
    },
    {
      from: diego,
      ago: 6 * D + 1.8 * H,
      body: "Automatic reply: Thank you for your email. I am travelling and will respond when I return on 30 November.\n\n--\nDiego Ruiz | Head of IT, Meridian Health\nCONFIDENTIALITY NOTICE: This e-mail message, including any attachments, is for the sole use of the intended recipient(s) and may contain confidential and privileged information.",
    },
    {
      from: fatima,
      ago: 5 * D + 3 * H,
      unread: true,
      body: "Teams pod: ~€14k/yr across Figma, Linear seats and the test-device farm. Renewals: Figma in March, device farm in June. Spreadsheet attached." +
        quote(now, 6 * D + 2 * H, me, "Hi all, for the Q4 vendor review I need each of your annual spend estimates and renewal dates by Wednesday. A rough number is fine."),
      attachments: [{ name: "teams-vendor-spend.xlsx", mime: MIME.xlsx, size: 18_220 }],
    },
  ]);

  // 14. Celebration thread with emoji, a GIF and a lot of reply-alls.
  add(1, "🎉 We just crossed 10,000 weekly active users!", [
    {
      from: ana,
      to: [allHands],
      via: "all@northbeam.com",
      ago: 2 * D + 7 * H,
      body: "TEN THOUSAND. 🚀🚀🚀\n\nA year ago it was 800 of us and our families. Thank you all. Cake in the kitchen at 4.",
      attachments: [{ name: "10k-celebration.gif", mime: "image/gif", size: 1_880_402 }],
    },
    { from: tom, to: [allHands], ago: 2 * D + 6.8 * H, body: "🎂🎂 and the sync engine didn't even flinch" },
    { from: mei, to: [allHands], ago: 2 * D + 6.7 * H, body: "🥳 Screenshotting this for the offsite deck" },
    { from: priya, to: [allHands], ago: 2 * D + 6.5 * H, body: "Proud of this team 💜" },
    { from: me, outgoing: true, to: [allHands], ago: 2 * D + 6.4 * H, body: "👏👏👏 Next stop 100k. Someone please save me a slice." },
  ]);

  // Personal: a long back-and-forth about a flat swap with quotes on every reply.
  {
    const a1 = "Hej B.D.! So: our flat in Södermalm for yours in Lisbon, 2-16 August? Two bedrooms, cat-free this time, bikes included.";
    const a2 = "Yes! Dates work. Our place: one bedroom + office (sofa bed), 4th floor, no lift, but the view makes up for it. Plants need water every 3 days.";
    const a3 = "Deal. Can we overlap one evening so we hand over keys in person? Also: is the office desk usable? I'll have two work days.";
    const a4 = "Overlap on the 2nd works, we fly out the 3rd morning. Desk is great, monitor + USB-C dock, password on the fridge. Sending the house guide.";
    add(2, "Re: Re: Re: Stockholm ↔ Lisbon flat swap, August", [
      { from: sofia, ago: 40 * D, body: a1 },
      { from: me2, outgoing: true, to: [sofia], ago: 39 * D, body: a2 + quote(now, 40 * D, sofia, a1) },
      { from: sofia, ago: 38 * D, body: a3 + quote(now, 39 * D, me2, a2 + quote(now, 40 * D, sofia, a1)) },
      {
        from: me2,
        outgoing: true,
        to: [sofia],
        ago: 37 * D,
        body: a4 + quote(now, 38 * D, sofia, a3),
        attachments: [
          { name: "house-guide-lisbon.pdf", mime: MIME.pdf, size: 2_402_110 },
          { name: "flat-living-room.jpg", mime: MIME.jpg, size: 3_018_220 },
          { name: "flat-office.jpg", mime: MIME.jpg, size: 2_874_002 },
        ],
      },
    ], { folder: "done" });
  }

  // Bank statement with a CSV + PDF (account 2).
  add(2, "Your November statement is ready", [
    {
      from: ledger,
      ago: 1 * D + 14 * H,
      body: "Your statement for November 2026 is ready. Opening balance €4,812.33, closing balance €5,204.90. 38 transactions.",
      attachments: [
        { name: "statement-2026-11.pdf", mime: MIME.pdf, size: 188_330 },
        { name: "transactions-2026-11.csv", mime: MIME.csv, size: 6_120 },
      ],
    },
  ]);

  // A thread from the person with the longest name and a very long subject.
  add(1, "Request for comment: proposal to replace the per-folder IDLE watchers with a single NOTIFY-based multiplexer per account (RFC-017, long read, no rush)", [
    {
      from: fatima,
      to: [me, tom, priya],
      cc: [mei, noor],
      ago: 9 * D,
      body: "Long one, sorry. Summary up top:\n\n- Today: 1 IMAP connection per watched folder, so ~6 per account\n- Proposal: 1 connection per account using NOTIFY (RFC 5465) where supported, falling back to today's model\n- Win: 5x fewer connections, simpler backoff, no reconnect gate needed\n- Risk: NOTIFY support is patchy (Gmail: no, Fastmail: yes, Dovecot: yes)\n\nFull RFC attached with a compatibility matrix and a migration plan. Comments in the doc please, not here.",
      attachments: [
        { name: "RFC-017-notify-multiplexer.md", mime: MIME.md, size: 22_418 },
        { name: "notify-support-matrix.csv", mime: MIME.csv, size: 1_904 },
      ],
    },
  ], { starred: true });

  // Social proof: avatar inline in HTML from another sender.
  add(2, "Elena Petrova mentioned you in 'Quietloop launch retro'", [
    {
      from: p("Notion", "notify@makernotes.notion.site"),
      ago: 13 * H,
      body: "Elena Petrova mentioned you: \"@B.D. your conflict-resolution corpus saved the launch, can you write up how you built it?\"",
      html: shell(
        `<tr><td style="padding:24px"><table><tr><td style="padding-right:12px;vertical-align:top"><img src="${mockAvatar(elena.email) ?? ""}" width="36" height="36" style="border-radius:50%" alt=""></td>` +
          `<td><div style="font-size:14px"><b>Elena Petrova</b> mentioned you in <b>Quietloop launch retro</b></div>` +
          `<div style="margin-top:8px;padding:10px 12px;background:#fafafa;border-radius:6px;font-size:14px;color:#3f3f46">@B.D. your conflict-resolution corpus saved the launch, can you write up how you built it?</div>` +
          `<a href="#" style="display:inline-block;margin-top:12px;font-size:13px;color:#2563eb">Open in Notion</a></td></tr></table></td></tr>`,
      ),
    },
  ]);
}

// ---------------------------------------------------------------------------
// Generated history
// ---------------------------------------------------------------------------

function rng(seed: number) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const FRIENDS = [
  p("Jonas Wehrli", "jonas.wehrli@helvetic.io"),
  p("Léa Fontaine", "lea.fontaine@ensci.fr"),
  p("Dmitri Kovac", "dmitri@ferrous.systems"),
  p("Amara Okoye", "amara.okoye@gmail.com"),
  p("Mateus Lima", "mateus.lima@proton.me"),
  p("Hiro Sato", "hiro.sato@fastmail.com"),
  p("Clara Novak", "clara@novak.cz"),
  p("Rafael Ortega", "rafa.ortega@outlook.com"),
  p("Zoe Kapoor", "zoe.kapoor@gmail.com"),
  p("Emil Jansen", "emil@jansen.nl"),
  sofia,
  elena,
];

const ATTACH_POOL: Array<{ name: string; mime: string; size: number }> = [
  { name: "notes.pdf", mime: MIME.pdf, size: 402_118 },
  { name: "photo-01.jpg", mime: MIME.jpg, size: 2_804_330 },
  { name: "photo-02.jpg", mime: MIME.jpg, size: 3_102_440 },
  { name: "draft-v2.docx", mime: MIME.docx, size: 64_220 },
  { name: "numbers.xlsx", mime: MIME.xlsx, size: 38_110 },
  { name: "screenshot.png", mime: MIME.png, size: 512_002 },
  { name: "slides.pptx", mime: MIME.pptx, size: 4_220_118 },
  { name: "export.csv", mime: MIME.csv, size: 8_204 },
  { name: "archive.zip", mime: MIME.zip, size: 18_402_330 },
  { name: "debug.log", mime: MIME.txt, size: 44_120 },
];

type Convo = {
  account: 1 | 2;
  subject: string;
  turns: string[]; // alternates them → me → them…
  files?: number; // how many attachments on the first message
  people?: "work" | "friends";
};

const CONVOS: Convo[] = [
  { account: 1, people: "work", subject: "Can you review my design doc for search ranking?", turns: ["Doc is ready for review. Mostly interested in whether the recency decay is too aggressive for archived mail.", "Left comments. Decay looks fine for inbox, too steep for archive. Maybe a separate curve per folder role?", "Good call, splitting it. Thanks!"], files: 1 },
  { account: 1, people: "work", subject: "1:1 notes", turns: ["Notes from today: promo packet timeline, on-call load, and the conference talk. Shout if I missed anything.", "All good. Add: I'll intro you to the RustConf program chair."] },
  { account: 1, people: "work", subject: "Hiring: take-home exercise feedback", turns: ["Candidate's take-home is in. Strong on tests, weak on error handling. Your read?", "Agree. I'd still bring them on-site, the error handling is teachable.", "Scheduling the loop for next week."], files: 1 },
  { account: 1, people: "work", subject: "Flaky test: outbox::tests::retry_after_crash", turns: ["Failing ~1 in 40 on CI. Looks like a timing issue with the fake clock.", "The fake clock isn't advanced before the second attempt. Patch incoming.", "Fixed in #631, 500 green runs."] },
  { account: 1, people: "work", subject: "Customer call recap - Meridian Health", turns: ["Recap: they want SSO by Q1, audit log export, and a data residency answer for EU. Biggest risk is SSO timeline.", "SSO by Q1 is doable if we drop SCIM to Q2. I'll write it up."], files: 1 },
  { account: 1, people: "work", subject: "Benchmark results: search on 1M messages", turns: ["p50 22ms, p95 96ms, p99 240ms on the M1 Air. Cold cache p95 is 410ms.", "Cold cache is the one users feel. Can we prewarm on launch?", "Prewarming the last 30 days gets cold p95 to 180ms."], files: 2 },
  { account: 1, people: "work", subject: "Security review: OAuth token storage", turns: ["Checked the keychain integration. Tokens are scoped per account, refresh tokens never logged. One finding: we keep expired access tokens around for 24h.", "Let's purge on expiry. Ticket?", "LIN-512."] },
  { account: 1, people: "work", subject: "Release notes for v0.2.46 - wording check", turns: ["Draft release notes attached. Is 'certificate-only storage' going to make sense to anyone?", "Say 'Stores only the certificate you trusted, never your password'. Clearer."], files: 1 },
  { account: 1, people: "work", subject: "Re: Lunch & learn: property testing", turns: ["Slides from today's lunch & learn. The proptest strategies for IMAP sequences are on slide 14.", "Great session. Can we add a proptest for the MIME parser next?"], files: 1 },
  { account: 1, people: "work", subject: "Budget check: GPU credits for local model evals", turns: ["We've burned 70% of the eval credits. Want to pause the nightly runs on weekends?", "Yes, weekdays only. And drop the 70B model from the nightly matrix."] },
  { account: 2, people: "friends", subject: "Climbing on Saturday?", turns: ["Gym or outdoors? Forecast says dry.", "Outdoors! Sintra, 9am pickup?", "Perfect, I'll bring the second rope."] },
  { account: 2, people: "friends", subject: "Book club: next pick", turns: ["Voting closes Friday: 'The Dispossessed', 'Piranesi' or 'Klara and the Sun'.", "Piranesi, no contest."] },
  { account: 2, people: "friends", subject: "Photos from the wedding 📸", turns: ["Finally sorted through them. You and Sofia dancing is the best one.", "These are amazing, thank you! Can I print the one by the lake?", "Of course, full-res attached."], files: 3 },
  { account: 2, people: "friends", subject: "Recipe you asked for", turns: ["Bacalhau à Brás, my grandmother's version. The trick is the matchstick potatoes, don't skip frying them.", "Made it last night. Gone in 10 minutes."] },
  { account: 2, people: "friends", subject: "Moving out - need help Sunday?", turns: ["Moving to Graça on Sunday. Pizza and beer for anyone who carries a box.", "I'm in from 10. Have a car if you need a second trip.", "Lifesaver. Third floor, no lift, sorry in advance."] },
  { account: 2, people: "friends", subject: "Concert tickets - still want one?", turns: ["Got 3 tickets for Saturday at Coliseu. €35 each. Want one?", "Yes please! Sending the money now."] },
  { account: 2, people: "friends", subject: "Side project: open-source the IMAP test server?", turns: ["Thinking of open-sourcing the fake IMAP server we use in tests. Worth it?", "Absolutely. Plenty of people would use a deterministic IMAP fake.", "Writing the README this weekend."], files: 1 },
];

type Notice = {
  account: 1 | 2;
  from: Address;
  everyDays: number;
  subject: (n: number) => string;
  body: (n: number) => string;
  html?: (n: number) => string;
  file?: (n: number) => { name: string; mime: string; size: number };
  unsubscribe?: string;
};

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

const NOTICES: Notice[] = [
  {
    account: 1,
    from: githubBot,
    everyDays: 4,
    subject: (n) => {
      const repo = ["sync-engine", "web", "infra", "search"][n % 4];
      const kind = ["PR", "Issue", "PR", "PR"][n % 4];
      const title = ["Bump tokio to 1.44", "Search: highlight exact matches", "Terraform: split staging state", "Outbox: cap retry backoff at 10 min", "Calendar: handle RRULE with BYSETPOS", "CI: cache cargo registry", "Fix double-render in thread view"][n % 7];
      return `[northbeam/${repo}] ${kind} #${520 - n}: ${title}`;
    },
    body: (n) => ["merged this pull request.", "commented: Looks good, one nit on naming.", "requested your review.", "closed this issue as completed."][n % 4]!,
  },
  {
    account: 1,
    from: p("Linear", "notifications@linear.app"),
    everyDays: 5,
    subject: (n) => `LIN-${410 - n}: ${["Composer loses draft on sleep", "Search ignores diacritics", "Labels sync drops colour", "Calendar invite parse error (Outlook)", "Snooze picker off by one hour after DST"][n % 5]}`,
    body: (n) => `${["Tom Okafor", "Mei Nakamura", "Priya Raman"][n % 3]} moved this issue to ${["In Progress", "In Review", "Done"][n % 3]}.`,
  },
  {
    account: 1,
    from: p("Vercel", "notifications@vercel.com"),
    everyDays: 6,
    subject: (n) => (n % 5 === 0 ? "Deployment failed: comail-web (preview)" : "Deployment ready: comail-web (production)"),
    body: (n) => (n % 5 === 0 ? "Build failed at step 'next build': Type error in app/pricing/page.tsx." : `Deployed commit ${(0x3f2a1c + n * 7919).toString(16)} in 48s.`),
  },
  {
    account: 1,
    from: p("Stripe", "notifications@stripe.com"),
    everyDays: 7,
    subject: (n) => `Your payout of €${(8000 + ((n * 1373) % 4000)).toLocaleString("en-US")}.00 is on the way`,
    body: () => "Your payout should arrive in your bank account within 2 business days.",
  },
  {
    account: 1,
    from: p("Hetzner Online", "billing@hetzner.com"),
    everyDays: 30,
    subject: (n) => `Your invoice from Hetzner (${MONTHS[(10 - n + 120) % 12]})`,
    body: (n) => `Invoice amount: €${(212 + n * 3).toFixed(2)}. The amount will be debited from your account.`,
    file: (n) => ({ name: `hetzner-invoice-${(10 - n + 120) % 12 + 1}.pdf`, mime: MIME.pdf, size: 61_220 }),
  },
  {
    account: 1,
    from: p("The Pragmatic Engineer", "pragmaticengineer@substack.com"),
    everyDays: 7,
    subject: (n) => ["The Pulse: AI coding tools a year in", "Inside a 20-person infra team", "How Stripe does incident reviews", "What 'senior' means in 2026", "Platform teams: build vs. buy"][n % 5]!,
    body: () => "This week's deep dive, plus three stories from the industry.",
    html: (n) => shell(`<tr><td><img src="${mockBanner(`pe-${n}`, "The Pragmatic Engineer")}" width="600" style="display:block;width:100%" alt=""></td></tr><tr><td style="padding:24px;font-size:15px;line-height:1.6">This week's deep dive, plus three stories from the industry. <a href="#">Read online</a></td></tr>`),
    unsubscribe: "<https://pragmaticengineer.substack.com/unsubscribe>",
  },
  {
    account: 1,
    from: p("Changelog News", "news@changelog.com"),
    everyDays: 7,
    subject: (n) => `Changelog News #${96 - n}`,
    body: () => "The week's top stories in open source and software development.",
    unsubscribe: "<https://changelog.com/unsubscribe>",
  },
  {
    account: 1,
    from: p("Calendly", "no-reply@calendly.com"),
    everyDays: 9,
    subject: (n) => `New event: ${["Rafael Ortega", "Amara Okoye", "Hiro Sato", "Clara Novak"][n % 4]} - 30 min intro`,
    body: () => "A new event has been scheduled. Event type: 30 min intro. Location: Google Meet.",
  },
  {
    account: 2,
    from: p("Hacker Newsletter", "kale@hackernewsletter.com"),
    everyDays: 7,
    subject: (n) => `Hacker Newsletter #${740 - n}`,
    body: () => "The best articles from Hacker News this week.",
    unsubscribe: "<https://hackernewsletter.com/unsubscribe>",
  },
  {
    account: 2,
    from: p("Amazon.com", "shipment-tracking@amazon.com"),
    everyDays: 12,
    subject: (n) => `Your Amazon order has shipped: '${["Mechanical keyboard switches (90)", "Climbing chalk bag", "USB-C cable 2m (2-pack)", "Cast iron skillet 26cm", "E-ink reader case"][n % 5]}'`,
    body: () => "Your package is on the way. Track your package in Your Orders.",
  },
  {
    account: 2,
    from: ledger,
    everyDays: 30,
    subject: (n) => `Your ${["November", "October", "September", "August", "July", "June", "May", "April", "March"][n % 9]} statement is ready`,
    body: () => "Your monthly statement is ready to view in the app.",
    file: (n) => ({ name: `statement-${12 - (n % 12)}.pdf`, mime: MIME.pdf, size: 172_330 }),
  },
  {
    account: 2,
    from: p("Spotify", "no-reply@spotify.com"),
    everyDays: 14,
    subject: () => "Your Release Radar is ready",
    body: () => "New music from artists you follow, updated every Friday.",
  },
  {
    account: 2,
    from: p("Duolingo", "hello@duolingo.com"),
    everyDays: 10,
    subject: (n) => `${["🦉 Don't break your streak!", "You're in the Diamond league!", "Your weekly progress report"][n % 3]}`,
    body: () => "Keep learning Portuguese: 5 minutes a day is all it takes.",
  },
];

function seedHistory(add: AddThread, SELF: Record<number, Address>, now: number) {
  const r = rng(0xc0ffee);
  const pickOf = <T,>(xs: readonly T[]) => xs[Math.floor(r() * xs.length)] as T;
  const HORIZON = 270 * D;
  const START = 14 * D; // the hand-written seed covers the last two weeks

  // Notifications on a cadence, with a little jitter.
  for (const nt of NOTICES) {
    for (let n = 0, ago = START + r() * nt.everyDays * D; ago < HORIZON; n++, ago += nt.everyDays * D * (0.8 + r() * 0.4)) {
      const archived = ago > 21 * D && r() < 0.75;
      add(
        nt.account,
        nt.subject(n),
        [
          {
            from: nt.from,
            ago,
            body: nt.body(n),
            html: nt.html?.(n),
            unread: !archived && r() < 0.15,
            attachments: nt.file ? [nt.file(n)] : undefined,
            listUnsubscribe: nt.unsubscribe,
          },
        ],
        { folder: archived ? "done" : "inbox" },
      );
    }
  }

  // Conversations: each template replays a few times across the year with
  // different people, alternating turns and quoting the previous message.
  for (let round = 0; round < 3; round++) {
    for (const c of CONVOS) {
      const them = c.people === "friends" ? pickOf(FRIENDS) : pickOf(ME_CONTACTS);
      const me = SELF[c.account]!;
      const start = START + r() * (HORIZON - START);
      const msgs: CorpusMsg[] = [];
      let prev: { who: Address; text: string; ago: number } | null = null;
      c.turns.forEach((text, i) => {
        const ago = start - i * (2 + r() * 20) * H;
        const fromMe = i % 2 === 1;
        const who = fromMe ? me : them;
        // Roughly half the replies carry the quoted trail, like real clients.
        const body = prev && r() < 0.5 ? text + quote(now, prev.ago, prev.who, prev.text) : text;
        msgs.push({
          from: who,
          outgoing: fromMe,
          to: fromMe ? [them] : undefined,
          ago,
          body,
          attachments:
            i === 0 && c.files
              ? Array.from({ length: c.files }, () => ({ ...pickOf(ATTACH_POOL) })).filter(
                  (f, k, all) => all.findIndex((g) => g.name === f.name) === k,
                )
              : undefined,
        });
        prev = { who, text, ago };
      });
      const archived = start > 30 * D ? r() < 0.8 : r() < 0.3;
      const subject = msgs.length > 1 && r() < 0.6 ? `Re: ${c.subject}` : c.subject;
      add(c.account, subject, msgs, { folder: archived ? "done" : "inbox", starred: r() < 0.08 });
    }
  }
}

/** Adds the complex hand-written threads and ~9 months of generated history. */
export function seedCorpus(add: AddThread, self: Record<number, Address>, now: number) {
  seedComplex(add, self, now);
  seedHistory(add, self, now);
}
