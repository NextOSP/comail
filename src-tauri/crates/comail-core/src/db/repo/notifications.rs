use crate::error::{CoreError, Result};
use crate::models::{Settings, now_ms};
use rusqlite::{Connection, OptionalExtension, Row, params};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationOutboxItem {
    pub id: i64,
    pub account_id: i64,
    pub message_id: i64,
    pub thread_id: Option<i64>,
    pub sender_name: Option<String>,
    pub sender_addr: Option<String>,
    pub subject: String,
    pub state: String,
    pub attempts: i64,
    pub not_before: Option<i64>,
    pub created_at: i64,
    pub claimed_at: Option<i64>,
    pub delivered_at: Option<i64>,
    pub suppressed_at: Option<i64>,
    pub suppression_reason: Option<String>,
    pub last_error: Option<String>,
}

fn from_row(row: &Row) -> rusqlite::Result<NotificationOutboxItem> {
    Ok(NotificationOutboxItem {
        id: row.get("id")?,
        account_id: row.get("account_id")?,
        message_id: row.get("message_id")?,
        thread_id: row.get("thread_id")?,
        sender_name: row.get("sender_name")?,
        sender_addr: row.get("sender_addr")?,
        subject: row.get("subject")?,
        state: row.get("state")?,
        attempts: row.get("attempts")?,
        not_before: row.get("not_before")?,
        created_at: row.get("created_at")?,
        claimed_at: row.get("claimed_at")?,
        delivered_at: row.get("delivered_at")?,
        suppressed_at: row.get("suppressed_at")?,
        suppression_reason: row.get("suppression_reason")?,
        last_error: row.get("last_error")?,
    })
}

/// Enqueue one notification by snapshotting the message fields needed by the
/// native dispatcher. Repeated calls for the same message return the original
/// outbox id and never reset a terminal delivery state.
pub fn enqueue(conn: &Connection, message_id: i64) -> Result<i64> {
    enqueue_at(conn, message_id, now_ms())
}

pub fn enqueue_at(conn: &Connection, message_id: i64, created_at: i64) -> Result<i64> {
    conn.execute(
        "INSERT INTO notification_outbox (
             account_id, message_id, thread_id, sender_name, sender_addr, subject, created_at
         )
         SELECT account_id, id, thread_id, from_name, from_addr, subject, ?2
         FROM messages WHERE id = ?1
         ON CONFLICT(message_id) DO NOTHING",
        params![message_id, created_at],
    )?;

    conn.query_row(
        "SELECT id FROM notification_outbox WHERE message_id = ?1",
        params![message_id],
        |row| row.get(0),
    )
    .optional()?
    .ok_or_else(|| CoreError::NotFound(format!("message {message_id}")))
}

/// How a thread currently routes, for notification-scope filtering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoutedTab {
    /// AI classification is still in flight; the caller should wait and re-check.
    /// `fallback` is the Important/Other bucket the list shows the thread under
    /// meanwhile, used if routing never settles.
    Pending { fallback: String },
    /// Resolved route key: "important" | "other" | "split:<id>" | "label:<id>".
    Resolved(String),
}

/// Resolve which inbox tab a thread lands in, mirroring the list view's
/// Important/Other fallback for threads that carry no explicit `routed_tab`.
/// Returns `None` when the thread no longer exists.
pub fn resolve_tab(conn: &Connection, thread_id: i64) -> Result<Option<RoutedTab>> {
    let routed: Option<Option<String>> = conn
        .query_row(
            "SELECT routed_tab FROM threads WHERE id = ?1",
            params![thread_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(routed) = routed else {
        return Ok(None);
    };
    Ok(Some(match routed.as_deref() {
        Some("pending") => RoutedTab::Pending {
            fallback: heuristic_bucket(conn, thread_id)?.to_owned(),
        },
        Some(key) => RoutedTab::Resolved(key.to_owned()),
        // Unrouted (legacy threads): the same Important/Other split the thread
        // list applies to a null `routed_tab`.
        None => RoutedTab::Resolved(heuristic_bucket(conn, thread_id)?.to_owned()),
    }))
}

/// Important/Other for a thread with no explicit route: Other when its newest
/// incoming message is automated, else Important. This is exactly the
/// `HUMAN_BUCKET`/`AUTO_BUCKET` test the thread list uses, so a notification
/// is always scoped to the tab the thread is actually shown in.
fn heuristic_bucket(conn: &Connection, thread_id: i64) -> Result<&'static str> {
    let newest_automated: Option<bool> = conn
        .query_row(
            "SELECT is_automated FROM messages
             WHERE thread_id = ?1 AND is_draft = 0 AND is_outgoing = 0
             ORDER BY date DESC, id DESC LIMIT 1",
            params![thread_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(if newest_automated == Some(true) {
        "other"
    } else {
        "important"
    })
}

/// How long to hold a notification while its thread awaits AI routing before
/// giving up and scoping against the thread's Important/Other fallback bucket
/// (the tab the list shows it under meanwhile).
const MAX_ROUTING_WAIT_MS: i64 = 30_000;
/// How far out a still-routing notification is deferred between re-checks.
pub const ROUTING_RECHECK_MS: i64 = 3_000;

/// What to do with one due notification once the user's scope is applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Deliver,
    /// Wait for the thread's tab to resolve; re-check at this epoch-ms.
    Defer(i64),
    Suppress(&'static str),
}

/// Whether a resolved route key passes the configured notification scope.
/// `"all"` lets everything through; `"tabs"` matches the selected route keys;
/// any other value (including the default `"important"`) keeps the historical
/// Important-only behavior.
fn scope_allows(scope: &str, tabs: &[String], routed_key: &str) -> bool {
    match scope {
        "all" => true,
        "tabs" => tabs.iter().any(|t| t == routed_key),
        _ => routed_key == "important",
    }
}

/// Whether the notification scope everyone shares lets mail in this tab through.
pub fn shared_scope_allows(settings: &Settings, routed_key: &str) -> bool {
    scope_allows(
        &settings.notification_scope,
        &settings.notification_tabs,
        routed_key,
    )
}

/// The tab a notification goes by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettledTab {
    In(String),
    /// Still being chosen; look again at this epoch-ms.
    Wait(i64),
    NoThread,
}

/// The tab of mail that was enqueued at `created_at`. Waits only so long for
/// the AI, then takes the tab the list shows the thread under meanwhile.
pub fn settled_tab(
    conn: &Connection,
    thread_id: i64,
    created_at: i64,
    now: i64,
) -> Result<SettledTab> {
    Ok(match resolve_tab(conn, thread_id)? {
        Some(RoutedTab::Resolved(key)) => SettledTab::In(key),
        Some(RoutedTab::Pending { .. }) if now - created_at < MAX_ROUTING_WAIT_MS => {
            SettledTab::Wait(now + ROUTING_RECHECK_MS)
        }
        Some(RoutedTab::Pending { fallback }) => SettledTab::In(fallback),
        None => SettledTab::NoThread,
    })
}

/// Decide the fate of one of the desktop's banners without claiming it, so a
/// wait-for-routing deferral never consumes a delivery attempt.
pub fn decide(
    conn: &Connection,
    item: &NotificationOutboxItem,
    settings: &Settings,
    now: i64,
) -> Result<Decision> {
    // "all" needs no tab lookup at all.
    if settings.notification_scope == "all" {
        return Ok(Decision::Deliver);
    }
    let Some(thread_id) = item.thread_id else {
        return Ok(Decision::Suppress(
            "thread unavailable for notification scope",
        ));
    };
    Ok(match settled_tab(conn, thread_id, item.created_at, now)? {
        SettledTab::In(key) if shared_scope_allows(settings, &key) => Decision::Deliver,
        SettledTab::In(_) => Decision::Suppress("out of notification scope"),
        SettledTab::Wait(until) => Decision::Defer(until),
        SettledTab::NoThread => Decision::Suppress("thread no longer present"),
    })
}

/// Every inbox tab there is, by its route key. The AI's categories are tabs
/// only while they are on.
pub fn inbox_tabs(conn: &Connection) -> Result<Vec<String>> {
    let categories = crate::db::repo::settings::get(conn)?.auto_labels_enabled;
    let mut stmt = conn.prepare(
        "SELECT 'important' UNION ALL SELECT 'other'
         UNION ALL SELECT 'split:' || id FROM split_rules WHERE target IS NULL
         UNION ALL SELECT 'label:' || id FROM labels WHERE is_auto = 1 AND ?1",
    )?;
    let keys = stmt
        .query_map([categories], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(keys)
}

/// Longest body excerpt a notification shows, in characters (before the "…").
pub const EXCERPT_MAX_CHARS: usize = 120;

/// What a new-mail notification may show of a message's body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyExcerpt {
    /// The opening of what the sender wrote, cleaned and capped.
    Text(String),
    /// The body has not downloaded yet; it usually does within seconds.
    Pending,
    /// Nothing to show: no readable text, the message is gone, or it is spam.
    Unavailable,
}

/// The body excerpt for one message's notification. Mail in a spam folder
/// never gets one: its content is untrusted and shouldn't pop up on screen.
pub fn body_excerpt(conn: &Connection, message_id: i64) -> Result<BodyExcerpt> {
    type Row = (String, Option<String>, Option<String>, Option<String>);
    let row: Option<Row> = conn
        .query_row(
            "SELECT m.body_state, f.role, b.text_body, b.html_body
             FROM visible_messages m
             LEFT JOIN folders f ON f.id = m.folder_id
             LEFT JOIN message_bodies b ON b.message_id = m.id
             WHERE m.id = ?1",
            params![message_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((body_state, role, text, html)) = row else {
        return Ok(BodyExcerpt::Unavailable);
    };
    if role.as_deref() == Some(crate::models::roles::SPAM) {
        return Ok(BodyExcerpt::Unavailable);
    }
    if body_state != "cached" {
        return Ok(BodyExcerpt::Pending);
    }
    Ok(excerpt_text(text.as_deref(), html.as_deref())
        .map(BodyExcerpt::Text)
        .unwrap_or(BodyExcerpt::Unavailable))
}

/// Plain-text opening of a body for a notification: the text part (else the
/// HTML as text), without quoted reply history or signature, whitespace
/// collapsed and cut to [`EXCERPT_MAX_CHARS`] at a word boundary.
pub fn excerpt_text(text: Option<&str>, html: Option<&str>) -> Option<String> {
    let raw = match (text, html) {
        (Some(text), _) if !text.trim().is_empty() => text.to_owned(),
        (_, Some(html)) => {
            // Quoted history in HTML mail sits in a blockquote or a client's
            // quote container; nothing after it is the sender's new text.
            let lower = html.to_ascii_lowercase();
            let cut = [
                "<blockquote",
                "class=\"gmail_quote",
                "id=\"divrplyfwdmsg",
                "id=\"appendonsend",
                "class=\"moz-cite-prefix",
            ]
            .iter()
            .filter_map(|marker| {
                let at = lower.find(marker)?;
                // An attribute marker cuts at the start of the tag holding it.
                Some(if marker.starts_with('<') {
                    at
                } else {
                    lower[..at].rfind('<').unwrap_or(at)
                })
            })
            .min()
            .unwrap_or(html.len());
            mail_parser::decoders::html::html_to_text(&html[..cut])
        }
        _ => return None,
    };
    let raw = crate::ai::clean_untrusted(&raw);
    let flat = strip_quoted(&raw)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if flat.is_empty() {
        return None;
    }
    if flat.chars().count() <= EXCERPT_MAX_CHARS {
        return Some(flat);
    }
    let head: String = flat.chars().take(EXCERPT_MAX_CHARS).collect();
    // Prefer ending on a whole word unless that throws most of it away.
    let head = match head.rfind(' ') {
        Some(at) if at >= head.len() / 2 => &head[..at],
        _ => head.as_str(),
    };
    Some(format!(
        "{}…",
        head.trim_end_matches([' ', ',', ';', ':', '-'])
    ))
}

/// The lines of a plain-text body before any quoted history or signature.
fn strip_quoted(body: &str) -> String {
    // Lead-ins that introduce a fully quoted tail, in the app's languages.
    const WROTE: [&str; 7] = [
        "wrote:",
        "a écrit :",
        "a écrit:",
        "escribió:",
        "đã viết:",
        "写道：",
        "写道:",
    ];
    let mut out: Vec<&str> = Vec::new();
    for line in body.lines() {
        let t = line.trim();
        if t.starts_with('>') {
            continue;
        }
        let lower = t.to_lowercase();
        let divider = t.len() >= 10 && t.chars().all(|c| c == '_' || c == '-');
        if line == "-- "
            || t == "--"
            || divider
            || lower.starts_with("-----original message")
            || WROTE.iter().any(|w| lower.ends_with(w))
        {
            break;
        }
        out.push(line);
    }
    out.join("\n")
}

/// Push a pending item's next dispatch out without consuming a delivery attempt.
/// Used to wait for a thread's tab to resolve before applying scope filtering.
pub fn defer(conn: &Connection, id: i64, not_before: i64) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE notification_outbox SET not_before = ?2
         WHERE id = ?1 AND state = 'pending'",
        params![id, not_before],
    )? > 0)
}

pub fn get(conn: &Connection, id: i64) -> Result<Option<NotificationOutboxItem>> {
    let mut stmt = conn.prepare("SELECT * FROM notification_outbox WHERE id = ?1")?;
    Ok(stmt.query_row(params![id], from_row).optional()?)
}

/// Pending notifications ready for dispatch, oldest first.
pub fn list_due(conn: &Connection, now: i64, limit: i64) -> Result<Vec<NotificationOutboxItem>> {
    let mut stmt = conn.prepare(
        "SELECT * FROM notification_outbox
         WHERE state = 'pending' AND (not_before IS NULL OR not_before <= ?1)
         ORDER BY created_at, id LIMIT ?2",
    )?;
    let rows = stmt
        .query_map(params![now, limit], from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The message came while the server was stopped or offline.
pub fn mark_missed(conn: &Connection, message_id: i64) -> Result<()> {
    conn.execute(
        "UPDATE notification_outbox SET missed = 1
         WHERE message_id = ?1 AND state = 'pending'",
        params![message_id],
    )?;
    Ok(())
}

/// Everything missed that nobody decided about yet, due or not.
pub fn list_missed(conn: &Connection) -> Result<Vec<NotificationOutboxItem>> {
    let mut stmt = conn.prepare(
        "SELECT * FROM notification_outbox WHERE state = 'pending' AND missed = 1
         ORDER BY created_at, id",
    )?;
    let rows = stmt
        .query_map([], from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Claim a due row immediately before calling the native notification API.
/// Attempts count actual delivery starts rather than scheduling failures.
pub fn try_claim(conn: &Connection, id: i64, claimed_at: i64) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE notification_outbox
         SET state = 'delivering', attempts = attempts + 1, claimed_at = ?2,
             last_error = NULL
         WHERE id = ?1 AND state = 'pending'
           AND (not_before IS NULL OR not_before <= ?2)",
        params![id, claimed_at],
    )? > 0)
}

pub fn mark_delivered(conn: &Connection, id: i64, delivered_at: i64) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE notification_outbox
         SET state = 'delivered', delivered_at = ?2, not_before = NULL,
             last_error = NULL
         WHERE id = ?1 AND state IN ('pending','delivering')",
        params![id, delivered_at],
    )? > 0)
}

pub fn mark_suppressed(
    conn: &Connection,
    id: i64,
    suppressed_at: i64,
    reason: &str,
) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE notification_outbox
         SET state = 'suppressed', suppressed_at = ?2, suppression_reason = ?3,
             not_before = NULL, last_error = NULL
         WHERE id = ?1 AND state IN ('pending','delivering')",
        params![id, suppressed_at, reason],
    )? > 0)
}

pub fn retry(conn: &Connection, id: i64, retry_at: i64, error: &str) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE notification_outbox
         SET state = 'pending', not_before = ?2, claimed_at = NULL, last_error = ?3
         WHERE id = ?1 AND state = 'delivering'",
        params![id, retry_at, error],
    )? > 0)
}

/// Recover a process crash after claim but before a terminal update.
pub fn recover_delivering(conn: &Connection, retry_at: i64) -> Result<usize> {
    Ok(conn.execute(
        "UPDATE notification_outbox
         SET state = 'pending', not_before = ?1, claimed_at = NULL,
             last_error = COALESCE(last_error, 'delivery interrupted')
         WHERE state = 'delivering'",
        params![retry_at],
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testutil;

    #[test]
    fn enqueue_is_unique_and_snapshots_message_fields() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let (thread_id, message_id) =
            testutil::seed_message(&c, "alice@test.dev", "Deployment", false);
        c.execute(
            "UPDATE messages SET from_name = 'Alice' WHERE id = ?1",
            params![message_id],
        )
        .unwrap();

        let id = enqueue_at(&c, message_id, 100).unwrap();
        assert_eq!(enqueue_at(&c, message_id, 200).unwrap(), id);
        let row = get(&c, id).unwrap().unwrap();
        assert_eq!(row.account_id, 1);
        assert_eq!(row.thread_id, Some(thread_id));
        assert_eq!(row.sender_name.as_deref(), Some("Alice"));
        assert_eq!(row.sender_addr.as_deref(), Some("alice@test.dev"));
        assert_eq!(row.subject, "Deployment");
        assert_eq!(row.created_at, 100);
        assert_eq!(list_due(&c, 100, 10).unwrap().len(), 1);
    }

    #[test]
    fn claim_retry_delivery_and_recovery_are_durable() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let (_, message_id) = testutil::seed_message(&c, "a@test.dev", "One", false);
        let id = enqueue_at(&c, message_id, 10).unwrap();

        assert!(try_claim(&c, id, 20).unwrap());
        assert!(!try_claim(&c, id, 20).unwrap());
        assert!(retry(&c, id, 50, "native service unavailable").unwrap());
        assert!(list_due(&c, 49, 10).unwrap().is_empty());
        assert_eq!(list_due(&c, 50, 10).unwrap()[0].attempts, 1);

        assert!(try_claim(&c, id, 50).unwrap());
        assert_eq!(recover_delivering(&c, 60).unwrap(), 1);
        assert!(try_claim(&c, id, 60).unwrap());
        assert!(mark_delivered(&c, id, 61).unwrap());
        let row = get(&c, id).unwrap().unwrap();
        assert_eq!(row.state, "delivered");
        assert_eq!(row.attempts, 3);
        assert_eq!(row.delivered_at, Some(61));
        assert!(list_due(&c, i64::MAX, 10).unwrap().is_empty());
    }

    #[test]
    fn resolve_tab_uses_routed_value_then_heuristic() {
        let c = testutil::conn();
        testutil::seed_account(&c);

        // Explicit routed_tab wins verbatim.
        let (human_thread, _) = testutil::seed_message(&c, "alice@test.dev", "Hi", false);
        c.execute(
            "UPDATE threads SET routed_tab = 'split:7' WHERE id = ?1",
            params![human_thread],
        )
        .unwrap();
        assert_eq!(
            resolve_tab(&c, human_thread).unwrap(),
            Some(RoutedTab::Resolved("split:7".to_owned()))
        );

        // A pending thread reports Pending so the dispatcher can wait.
        c.execute(
            "UPDATE threads SET routed_tab = 'pending' WHERE id = ?1",
            params![human_thread],
        )
        .unwrap();
        assert_eq!(
            resolve_tab(&c, human_thread).unwrap(),
            Some(RoutedTab::Pending {
                fallback: "important".to_owned()
            })
        );

        // Null routed_tab falls back to Important for human mail...
        c.execute(
            "UPDATE threads SET routed_tab = NULL WHERE id = ?1",
            params![human_thread],
        )
        .unwrap();
        assert_eq!(
            resolve_tab(&c, human_thread).unwrap(),
            Some(RoutedTab::Resolved("important".to_owned()))
        );

        // ...and Other for all-automated mail.
        let (auto_thread, _) = testutil::seed_message(&c, "news@test.dev", "Digest", true);
        assert_eq!(
            resolve_tab(&c, auto_thread).unwrap(),
            Some(RoutedTab::Resolved("other".to_owned()))
        );

        assert_eq!(resolve_tab(&c, 9999).unwrap(), None);
    }

    #[test]
    fn scope_gates_by_routed_tab() {
        let tabs = vec!["important".to_owned(), "split:3".to_owned()];

        // "all" ignores the tab entirely.
        assert!(scope_allows("all", &[], "other"));
        assert!(scope_allows("all", &[], "label:9"));

        // "tabs" matches only the selected route keys.
        assert!(scope_allows("tabs", &tabs, "important"));
        assert!(scope_allows("tabs", &tabs, "split:3"));
        assert!(!scope_allows("tabs", &tabs, "other"));
        assert!(!scope_allows("tabs", &tabs, "split:4"));

        // The default (and any unknown value) is Important-only.
        assert!(scope_allows("important", &tabs, "important"));
        assert!(!scope_allows("important", &tabs, "other"));
        assert!(!scope_allows("", &tabs, "other"));
    }

    #[test]
    fn inbox_tabs_are_the_ones_the_app_shows() {
        let c = testutil::conn();
        c.execute_batch(
            "DELETE FROM labels; DELETE FROM split_rules;
             INSERT INTO labels (id, name, color, keyword, position, is_auto) VALUES
                 (3, 'News', '#fff', 'news', 0, 1), (4, 'Mine', '#fff', 'mine', 1, 0);
             INSERT INTO split_rules (id, name, target) VALUES
                 (7, 'Team', NULL), (8, 'Into news', 'label:3');",
        )
        .unwrap();
        let mut settings = crate::db::repo::settings::get(&c).unwrap();
        for (categories, expected) in [
            (true, &["important", "other", "split:7", "label:3"][..]),
            (false, &["important", "other", "split:7"][..]),
        ] {
            settings.auto_labels_enabled = categories;
            crate::db::repo::settings::set(&c, &settings).unwrap();
            assert_eq!(inbox_tabs(&c).unwrap(), expected);
        }
    }

    #[test]
    fn defer_pushes_out_pending_dispatch_only() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let (_, message_id) = testutil::seed_message(&c, "a@test.dev", "One", false);
        let id = enqueue_at(&c, message_id, 10).unwrap();

        assert!(defer(&c, id, 500).unwrap());
        assert!(list_due(&c, 499, 10).unwrap().is_empty());
        assert_eq!(list_due(&c, 500, 10).unwrap()[0].attempts, 0);

        // A claimed (in-flight) row is never rewound by defer.
        assert!(try_claim(&c, id, 500).unwrap());
        assert!(!defer(&c, id, 900).unwrap());
    }

    #[test]
    fn suppression_is_terminal_and_message_delete_cascades() {
        let c = testutil::conn();
        c.pragma_update(None, "foreign_keys", "ON").unwrap();
        testutil::seed_account(&c);
        let (_, message_id) = testutil::seed_message(&c, "a@test.dev", "Two", false);
        let id = enqueue_at(&c, message_id, 10).unwrap();
        assert!(mark_suppressed(&c, id, 11, "window focused").unwrap());
        let row = get(&c, id).unwrap().unwrap();
        assert_eq!(row.state, "suppressed");
        assert_eq!(row.suppression_reason.as_deref(), Some("window focused"));
        assert!(!mark_delivered(&c, id, 12).unwrap());

        c.execute("DELETE FROM messages WHERE id = ?1", params![message_id])
            .unwrap();
        assert!(get(&c, id).unwrap().is_none());
    }

    #[test]
    fn excerpt_drops_quotes_and_signature_and_caps_length() {
        let text = "Hi Dean,\n\nThe build is green again.\n\n-- \nAlice\n";
        assert_eq!(
            excerpt_text(Some(text), None).as_deref(),
            Some("Hi Dean, The build is green again.")
        );

        let reply =
            "Sounds good.\n\nOn Mon, 1 Dec 2026, Bob <bob@test.dev> wrote:\n> secret plan\n";
        assert_eq!(
            excerpt_text(Some(reply), None).as_deref(),
            Some("Sounds good.")
        );
        let inline = "> quoted line\nMy answer\n";
        assert_eq!(
            excerpt_text(Some(inline), None).as_deref(),
            Some("My answer")
        );
        let outlook = "Thanks!\n-----Original Message-----\nFrom: Bob\n";
        assert_eq!(
            excerpt_text(Some(outlook), None).as_deref(),
            Some("Thanks!")
        );

        let long = "word ".repeat(100);
        let cut = excerpt_text(Some(&long), None).unwrap();
        assert!(cut.ends_with("word…"), "{cut}");
        assert!(cut.chars().count() <= EXCERPT_MAX_CHARS + 1);

        assert_eq!(excerpt_text(Some(" \n "), None), None);
        assert_eq!(excerpt_text(None, None), None);
    }

    #[test]
    fn excerpt_reads_html_without_tags_or_quoted_history() {
        let html = "<html><head><style>p{color:red}</style></head><body>\
                    <p>Lunch at <b>noon</b>?</p>\
                    <div class=\"gmail_quote\"><p>On Monday Bob wrote:</p>\
                    <blockquote>old stuff</blockquote></div></body></html>";
        assert_eq!(
            excerpt_text(None, Some(html)).as_deref(),
            Some("Lunch at noon?")
        );
        // A whitespace-only text part falls back to the HTML.
        assert_eq!(
            excerpt_text(Some("  "), Some("<p>Hello</p>")).as_deref(),
            Some("Hello")
        );
    }

    #[test]
    fn body_excerpt_waits_for_the_body_and_never_shows_spam() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let (_, message_id) = testutil::seed_message(&c, "a@test.dev", "Hi", false);
        assert_eq!(body_excerpt(&c, message_id).unwrap(), BodyExcerpt::Pending);

        c.execute(
            "INSERT INTO message_bodies (message_id, text_body) VALUES (?1, 'See you at 5.')",
            params![message_id],
        )
        .unwrap();
        c.execute(
            "UPDATE messages SET body_state = 'cached' WHERE id = ?1",
            params![message_id],
        )
        .unwrap();
        assert_eq!(
            body_excerpt(&c, message_id).unwrap(),
            BodyExcerpt::Text("See you at 5.".into())
        );

        c.execute(
            "INSERT INTO folders (id, account_id, imap_name, role) VALUES (2, 1, 'Junk', 'spam')",
            [],
        )
        .unwrap();
        c.execute(
            "UPDATE messages SET folder_id = 2 WHERE id = ?1",
            params![message_id],
        )
        .unwrap();
        assert_eq!(
            body_excerpt(&c, message_id).unwrap(),
            BodyExcerpt::Unavailable
        );
        assert_eq!(body_excerpt(&c, 9_999).unwrap(), BodyExcerpt::Unavailable);
    }
}
