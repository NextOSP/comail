use crate::error::Result;
use crate::models::*;
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::parse_addrs;

fn summary_from_row(row: &Row) -> rusqlite::Result<ThreadSummary> {
    Ok(ThreadSummary {
        id: row.get("id")?,
        account_id: row.get("account_id")?,
        account_email: row.get("account_email")?,
        subject: row.get::<_, Option<String>>("subject")?.unwrap_or_default(),
        snippet: row.get("snippet")?,
        participants: parse_addrs(&row.get::<_, String>("participants_json")?),
        last_message_at: row.get("last_message_at")?,
        message_count: row.get("message_count")?,
        unread_count: row.get("unread_count")?,
        is_starred: row.get::<_, i64>("starred_count")? > 0,
        has_attachments: row.get::<_, i64>("attachment_count")? > 0,
        snoozed_until: row.get("snoozed_until")?,
        follow_up_at: row.get("follow_up_at")?,
        follow_up_due: row.get::<_, Option<i64>>("follow_up_fired")?.is_some(),
        send_from: row.get("send_from")?,
        send_state: row.get("send_state")?,
        labels: parse_id_list(
            &row.get::<_, Option<String>>("label_ids")?
                .unwrap_or_default(),
        ),
    })
}

/// Parse a SQLite `group_concat` result ("1,3,5") into a list of ids.
fn parse_id_list(csv: &str) -> Vec<i64> {
    csv.split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect()
}

const SUMMARY_SELECT: &str = "
    SELECT t.id, t.account_id, a.email AS account_email,
           (SELECT COALESCE(m.local_subject_prefix, '') || m.subject
              FROM visible_messages m WHERE m.thread_id = t.id ORDER BY m.date DESC LIMIT 1) AS subject,
           t.snippet, t.participants_json, t.last_message_at, t.message_count,
           t.unread_count, t.starred_count, t.attachment_count,
           s.wake_at AS snoozed_until,
           (SELECT f.remind_at FROM follow_ups f JOIN messages fm ON fm.id = f.message_id
              WHERE fm.thread_id = t.id ORDER BY f.remind_at LIMIT 1) AS follow_up_at,
           (SELECT MAX(f.fired_at) FROM follow_ups f JOIN messages fm ON fm.id = f.message_id
              WHERE fm.thread_id = t.id) AS follow_up_fired,
           (SELECT q.send_from FROM messages qm JOIN queued_sends q ON q.message_id = qm.id
              WHERE qm.thread_id = t.id AND qm.is_draft = 1 ORDER BY q.id DESC LIMIT 1) AS send_from,
           (SELECT q.send_state FROM messages qm JOIN send_states q ON q.message_id = qm.id
              WHERE qm.thread_id = t.id AND qm.is_draft = 1 AND q.kind = 'send'
              ORDER BY q.active DESC, q.id DESC LIMIT 1) AS send_state,
           (SELECT group_concat(DISTINCT ml.label_id) FROM message_labels ml
              JOIN visible_messages ml_m ON ml_m.id = ml.message_id
              WHERE ml_m.thread_id = t.id) AS label_ids
    FROM threads t
    JOIN accounts a ON a.id = t.account_id
    LEFT JOIN snoozes s ON s.thread_id = t.id";

pub fn create(
    conn: &Connection,
    account_id: i64,
    gm_thrid: Option<&str>,
    subject_norm: &str,
) -> Result<i64> {
    conn.execute(
        "INSERT INTO threads (account_id, gm_thrid, subject_norm, id) VALUES (?1,?2,?3,?4)",
        params![
            account_id,
            gm_thrid,
            subject_norm,
            crate::replication::schema::local_id(conn)?
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn by_gm_thrid(conn: &Connection, account_id: i64, gm_thrid: &str) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT id FROM threads WHERE account_id = ?1 AND gm_thrid = ?2 LIMIT 1",
            params![account_id, gm_thrid],
            |r| r.get(0),
        )
        .optional()?)
}

/// Thread that contains a message whose RFC Message-ID is in `refs`.
pub fn by_references(conn: &Connection, account_id: i64, refs: &[String]) -> Result<Option<i64>> {
    for r in refs {
        let hit: Option<i64> = conn
            .query_row(
                "SELECT m.thread_id FROM messages m
                 WHERE m.account_id = ?1 AND m.message_id = ?2 AND m.thread_id IS NOT NULL
                 LIMIT 1",
                params![account_id, r],
                |row| row.get(0),
            )
            .optional()?;
        if hit.is_some() {
            return Ok(hit);
        }
        // Also match messages that themselves referenced r (sibling replies).
        let hit: Option<i64> = conn
            .query_row(
                "SELECT m.thread_id FROM message_refs mr
                 JOIN messages m ON m.id = mr.message_id
                 WHERE m.account_id = ?1 AND mr.ref_message_id = ?2 AND m.thread_id IS NOT NULL
                 LIMIT 1",
                params![account_id, r],
                |row| row.get(0),
            )
            .optional()?;
        if hit.is_some() {
            return Ok(hit);
        }
    }
    Ok(None)
}

/// Thread of a stored message that names `message_id` in its References or
/// In-Reply-To: a reply that synced before the message it answers.
pub fn by_reply_to(conn: &Connection, account_id: i64, message_id: &str) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT m.thread_id FROM message_refs mr
             JOIN messages m ON m.id = mr.message_id
             WHERE m.account_id = ?1 AND mr.ref_message_id = ?2 AND m.thread_id IS NOT NULL
             LIMIT 1",
            params![account_id, message_id],
            |row| row.get(0),
        )
        .optional()?)
}

/// Subject fallback candidates: threads with the same normalized subject whose
/// span (first to last visible message) comes within `window_ms` of `date_ms`
/// on either side. Closest first, then most recent. Bounding both ends keeps
/// a history backfill (newest first) from attaching an old reply to a recent
/// thread that merely shares a generic subject.
pub fn by_subject(
    conn: &Connection,
    account_id: i64,
    subject_norm: &str,
    date_ms: i64,
    window_ms: i64,
) -> Result<Vec<i64>> {
    if subject_norm.is_empty() {
        return Ok(Vec::new());
    }
    let since = date_ms.saturating_sub(window_ms);
    let until = date_ms.saturating_add(window_ms);
    let mut stmt = conn.prepare_cached(
        "SELECT t.id FROM threads t
         JOIN visible_messages m ON m.thread_id = t.id
         WHERE t.account_id = ?1 AND t.subject_norm = ?2 AND t.last_message_at >= ?3
         GROUP BY t.id
         HAVING MIN(m.date) <= ?4 AND MAX(m.date) >= ?3
         ORDER BY MAX(0, MIN(m.date) - ?5, ?5 - MAX(m.date)), MAX(m.date) DESC
         LIMIT 20",
    )?;
    let ids = stmt
        .query_map(
            params![account_id, subject_norm, since, until, date_ms],
            |r| r.get(0),
        )?
        .collect::<rusqlite::Result<Vec<i64>>>()?;
    Ok(ids)
}

pub fn gm_thrid(conn: &Connection, thread_id: i64) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT gm_thrid FROM threads WHERE id = ?1",
            params![thread_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten())
}

/// Record Gmail's thread id on a thread that has none yet.
pub fn adopt_gm_thrid(conn: &Connection, thread_id: i64, gm_thrid: &str) -> Result<()> {
    conn.execute(
        "UPDATE threads SET gm_thrid = ?2 WHERE id = ?1 AND gm_thrid IS NULL",
        params![thread_id, gm_thrid],
    )?;
    Ok(())
}

/// Lowercased addresses on a thread's visible messages: every sender and
/// recipient, and separately the senders of its outgoing messages (the
/// account's own addresses, aliases included).
pub fn addresses(
    conn: &Connection,
    thread_id: i64,
) -> Result<(
    std::collections::HashSet<String>,
    std::collections::HashSet<String>,
)> {
    let mut stmt = conn.prepare_cached(
        "SELECT from_addr, to_json, cc_json, is_outgoing FROM visible_messages
         WHERE thread_id = ?1",
    )?;
    let mut rows = stmt.query(params![thread_id])?;
    let mut all = std::collections::HashSet::new();
    let mut own = std::collections::HashSet::new();
    while let Some(row) = rows.next()? {
        let from: Option<String> = row.get(0)?;
        if let Some(from) = from
            .map(|f| f.trim().to_lowercase())
            .filter(|f| !f.is_empty())
        {
            if row.get::<_, i64>(3)? != 0 {
                own.insert(from.clone());
            }
            all.insert(from);
        }
        for col in [1, 2] {
            for a in parse_addrs(&row.get::<_, String>(col)?) {
                let email = a.email.trim().to_lowercase();
                if !email.is_empty() {
                    all.insert(email);
                }
            }
        }
    }
    Ok((all, own))
}

/// Recompute a thread's denormalized aggregates from its visible messages.
pub fn recompute(conn: &Connection, thread_id: i64) -> Result<()> {
    // Pending deletes retain physical rows for retries and failure recovery.
    // Only physically empty threads may be removed (including their snoozes).
    let exists: Option<i64> = conn
        .query_row(
            "SELECT COUNT(*) FROM messages WHERE thread_id = ?1",
            params![thread_id],
            |r| r.get(0),
        )
        .optional()?;
    if exists.unwrap_or(0) == 0 {
        conn.execute("DELETE FROM threads WHERE id = ?1", params![thread_id])?;
        return Ok(());
    }
    conn.execute(
        "UPDATE threads SET
            last_message_at = (SELECT COALESCE(MAX(date),0) FROM visible_messages WHERE thread_id = ?1),
            message_count   = (SELECT COUNT(*) FROM visible_messages WHERE thread_id = ?1),
            unread_count    = (SELECT COUNT(*) FROM visible_messages WHERE thread_id = ?1 AND is_read = 0 AND is_draft = 0),
            starred_count   = (SELECT COUNT(*) FROM visible_messages WHERE thread_id = ?1 AND is_starred = 1),
            attachment_count= (SELECT COUNT(*) FROM visible_messages WHERE thread_id = ?1 AND has_attachments = 1),
            snippet         = COALESCE((SELECT snippet FROM visible_messages WHERE thread_id = ?1 ORDER BY date DESC LIMIT 1), '')
         WHERE id = ?1",
        params![thread_id],
    )?;
    // Participants: distinct senders, most recent first, capped at 5.
    let mut stmt = conn.prepare(
        "SELECT from_name, from_addr, MAX(date) FROM visible_messages
         WHERE thread_id = ?1 AND from_addr IS NOT NULL
         GROUP BY LOWER(from_addr) ORDER BY MAX(date) DESC LIMIT 5",
    )?;
    let parts = stmt
        .query_map(params![thread_id], |r| {
            Ok(Address {
                name: r.get(0)?,
                email: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    conn.execute(
        "UPDATE threads SET participants_json = ?2 WHERE id = ?1",
        params![thread_id, serde_json::to_string(&parts)?],
    )?;
    Ok(())
}

/// Senders saved in a synced address book are shown under that name.
fn with_book_names(conn: &Connection, threads: &mut [ThreadSummary]) -> Result<()> {
    super::contacts::apply_book_names(
        conn,
        threads
            .iter_mut()
            .flat_map(|t| t.participants.iter_mut())
            .collect(),
    )
}

pub fn get_summary(conn: &Connection, thread_id: i64) -> Result<Option<ThreadSummary>> {
    let sql = format!(
        "{SUMMARY_SELECT} WHERE t.id = ?1 AND EXISTS (SELECT 1 FROM visible_messages m WHERE m.thread_id = t.id)"
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let mut summary = stmt
        .query_row(params![thread_id], summary_from_row)
        .optional()?;
    if let Some(t) = summary.as_mut() {
        with_book_names(conn, std::slice::from_mut(t))?;
    }
    Ok(summary)
}

/// Summaries for many threads in one query, returned in `thread_ids` order.
/// Ids that no longer exist are silently skipped. Plain `prepare` (not
/// cached): the placeholder arity varies per call and would pollute the
/// statement cache.
pub fn get_summaries(conn: &Connection, thread_ids: &[i64]) -> Result<Vec<ThreadSummary>> {
    if thread_ids.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = thread_ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!(
        "{SUMMARY_SELECT} WHERE t.id IN ({placeholders}) AND EXISTS (SELECT 1 FROM visible_messages m WHERE m.thread_id = t.id)"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(
            rusqlite::params_from_iter(thread_ids.iter()),
            summary_from_row,
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut by_id: std::collections::HashMap<i64, ThreadSummary> =
        rows.into_iter().map(|t| (t.id, t)).collect();
    let mut ordered: Vec<ThreadSummary> = thread_ids
        .iter()
        .filter_map(|id| by_id.remove(id))
        .collect();
    with_book_names(conn, &mut ordered)?;
    Ok(ordered)
}

/// Which inbox tab to filter to. Overlay tabs (Split/AutoLabel) read the single
/// resolved `threads.routed_tab` so a thread appears in exactly one; the
/// Important/Other defaults catch everything still unrouted. Manual (user)
/// labels are a cross-cutting filter, not a routed tab.
pub enum TabFilter {
    Important,
    Other,
    Split(i64),
    AutoLabel(i64),
    ManualLabel(i64),
}

pub struct ListArgs {
    pub view: View,
    pub tab: Option<TabFilter>,
    pub account_id: Option<i64>,
    /// Restrict to threads with a message in this folder (user-folder view).
    pub folder_id: Option<i64>,
    pub cursor: Option<i64>,
    pub limit: i64,
}

/// Important/Other follows the newest incoming message. Requiring every
/// historical message to have the same type made mixed threads match neither
/// tab (for example, an automated notification followed by a human reply).
const HUMAN_BUCKET: &str = "(SELECT m.is_automated FROM visible_messages m
        WHERE m.thread_id = t.id AND m.is_draft = 0 AND m.is_outgoing = 0
        ORDER BY m.date DESC, m.id DESC LIMIT 1) = 0";

const AUTO_BUCKET: &str = "(SELECT m.is_automated FROM visible_messages m
        WHERE m.thread_id = t.id AND m.is_draft = 0 AND m.is_outgoing = 0
        ORDER BY m.date DESC, m.id DESC LIMIT 1) = 1";

/// Threads whose "remind me if no reply" came due (#188): they sit in the
/// inbox, under Important, until archived or answered.
const FOLLOW_UP_DUE: &str = "t.id IN (SELECT fm.thread_id FROM follow_ups f
        JOIN messages fm ON fm.id = f.message_id
        WHERE f.fired_at IS NOT NULL AND fm.thread_id IS NOT NULL)";

fn important_tab_predicate() -> String {
    format!(
        "(t.routed_tab = 'important'
        OR ((t.routed_tab IS NULL OR t.routed_tab = 'pending') AND ({HUMAN_BUCKET}))
        OR {FOLLOW_UP_DUE})"
    )
}

/// Count every important conversation with an unread inbox message, then
/// return only the newest examples for the spoken briefing.
pub(crate) fn unread_important_sample(conn: &Connection) -> Result<(i64, Vec<ThreadSummary>)> {
    let sql = format!(
        "SELECT t.id, COUNT(*) OVER () FROM threads t
         WHERE t.id IN (
             SELECT m.thread_id FROM folders f JOIN visible_messages m ON m.folder_id = f.id
             WHERE f.role = 'inbox' AND m.is_read = 0 AND m.is_draft = 0
         ) AND NOT EXISTS (SELECT 1 FROM snoozes s WHERE s.thread_id = t.id)
         AND {} ORDER BY t.last_message_at DESC, t.id DESC LIMIT 6",
        important_tab_predicate()
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let mut rows = stmt.query([])?;
    let mut ids = Vec::new();
    let mut total = 0;
    while let Some(row) = rows.next()? {
        ids.push(row.get(0)?);
        total = row.get(1)?;
    }
    Ok((total, get_summaries(conn, &ids)?))
}

/// A normal view needs at least one message outside Trash/Spam. Use EXISTS,
/// not a thread-wide exclusion: mixed conversations can still contain live mail.
/// LEFT JOIN preserves local-only drafts and user folders without special roles.
pub(super) const HAS_VISIBLE_MAIL: &str = "EXISTS (
    SELECT 1 FROM visible_messages vm LEFT JOIN folders vf ON vf.id = vm.folder_id
    WHERE vm.thread_id = t.id AND COALESCE(vf.role, '') NOT IN ('trash', 'spam'))";

/// A star on discarded mail must not qualify a live, unstarred reply.
/// Threads with an email waiting to go out (#218): a draft whose send is
/// scheduled, on its way, or failed and waiting for the user.
pub(crate) const OUTBOX_THREADS: &str = "SELECT m.thread_id FROM visible_messages m
     JOIN pending_actions pa ON pa.message_id = m.id
     WHERE m.is_draft = 1 AND pa.kind = 'send' AND pa.state IN ('pending', 'inflight', 'failed')";

pub(super) const HAS_VISIBLE_STAR: &str = "EXISTS (
    SELECT 1 FROM visible_messages vm LEFT JOIN folders vf ON vf.id = vm.folder_id
    WHERE vm.thread_id = t.id AND vm.is_starred = 1
      AND COALESCE(vf.role, '') NOT IN ('trash', 'spam'))";

pub fn list(conn: &Connection, args: &ListArgs) -> Result<ThreadPage> {
    let mut where_clauses: Vec<String> = Vec::new();
    let mut bind: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();

    // `t.id IN (…)`, not a correlated EXISTS: the folder's thread set is built
    // once through the folder index instead of probed for every thread in the
    // database, which made small views (the inbox) cost as much as the whole
    // mailbox. Same rows either way.
    let role_exists = |role: &str, bind: &mut Vec<Box<dyn rusqlite::types::ToSql>>| {
        bind.push(Box::new(role.to_string()));
        format!(
            "t.id IN (SELECT m.thread_id FROM visible_messages m JOIN folders f ON f.id = m.folder_id
                      WHERE f.role = ?{} AND m.thread_id IS NOT NULL)",
            bind.len()
        )
    };

    match args.view {
        View::Inbox => {
            let c = role_exists(roles::INBOX, &mut bind);
            where_clauses.push(format!("({c} OR {FOLLOW_UP_DUE})"));
            where_clauses.push("s.thread_id IS NULL".into());
        }
        View::Starred => where_clauses.push(HAS_VISIBLE_STAR.into()),
        View::Snoozed => where_clauses.push(format!(
            "s.thread_id IS NOT NULL AND s.wake_at < {}",
            super::snoozes::ASIDE_AT
        )),
        View::Aside => where_clauses.push(format!("s.wake_at >= {}", super::snoozes::ASIDE_AT)),
        View::Sent => {
            let c = role_exists(roles::SENT, &mut bind);
            where_clauses.push(format!(
                "({c} OR t.id IN (SELECT m.thread_id FROM visible_messages m
                JOIN private_sent_snapshots s ON s.message_id=m.id
                WHERE m.folder_id IS NULL AND m.uid IS NULL))"
            ));
        }
        View::Drafts => {
            bind.push(Box::new(roles::DRAFTS.to_string()));
            where_clauses.push(format!(
                "EXISTS (SELECT 1 FROM visible_messages m JOIN folders f ON f.id = m.folder_id
                         WHERE m.thread_id = t.id AND m.is_draft = 1 AND f.role = ?{})",
                bind.len()
            ));
        }
        View::Outbox => where_clauses.push(format!("t.id IN ({OUTBOX_THREADS})")),
        View::Done => {
            let c = role_exists(roles::ARCHIVE, &mut bind);
            let inbox = role_exists(roles::INBOX, &mut bind);
            where_clauses.push(c);
            where_clauses.push(format!("NOT {inbox}"));
        }
        View::Trash => {
            let c = role_exists(roles::TRASH, &mut bind);
            where_clauses.push(c);
        }
        View::Spam => {
            let c = role_exists(roles::SPAM, &mut bind);
            where_clauses.push(c);
        }
        View::All => {}
    }

    // Explicit folders are concrete mailboxes; do not hide Trash/Spam when
    // requested through a folder id. Other folder-specific views already scope
    // membership by their role.
    if args.folder_id.is_none()
        && matches!(
            args.view,
            View::All | View::Starred | View::Snoozed | View::Aside
        )
    {
        where_clauses.push(HAS_VISIBLE_MAIL.into());
    }

    if let Some(acc) = args.account_id {
        bind.push(Box::new(acc));
        where_clauses.push(format!("t.account_id = ?{}", bind.len()));
    }
    match &args.tab {
        Some(TabFilter::Important) => where_clauses.push(important_tab_predicate()),
        Some(TabFilter::Other) => where_clauses.push(format!(
            "(t.routed_tab = 'other'
              OR ((t.routed_tab IS NULL OR t.routed_tab = 'pending') AND ({AUTO_BUCKET})))"
        )),
        Some(TabFilter::Split(id)) => {
            bind.push(Box::new(format!("split:{id}")));
            where_clauses.push(format!("t.routed_tab = ?{}", bind.len()));
        }
        Some(TabFilter::AutoLabel(id)) => {
            bind.push(Box::new(format!("label:{id}")));
            where_clauses.push(format!("t.routed_tab = ?{}", bind.len()));
        }
        Some(TabFilter::ManualLabel(id)) => {
            bind.push(Box::new(*id));
            where_clauses.push(format!(
                "EXISTS (SELECT 1 FROM message_labels ml JOIN visible_messages m ON m.id = ml.message_id
                         WHERE m.thread_id = t.id AND ml.label_id = ?{})",
                bind.len()
            ));
        }
        None => {}
    }
    if let Some(folder_id) = args.folder_id {
        bind.push(Box::new(folder_id));
        where_clauses.push(format!(
            "EXISTS (SELECT 1 FROM visible_messages m WHERE m.thread_id = t.id AND m.folder_id = ?{})",
            bind.len()
        ));
    }
    if let Some(cur) = args.cursor {
        bind.push(Box::new(cur));
        where_clauses.push(format!("t.last_message_at < ?{}", bind.len()));
    }

    let where_sql = if where_clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", where_clauses.join(" AND "))
    };
    // The sorter can discard rows after computing their subject and labels.
    // Materialize the page first so only returned rows run those subqueries.
    let sql = format!(
        "WITH page AS MATERIALIZED (
             SELECT t.id FROM threads t
             LEFT JOIN snoozes s ON s.thread_id = t.id
             {where_sql}
             ORDER BY t.last_message_at DESC, t.id DESC LIMIT {}
         )
         {SUMMARY_SELECT} JOIN page ON page.id = t.id
         ORDER BY t.last_message_at DESC, t.id DESC",
        args.limit + 1
    );

    let mut stmt = conn.prepare(&sql)?;
    let params_ref: Vec<&dyn rusqlite::types::ToSql> = bind.iter().map(|b| b.as_ref()).collect();
    let mut threads = stmt
        .query_map(params_ref.as_slice(), summary_from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let next_cursor = if threads.len() as i64 > args.limit {
        let overflow_at = threads[args.limit as usize].last_message_at;
        threads.truncate(args.limit as usize);
        let last_at = threads.last().map(|t| t.last_message_at);
        // The cursor is a bare timestamp and the next page asks for strictly
        // older threads, so threads sharing the boundary timestamp (common:
        // Date headers have one-second resolution) would be skipped. Finish
        // the tie group on this page instead.
        if last_at == Some(overflow_at) {
            let mut tie_clauses = where_clauses.clone();
            tie_clauses.push(format!("t.last_message_at = {overflow_at}"));
            let sql = format!(
                "{SUMMARY_SELECT} WHERE {} ORDER BY t.id DESC",
                tie_clauses.join(" AND ")
            );
            let mut stmt = conn.prepare(&sql)?;
            let have: std::collections::HashSet<i64> = threads.iter().map(|t| t.id).collect();
            for t in stmt.query_map(params_ref.as_slice(), summary_from_row)? {
                let t = t?;
                if !have.contains(&t.id) {
                    threads.push(t);
                }
            }
        }
        last_at
    } else {
        None
    };
    with_book_names(conn, &mut threads)?;
    Ok(ThreadPage {
        threads,
        next_cursor,
    })
}

/// Unstarred inbox threads (as the inbox list defines them) in this message's
/// account that hold list mail (a List-Unsubscribe header) from the same
/// sender. Mailing lists send from the poster's own address, so a person's
/// one-to-one mail must not count as that list's.
pub fn sender_inbox_threads(conn: &Connection, message_id: i64) -> Result<Vec<i64>> {
    let sql = format!(
        "SELECT t.id FROM threads t
         JOIN visible_messages src ON src.id = ?1 AND src.account_id = t.account_id
         WHERE t.id IN (SELECT m.thread_id FROM visible_messages m JOIN folders f ON f.id = m.folder_id
                        WHERE f.role = 'inbox' AND m.thread_id IS NOT NULL)
           AND NOT EXISTS (SELECT 1 FROM snoozes s WHERE s.thread_id = t.id)
           AND EXISTS (SELECT 1 FROM visible_messages m
                       WHERE m.thread_id = t.id AND LOWER(m.from_addr) = LOWER(src.from_addr)
                         AND m.list_unsubscribe IS NOT NULL)
           AND NOT {HAS_VISIBLE_STAR}
         ORDER BY t.last_message_at DESC, t.id DESC"
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let ids = stmt
        .query_map(params![message_id], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<i64>>>()?;
    Ok(ids)
}

#[cfg(test)]
#[path = "threads_visibility_tests.rs"]
mod visibility_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testutil;
    use crate::models::View;

    #[test]
    fn brief_counts_older_unread_inbox_threads_before_limiting_examples() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        for i in 0..9 {
            testutil::seed_message(&c, "sender@test", &format!("Earlier {i}"), false);
        }
        for _ in 0..45 {
            let (tid, mid) = testutil::seed_message(&c, "sender@test", "Recent read", false);
            c.execute("UPDATE messages SET is_read=1 WHERE id=?1", [mid])
                .unwrap();
            recompute(&c, tid).unwrap();
        }
        testutil::seed_message(&c, "bot@test", "Other tab", true);
        let (total, sample) = unread_important_sample(&c).unwrap();
        assert_eq!(total, 9);
        assert_eq!(sample.len(), 6);
        assert_eq!(sample[0].subject, "Earlier 8");
        assert!(sample.iter().all(|t| t.subject.starts_with("Earlier ")));
    }

    #[test]
    fn normal_views_hide_discarded_threads_but_keep_mixed_and_explicit_folders() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        c.execute_batch(
            "INSERT INTO folders(id,account_id,imap_name,role) VALUES
            (2,1,'Trash','trash'),(3,1,'Spam','spam');",
        )
        .unwrap();
        let (tid, mid) = testutil::seed_message(&c, "sender@test.dev", "visible", false);
        c.execute("UPDATE messages SET is_starred=1 WHERE thread_id=?1", [tid])
            .unwrap();
        let listed = |view, folder_id| {
            list(
                &c,
                &ListArgs {
                    view,
                    folder_id,
                    tab: None,
                    account_id: None,
                    cursor: None,
                    limit: 50,
                },
            )
            .unwrap()
            .threads
            .len()
        };
        for folder in [2, 3] {
            c.execute(
                "UPDATE messages SET folder_id=?1 WHERE id=?2",
                rusqlite::params![folder, mid],
            )
            .unwrap();
            assert_eq!(listed(View::All, None), 0);
            assert_eq!(listed(View::Starred, None), 0);
            assert_eq!(listed(View::All, Some(folder)), 1);
            let counts = super::super::counts::unread_counts(&c, None, &[], &[]).unwrap();
            assert_eq!(counts.views["starred"], 0);
        }
        let (_, other) = testutil::seed_message(&c, "reply@test.dev", "reply", false);
        c.execute(
            "UPDATE messages SET thread_id=?1 WHERE id=?2",
            rusqlite::params![tid, other],
        )
        .unwrap();
        assert_eq!(
            listed(View::Starred, None),
            0,
            "a discarded star must not qualify a live unstarred reply"
        );
    }

    #[test]
    fn paging_never_skips_threads_sharing_a_timestamp() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        // Five threads, all at the same instant (seed_message uses t=1000).
        for i in 0..5 {
            testutil::seed_message(&c, &format!("p{i}@x.io"), &format!("s{i}"), false);
        }
        let page = |cursor| {
            list(
                &c,
                &ListArgs {
                    view: View::Inbox,
                    tab: None,
                    account_id: None,
                    folder_id: None,
                    cursor,
                    limit: 2,
                },
            )
            .unwrap()
        };
        let first = page(None);
        let mut seen: Vec<i64> = first.threads.iter().map(|t| t.id).collect();
        if let Some(cur) = first.next_cursor {
            seen.extend(page(Some(cur)).threads.iter().map(|t| t.id));
        }
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), 5);
    }

    #[test]
    fn sender_inbox_threads_match_the_unstarred_inbox_of_that_account() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        c.execute_batch(
            "INSERT INTO accounts (id,email,provider,auth_kind,username,imap_host,imap_port,smtp_host,smtp_port,created_at)
             VALUES (2,'other@test.dev','imap','password','o','h',993,'h',587,0);
             INSERT INTO folders(id,account_id,imap_name,role) VALUES
             (2,1,'Archive','archive'),(3,1,'[Gmail]/All Mail','all'),(4,2,'INBOX','inbox');",
        )
        .unwrap();
        let (unsub_tid, unsub_mid) = testutil::seed_message(&c, "News@List.example", "a", false);
        let (upper_tid, _) = testutil::seed_message(&c, "NEWS@list.example", "b", false);
        let (starred_tid, starred_mid) =
            testutil::seed_message(&c, "news@list.example", "c", false);
        let (archived_tid, archived_mid) =
            testutil::seed_message(&c, "news@list.example", "d", false);
        let (other_acct_tid, other_acct_mid) =
            testutil::seed_message(&c, "news@list.example", "e", false);
        testutil::seed_message(&c, "someone@else.example", "f", false);
        c.execute(
            "UPDATE messages SET list_unsubscribe='<mailto:u@list.example>'
             WHERE LOWER(from_addr) = 'news@list.example'",
            [],
        )
        .unwrap();
        // The same address writing one-to-one, without the list header.
        let (personal_tid, _) = testutil::seed_message(&c, "news@list.example", "g", false);
        c.execute(
            "UPDATE messages SET is_starred=1 WHERE id=?1",
            [starred_mid],
        )
        .unwrap();
        c.execute(
            "UPDATE messages SET folder_id=2 WHERE id=?1",
            [archived_mid],
        )
        .unwrap();
        c.execute(
            "UPDATE threads SET account_id=2 WHERE id=?1",
            [other_acct_tid],
        )
        .unwrap();
        c.execute(
            "UPDATE messages SET account_id=2, folder_id=4 WHERE id=?1",
            [other_acct_mid],
        )
        .unwrap();
        // Gmail keeps the same message in INBOX and All Mail.
        c.execute(
            "INSERT INTO messages (thread_id, account_id, folder_id, uid, message_id, subject,
             from_addr, date, is_read, is_automated, is_draft, is_outgoing)
             VALUES (?1, 1, 3, 900, 'mid-' || ?1, 'a', 'News@List.example', 1000, 0, 0, 0, 0)",
            [unsub_tid],
        )
        .unwrap();

        let mut found = sender_inbox_threads(&c, unsub_mid).unwrap();
        found.sort();
        assert_eq!(found, vec![unsub_tid, upper_tid]);
        for excluded in [starred_tid, archived_tid, other_acct_tid, personal_tid] {
            assert!(!found.contains(&excluded));
        }
    }
}
