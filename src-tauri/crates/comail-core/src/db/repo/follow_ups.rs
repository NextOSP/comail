//! "Remind me if no reply" (#188): a reminder on a sent message that brings
//! its thread back to the inbox when nobody has answered by `remind_at`.

use crate::error::Result;
use rusqlite::{Connection, OptionalExtension, params};

/// A reply in the message's thread: mail from someone else, dated after it.
const ANSWERED: &str = "EXISTS (
    SELECT 1 FROM messages fm JOIN visible_messages r ON r.thread_id = fm.thread_id
    WHERE fm.id = f.message_id AND r.is_outgoing = 0 AND r.is_draft = 0 AND r.date > fm.date)";

/// Set (or move) the reminder on a message being sent.
pub fn set(conn: &Connection, message_id: i64, remind_at: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO follow_ups (message_id, account_id, remind_at)
         SELECT id, account_id, ?2 FROM messages WHERE id = ?1
         ON CONFLICT(message_id) DO UPDATE SET remind_at = excluded.remind_at, fired_at = NULL",
        params![message_id, remind_at],
    )?;
    Ok(())
}

/// Drop every reminder in a thread (archived, trashed, cancelled).
pub fn clear_thread(conn: &Connection, thread_id: i64) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM follow_ups WHERE message_id IN (SELECT id FROM messages WHERE thread_id = ?1)",
        params![thread_id],
    )?)
}

/// Drop the reminders in a thread that already came due: archiving says the
/// user dealt with it. One still waiting stays, so Send & Done keeps it.
pub fn clear_fired_in_thread(conn: &Connection, thread_id: i64) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM follow_ups WHERE fired_at IS NOT NULL
           AND message_id IN (SELECT id FROM messages WHERE thread_id = ?1)",
        params![thread_id],
    )?)
}

/// Drop reminders whose thread got a reply. Returns the threads that had a
/// fired one, so their lists refresh.
pub fn clear_answered(conn: &Connection) -> Result<Vec<i64>> {
    let sql = format!(
        "SELECT f.message_id, m.thread_id, f.fired_at IS NOT NULL
         FROM follow_ups f JOIN messages m ON m.id = f.message_id WHERE {ANSWERED}"
    );
    let rows = conn
        .prepare(&sql)?
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, bool>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut fired = Vec::new();
    for (message_id, thread_id, was_fired) in rows {
        conn.execute(
            "DELETE FROM follow_ups WHERE message_id = ?1",
            params![message_id],
        )?;
        if let (true, Some(tid)) = (was_fired, thread_id) {
            fired.push(tid);
        }
    }
    Ok(fired)
}

/// Fire the reminders that came due on mail that has actually gone out (a
/// send-later message still waiting waits with it). Returns their threads.
pub fn fire_due(conn: &Connection, now: i64) -> Result<Vec<i64>> {
    let rows = conn
        .prepare(
            "SELECT f.message_id, m.thread_id FROM follow_ups f JOIN messages m ON m.id = f.message_id
             WHERE f.fired_at IS NULL AND f.remind_at <= ?1 AND m.is_draft = 0",
        )?
        .query_map(params![now], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut threads = Vec::new();
    for (message_id, thread_id) in rows {
        conn.execute(
            "UPDATE follow_ups SET fired_at = ?2 WHERE message_id = ?1",
            params![message_id, now],
        )?;
        threads.extend(thread_id);
    }
    Ok(threads)
}

/// The reminder waiting on a thread, if any: (remind_at, fired).
pub fn for_thread(conn: &Connection, thread_id: i64) -> Result<Option<(i64, bool)>> {
    Ok(conn
        .query_row(
            "SELECT f.remind_at, f.fired_at IS NOT NULL FROM follow_ups f
             JOIN messages m ON m.id = f.message_id WHERE m.thread_id = ?1
             ORDER BY f.remind_at LIMIT 1",
            params![thread_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testutil;

    fn sent(c: &Connection, thread: i64, date: i64, draft: bool) -> i64 {
        c.execute(
            "INSERT INTO messages (thread_id, account_id, folder_id, uid, message_id, subject,
             from_addr, date, is_read, is_automated, is_draft, is_outgoing)
             VALUES (?1, 1, NULL, NULL, 'out-' || ?2, 's', 'me@test.dev', ?2, 1, 0, ?3, 1)",
            params![thread, date, draft as i64],
        )
        .unwrap();
        c.last_insert_rowid()
    }

    #[test]
    fn fires_when_due_and_drops_on_a_reply() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let (thread, first) = testutil::seed_message(&c, "bob@test.dev", "Hi", false);
        let mine = sent(&c, thread, 2_000, false);
        set(&c, mine, 10_000).unwrap();

        assert!(fire_due(&c, 9_999).unwrap().is_empty());
        assert_eq!(for_thread(&c, thread).unwrap(), Some((10_000, false)));
        assert_eq!(fire_due(&c, 10_000).unwrap(), vec![thread]);
        assert_eq!(for_thread(&c, thread).unwrap(), Some((10_000, true)));
        // Bob's earlier mail is not a reply to it.
        assert!(clear_answered(&c).unwrap().is_empty());
        c.execute(
            "UPDATE messages SET date = 3000 WHERE id = ?1",
            params![first],
        )
        .unwrap();
        assert_eq!(clear_answered(&c).unwrap(), vec![thread]);
        assert_eq!(for_thread(&c, thread).unwrap(), None);
    }

    #[test]
    fn waits_for_a_scheduled_send_and_clears_with_the_thread() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let (thread, _) = testutil::seed_message(&c, "bob@test.dev", "Hi", false);
        let draft = sent(&c, thread, 2_000, true);
        set(&c, draft, 5_000).unwrap();
        assert!(fire_due(&c, 6_000).unwrap().is_empty(), "not sent yet");
        c.execute(
            "UPDATE messages SET is_draft = 0 WHERE id = ?1",
            params![draft],
        )
        .unwrap();
        assert_eq!(fire_due(&c, 6_000).unwrap(), vec![thread]);
        assert_eq!(clear_thread(&c, thread).unwrap(), 1);
        assert_eq!(for_thread(&c, thread).unwrap(), None);
    }
}
