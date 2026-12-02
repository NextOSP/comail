//! Thread resolution: Gmail's X-GM-THRID when the server reports it, then
//! References/In-Reply-To in both directions (JWZ-lite), then a
//! normalized-subject fallback around the thread's span, else a new thread.

use crate::db::repo;
use crate::error::Result;
use crate::mime::{ParsedHeaders, normalize_subject};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{HashMap, HashSet};

const SUBJECT_WINDOW_MS: i64 = 14 * 24 * 3600 * 1000;

pub fn resolve_thread(
    conn: &Connection,
    account_id: i64,
    headers: &ParsedHeaders,
    date_ms: i64,
    gm_thrid: Option<&str>,
) -> Result<i64> {
    let subject_norm = normalize_subject(&headers.subject);

    // Gmail already grouped the conversation; its thread id is authoritative.
    if let Some(gm) = gm_thrid
        && let Some(tid) = repo::threads::by_gm_thrid(conn, account_id, gm)?
    {
        return Ok(tid);
    }

    // Parents and siblings first, then replies: during a newest-first
    // backfill the replies to this message are often already stored and name
    // it in their References.
    let linked = if headers.references.is_empty() {
        None
    } else {
        repo::threads::by_references(conn, account_id, &headers.references)?
    };
    let linked = match (linked, headers.message_id.as_deref()) {
        (None, Some(own)) => repo::threads::by_reply_to(conn, account_id, own)?,
        (linked, _) => linked,
    };
    if let Some(tid) = linked {
        match (gm_thrid, repo::threads::gm_thrid(conn, tid)?) {
            (Some(gm), None) => {
                repo::threads::adopt_gm_thrid(conn, tid, gm)?;
                return Ok(tid);
            }
            // Gmail split this message off (e.g. the subject changed).
            (Some(gm), Some(theirs)) if theirs != gm => {}
            _ => return Ok(tid),
        }
    }

    // Subject fallback only for replies (has Re:-style prefix stripped away
    // meaningfully) or when references exist but matched nothing yet. Never
    // when Gmail named a thread: no stored message belongs to it yet.
    let looks_like_reply = normalize_subject(&headers.subject)
        != headers.subject.trim().to_lowercase()
        || !headers.references.is_empty();
    if gm_thrid.is_none() && looks_like_reply && !subject_norm.is_empty() {
        let candidates =
            repo::threads::by_subject(conn, account_id, &subject_norm, date_ms, SUBJECT_WINDOW_MS)?;
        if !candidates.is_empty() {
            let account_email = account_email(conn, account_id)?;
            for tid in candidates {
                if shares_participant(conn, tid, headers, &account_email)? {
                    return Ok(tid);
                }
            }
        }
    }

    repo::threads::create(conn, account_id, gm_thrid, &subject_norm)
}

fn account_email(conn: &Connection, account_id: i64) -> Result<String> {
    Ok(conn
        .query_row(
            "SELECT email FROM accounts WHERE id = ?1",
            params![account_id],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .unwrap_or_default()
        .trim()
        .to_lowercase())
}

/// A subject match alone is weak evidence: "Re: Following up" from a stranger
/// is not a reply to someone else's "Following up". Require at least one
/// address in common besides the account's own. With nothing to compare on
/// either side, the subject match stands.
fn shares_participant(
    conn: &Connection,
    thread_id: i64,
    headers: &ParsedHeaders,
    account_email: &str,
) -> Result<bool> {
    let (mut thread, own) = repo::threads::addresses(conn, thread_id)?;
    let is_own = |email: &str| email == account_email || own.contains(email);
    thread.retain(|email| !is_own(email));
    let incoming: HashSet<String> = headers
        .from
        .iter()
        .chain(&headers.reply_to)
        .chain(&headers.to)
        .chain(&headers.cc)
        .map(|a| a.email.trim().to_lowercase())
        .filter(|email| !email.is_empty() && !is_own(email))
        .collect();
    if thread.is_empty() || incoming.is_empty() {
        return Ok(true);
    }
    Ok(!thread.is_disjoint(&incoming))
}

/// Split threads that the old one-sided subject window merged. Messages that
/// are linked through Message-ID/References always stay together; groups of
/// them are kept together while their date spans come within the subject
/// window of each other, which is what the current rule would allow. Every
/// other group moves to a new thread with the same subject. The group holding
/// the newest message keeps the original thread (and its snooze). No message
/// is deleted. Threads with queued remote actions or a Gmail thread id are
/// left alone. Returns the number of threads created.
pub fn split_subject_merges(conn: &Connection) -> Result<usize> {
    let candidates: Vec<i64> = {
        let mut stmt = conn.prepare(
            "SELECT t.id FROM threads t
             JOIN messages m ON m.thread_id = t.id
             WHERE t.gm_thrid IS NULL
               AND NOT EXISTS (
                 SELECT 1 FROM pending_actions p
                 WHERE p.state IN ('pending', 'inflight')
                   AND (p.thread_id = t.id OR p.message_id IN
                        (SELECT id FROM messages WHERE thread_id = t.id)))
             GROUP BY t.id
             HAVING COUNT(*) > 1 AND MAX(m.date) - MIN(m.date) > ?1",
        )?;
        stmt.query_map(params![SUBJECT_WINDOW_MS], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut created = 0;
    for thread_id in candidates {
        let groups = subject_groups(conn, thread_id)?;
        if groups.len() < 2 {
            continue;
        }
        for group in &groups[..groups.len() - 1] {
            conn.execute(
                "INSERT INTO threads (account_id, subject_norm, routed_tab, tab_override)
                 SELECT account_id, subject_norm, routed_tab, tab_override
                 FROM threads WHERE id = ?1",
                params![thread_id],
            )?;
            let new_id = conn.last_insert_rowid();
            for &message in group {
                conn.execute(
                    "UPDATE messages SET thread_id = ?1 WHERE id = ?2",
                    params![new_id, message],
                )?;
                conn.execute(
                    "UPDATE notification_outbox SET thread_id = ?1 WHERE message_id = ?2",
                    params![new_id, message],
                )?;
            }
            repo::threads::recompute(conn, new_id)?;
            created += 1;
        }
        repo::threads::recompute(conn, thread_id)?;
        tracing::info!(
            thread_id,
            parts = groups.len(),
            "split a thread joined only by subject"
        );
    }
    Ok(created)
}

/// The thread's messages grouped as the current rules would thread them,
/// oldest group first.
fn subject_groups(conn: &Connection, thread_id: i64) -> Result<Vec<Vec<i64>>> {
    let mut stmt = conn.prepare_cached(
        "SELECT m.id, m.date, m.message_id, r.ref_message_id
         FROM messages m LEFT JOIN message_refs r ON r.message_id = m.id
         WHERE m.thread_id = ?1
         ORDER BY m.id",
    )?;
    let mut rows = stmt.query(params![thread_id])?;
    let mut ids: Vec<i64> = Vec::new();
    let mut dates: Vec<i64> = Vec::new();
    let mut parent: Vec<usize> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut link = |parent: &mut Vec<usize>, key: String, i: usize| match seen.get(&key) {
        Some(&j) => {
            let (a, b) = (find(parent, i), find(parent, j));
            parent[a] = b;
        }
        None => {
            seen.insert(key, i);
        }
    };
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        if ids.last() != Some(&id) {
            ids.push(id);
            dates.push(row.get(1)?);
            parent.push(ids.len() - 1);
            if let Some(own) = row.get::<_, Option<String>>(2)? {
                link(&mut parent, own, ids.len() - 1);
            }
        }
        if let Some(r) = row.get::<_, Option<String>>(3)? {
            link(&mut parent, r, ids.len() - 1);
        }
    }

    // Reference-linked components with their date spans.
    let mut components: HashMap<usize, (i64, i64, Vec<i64>)> = HashMap::new();
    for i in 0..ids.len() {
        let root = find(&mut parent, i);
        let entry = components
            .entry(root)
            .or_insert((dates[i], dates[i], Vec::new()));
        entry.0 = entry.0.min(dates[i]);
        entry.1 = entry.1.max(dates[i]);
        entry.2.push(ids[i]);
    }
    let mut components: Vec<_> = components.into_values().collect();
    components.sort_by_key(|c| (c.0, c.1));

    // Merge components whose spans come within the window of each other.
    let mut groups: Vec<(i64, Vec<i64>)> = Vec::new();
    for (first, last, members) in components {
        match groups.last_mut() {
            Some((end, group)) if first <= end.saturating_add(SUBJECT_WINDOW_MS) => {
                *end = (*end).max(last);
                group.extend(members);
            }
            _ => groups.push((last, members)),
        }
    }
    // The group with the newest message keeps the original thread.
    groups.sort_by_key(|(end, _)| *end);
    Ok(groups.into_iter().map(|(_, members)| members).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::testutil, mime::parse_header_block};

    const DAY: i64 = 86_400_000;

    fn dated(conn: &Connection, thread: i64, message: i64, date: i64) {
        conn.execute(
            "UPDATE messages SET date = ?1 WHERE id = ?2",
            [date, message],
        )
        .unwrap();
        repo::threads::recompute(conn, thread).unwrap();
    }

    fn headers(raw: &str) -> ParsedHeaders {
        parse_header_block(raw.as_bytes()).unwrap()
    }

    #[test]
    fn subject_fallback_respects_fourteen_days_in_either_sync_order() {
        let conn = testutil::conn();
        testutil::seed_account(&conn);
        let (thread, message) =
            testutil::seed_message(&conn, "first@example.org", "Following up", false);
        let recent = 20_000 * DAY;
        dated(&conn, thread, message, recent);

        // The parent of a historical reply may not have synced yet.
        let reply =
            headers("Subject: Re: Following up\r\nReferences: <missing@example.org>\r\n\r\n");
        for (offset, should_join) in [
            (-14 * DAY, true),
            (14 * DAY, true),
            (-14 * DAY - 1, false),
            (14 * DAY + 1, false),
        ] {
            let resolved = resolve_thread(&conn, 1, &reply, recent + offset, None).unwrap();
            assert_eq!(
                resolved == thread,
                should_join,
                "reply offset in ms: {offset}"
            );
        }
    }

    /// Issue #131: a recent message creates a thread, then the backfill
    /// reaches an unrelated "Re:" with the same subject from years earlier.
    #[test]
    fn backfilled_old_reply_does_not_join_recent_thread_with_same_subject() {
        let conn = testutil::conn();
        testutil::seed_account(&conn);
        let (thread, message) =
            testutil::seed_message(&conn, "new@sender.example", "Following up", false);
        let recent = 20_000 * DAY;
        dated(&conn, thread, message, recent);

        let old = headers(
            "From: Old Contact <old@elsewhere.example>\r\nTo: me@test.dev\r\n\
             Subject: Re: Following up\r\nMessage-ID: <old-reply@elsewhere.example>\r\n\
             References: <old-original@elsewhere.example>\r\n\r\n",
        );
        let resolved = resolve_thread(&conn, 1, &old, recent - 4 * 365 * DAY, None).unwrap();
        assert_ne!(resolved, thread, "a reply from years earlier must not join");

        // A genuine reply a few days later still joins by subject.
        let reply = headers(
            "From: new@sender.example\r\nTo: me@test.dev\r\n\
             Subject: Re: Following up\r\nReferences: <not-synced@sender.example>\r\n\r\n",
        );
        assert_eq!(
            resolve_thread(&conn, 1, &reply, recent + 3 * DAY, None).unwrap(),
            thread
        );
    }

    #[test]
    fn subject_window_covers_the_whole_thread_span() {
        let conn = testutil::conn();
        testutil::seed_account(&conn);
        let (thread, first) = testutil::seed_message(&conn, "a@x.example", "Plans", false);
        let (other, second) = testutil::seed_message(&conn, "a@x.example", "Plans", false);
        let start = 20_000 * DAY;
        dated(&conn, thread, first, start);
        conn.execute(
            "UPDATE messages SET thread_id = ?1, date = ?2 WHERE id = ?3",
            params![thread, start + 60 * DAY, second],
        )
        .unwrap();
        repo::threads::recompute(&conn, thread).unwrap();
        repo::threads::recompute(&conn, other).unwrap();

        let reply = headers("From: a@x.example\r\nSubject: Re: Plans\r\n\r\n");
        // Inside the span, and within the window before its first message.
        for date in [start + 30 * DAY, start - 10 * DAY] {
            assert_eq!(
                resolve_thread(&conn, 1, &reply, date, None).unwrap(),
                thread
            );
        }
        let resolved = resolve_thread(&conn, 1, &reply, start - 15 * DAY, None).unwrap();
        assert_ne!(resolved, thread);
    }

    #[test]
    fn subject_fallback_needs_a_participant_in_common() {
        let conn = testutil::conn();
        testutil::seed_account(&conn);
        let (thread, message) =
            testutil::seed_message(&conn, "alice@a.example", "Following up", false);
        let recent = 20_000 * DAY;
        dated(&conn, thread, message, recent);
        conn.execute(
            "UPDATE messages SET to_json = '[{\"email\":\"me@test.dev\"}]' WHERE id = ?1",
            [message],
        )
        .unwrap();

        let stranger = headers(
            "From: carol@c.example\r\nTo: me@test.dev\r\nSubject: Re: Following up\r\n\r\n",
        );
        assert_ne!(
            resolve_thread(&conn, 1, &stranger, recent + DAY, None).unwrap(),
            thread,
            "sharing only the account's own address is not enough"
        );
        let mine = headers(
            "From: me@test.dev\r\nTo: Alice <alice@a.example>\r\nSubject: Re: Following up\r\n\r\n",
        );
        assert_eq!(
            resolve_thread(&conn, 1, &mine, recent + DAY, None).unwrap(),
            thread
        );
    }

    #[test]
    fn backfilled_parent_joins_the_thread_of_its_stored_replies() {
        let conn = testutil::conn();
        testutil::seed_account(&conn);
        let (thread, reply) = testutil::seed_message(&conn, "b@x.example", "Re: Lunch", false);
        conn.execute(
            "INSERT INTO message_refs (message_id, ref_message_id) VALUES (?1, 'root@x.example')",
            [reply],
        )
        .unwrap();
        // The original has no References and no "Re:"; it is found through
        // the reply that names it.
        let root = headers("Subject: Lunch\r\nMessage-ID: <root@x.example>\r\n\r\n");
        assert_eq!(
            resolve_thread(&conn, 1, &root, -400 * DAY, None).unwrap(),
            thread
        );
    }

    #[test]
    fn gmail_thread_id_wins_over_subject_and_references() {
        let conn = testutil::conn();
        testutil::seed_account(&conn);
        let (thread, message) = testutil::seed_message(&conn, "a@x.example", "Status", false);
        dated(&conn, thread, message, 1_000);
        conn.execute("UPDATE threads SET gm_thrid = '77' WHERE id = ?1", [thread])
            .unwrap();

        let reply = headers("From: a@x.example\r\nSubject: Re: Status\r\n\r\n");
        // Gmail says it is another conversation: no subject guess.
        let other = resolve_thread(&conn, 1, &reply, 2_000, Some("88")).unwrap();
        assert_ne!(other, thread);
        assert_eq!(
            repo::threads::gm_thrid(&conn, other).unwrap().as_deref(),
            Some("88")
        );
        // Gmail's id groups even without References or a subject match.
        let unrelated = headers("Subject: Something else\r\n\r\n");
        assert_eq!(
            resolve_thread(&conn, 1, &unrelated, 9_000_000_000, Some("77")).unwrap(),
            thread
        );
        // References into a thread without a Gmail id adopt it.
        let (legacy, root) = testutil::seed_message(&conn, "c@x.example", "Legacy", false);
        conn.execute(
            "UPDATE messages SET message_id = 'legacy@x.example' WHERE id = ?1",
            [root],
        )
        .unwrap();
        let follow = headers("Subject: Re: Legacy\r\nReferences: <legacy@x.example>\r\n\r\n");
        assert_eq!(
            resolve_thread(&conn, 1, &follow, 2_000, Some("99")).unwrap(),
            legacy
        );
        assert_eq!(
            repo::threads::gm_thrid(&conn, legacy).unwrap().as_deref(),
            Some("99")
        );
    }

    fn add(conn: &Connection, thread: i64, mid: &str, refs: &[&str], date: i64) -> i64 {
        conn.execute(
            "INSERT INTO messages (thread_id, account_id, folder_id, message_id, subject, date)
             VALUES (?1, 1, 1, ?2, 'Re: Following up', ?3)",
            params![thread, mid, date],
        )
        .unwrap();
        let id = conn.last_insert_rowid();
        for r in refs {
            conn.execute(
                "INSERT INTO message_refs (message_id, ref_message_id) VALUES (?1, ?2)",
                params![id, r],
            )
            .unwrap();
        }
        id
    }

    fn thread_of(conn: &Connection, message: i64) -> i64 {
        conn.query_row(
            "SELECT thread_id FROM messages WHERE id = ?1",
            [message],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn repair_splits_subject_merges_and_keeps_linked_messages_together() {
        let conn = testutil::conn();
        testutil::seed_account(&conn);
        let (thread, newest) =
            testutil::seed_message(&conn, "new@sender.example", "Following up", false);
        let now = 20_000 * DAY;
        dated(&conn, thread, newest, now);
        conn.execute(
            "INSERT INTO snoozes (thread_id, account_id, wake_at) VALUES (?1, 1, 1)",
            [thread],
        )
        .unwrap();
        // A conversation from years ago, linked by References.
        let a1 = add(&conn, thread, "a1@old", &["a0@old"], now - 1_500 * DAY);
        let a2 = add(
            &conn,
            thread,
            "a2@old",
            &["a0@old", "a1@old"],
            now - 1_490 * DAY,
        );
        // Another one, its two messages linked only through a shared parent.
        let b1 = add(&conn, thread, "b1@old", &["b0@old"], now - 700 * DAY);
        let b2 = add(&conn, thread, "b2@old", &["b0@old"], now - 600 * DAY);
        // A reply without References a week after the newest message: a
        // legitimate subject join that must stay.
        let near = add(&conn, thread, "near@new", &[], now + 7 * DAY);
        repo::threads::recompute(&conn, thread).unwrap();
        let before: i64 = conn
            .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
            .unwrap();

        assert_eq!(split_subject_merges(&conn).unwrap(), 2);

        assert_eq!(thread_of(&conn, newest), thread);
        assert_eq!(thread_of(&conn, near), thread);
        assert_eq!(thread_of(&conn, a1), thread_of(&conn, a2));
        assert_eq!(thread_of(&conn, b1), thread_of(&conn, b2));
        assert_ne!(thread_of(&conn, a1), thread);
        assert_ne!(thread_of(&conn, b1), thread);
        assert_ne!(thread_of(&conn, a1), thread_of(&conn, b1));
        let after: i64 = conn
            .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(before, after, "no mail is deleted");
        let (count, last, snoozed): (i64, i64, i64) = conn
            .query_row(
                "SELECT message_count, last_message_at,
                        (SELECT COUNT(*) FROM snoozes WHERE thread_id = t.id)
                 FROM threads t WHERE id = ?1",
                [thread],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((count, last, snoozed), (2, now + 7 * DAY, 1));
        let old = thread_of(&conn, b1);
        let (count, last, subject): (i64, i64, String) = conn
            .query_row(
                "SELECT message_count, last_message_at, subject_norm FROM threads WHERE id = ?1",
                [old],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            (count, last, subject.as_str()),
            (2, now - 600 * DAY, "following up")
        );

        // Running it again finds nothing more to split.
        assert_eq!(split_subject_merges(&conn).unwrap(), 0);
    }

    #[test]
    fn repair_leaves_threads_with_queued_actions_alone() {
        let conn = testutil::conn();
        testutil::seed_account(&conn);
        let (thread, newest) = testutil::seed_message(&conn, "n@x.example", "Hello", false);
        dated(&conn, thread, newest, 20_000 * DAY);
        let old = add(&conn, thread, "old@x", &[], 10_000 * DAY);
        conn.execute(
            "INSERT INTO pending_actions (account_id, kind, thread_id, created_at)
             VALUES (1, 'archive', ?1, 0)",
            [thread],
        )
        .unwrap();
        assert_eq!(split_subject_merges(&conn).unwrap(), 0);
        assert_eq!(thread_of(&conn, old), thread);
    }
}
