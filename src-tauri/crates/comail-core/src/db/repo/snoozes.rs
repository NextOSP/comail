use crate::error::Result;
use rusqlite::{Connection, OptionalExtension, params};

/// "Set aside" (#212) is a snooze with no time to come back: the thread
/// leaves the inbox for the tray under it until moved back. Stored as a
/// wake time far in the future (year 3000) so every snooze rule still holds.
pub const ASIDE_AT: i64 = 32_503_680_000_000;

pub fn set(
    conn: &Connection,
    thread_id: i64,
    account_id: i64,
    wake_at: i64,
    orig_folder_id: Option<i64>,
) -> Result<()> {
    conn.execute(
        "INSERT INTO snoozes (thread_id, account_id, wake_at, orig_folder_id)
         VALUES (?1,?2,?3,?4)
         ON CONFLICT(thread_id) DO UPDATE SET wake_at = excluded.wake_at",
        params![thread_id, account_id, wake_at, orig_folder_id],
    )?;
    Ok(())
}

pub fn clear(conn: &Connection, thread_id: i64) -> Result<()> {
    conn.execute(
        "DELETE FROM snoozes WHERE thread_id = ?1",
        params![thread_id],
    )?;
    Ok(())
}

/// Remove only a still-due snooze and record its unread intent in the same transaction.
pub fn wake(tx: &rusqlite::Transaction<'_>, thread_id: i64, now: i64) -> Result<bool> {
    let account_id = tx
        .query_row(
            "DELETE FROM snoozes WHERE thread_id = ?1 AND wake_at <= ?2 RETURNING account_id",
            params![thread_id, now],
            |row| row.get::<_, i64>(0),
        )
        .optional()?;
    let Some(account_id) = account_id else {
        return Ok(false);
    };
    let latest = tx.query_row(
        "SELECT id FROM visible_messages WHERE thread_id = ?1 AND account_id = ?2 AND is_draft = 0
          ORDER BY date DESC, id DESC LIMIT 1",
        params![thread_id, account_id], |row| row.get::<_, i64>(0),
    ).optional()?;
    if let Some(id) = latest {
        super::messages::set_read(tx, id, false)?;
        super::actions::enqueue(
            tx,
            account_id,
            "mark_unread",
            Some(id),
            Some(thread_id),
            &crate::action_identity_payload(tx, id)?,
            None,
        )?;
    }
    super::threads::recompute(tx, thread_id)?;
    Ok(true)
}

/// Threads whose wake time has passed.
pub fn woken(conn: &Connection, now_ms: i64) -> Result<Vec<i64>> {
    let mut stmt = conn.prepare("SELECT thread_id FROM snoozes WHERE wake_at <= ?1")?;
    let rows = stmt
        .query_map(params![now_ms], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn next_wake_at(conn: &Connection) -> Result<Option<i64>> {
    Ok(conn
        .query_row("SELECT MIN(wake_at) FROM snoozes", [], |r| {
            r.get::<_, Option<i64>>(0)
        })
        .optional()?
        .flatten())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testutil;

    #[test]
    fn wake_queues_one_remote_unread_and_honors_rescheduling() {
        let mut c = testutil::conn();
        testutil::seed_account(&c);
        let (thread, message) = testutil::seed_message(&c, "a@b.c", "wake", false);
        super::super::messages::set_read(&c, message, true).unwrap();
        set(&c, thread, 1, 10, None).unwrap();
        set(&c, thread, 1, 20, None).unwrap();
        let tx = c.transaction().unwrap();
        assert!(!wake(&tx, thread, 10).unwrap());
        assert!(wake(&tx, thread, 20).unwrap());
        // An interrupted commit must restore both the snooze and read state.
        tx.rollback().unwrap();
        assert_eq!(woken(&c, 20).unwrap(), vec![thread]);
        assert!(
            super::super::messages::get_row(&c, message)
                .unwrap()
                .unwrap()
                .is_read
        );
        let tx = c.transaction().unwrap();
        assert!(wake(&tx, thread, 20).unwrap());
        assert!(!wake(&tx, thread, 20).unwrap());
        tx.commit().unwrap();
        let due = super::super::actions::due(&c, 1, i64::MAX, 5).unwrap();
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].kind, "mark_unread");
        assert_eq!(due[0].message_id, Some(message));
        assert_eq!(due[0].payload["folderId"], 1);
        assert!(
            !super::super::messages::get_row(&c, message)
                .unwrap()
                .unwrap()
                .is_read
        );
    }

    #[test]
    fn set_wake_clear_lifecycle() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let (t1, _) = testutil::seed_message(&c, "a@b.c", "one", false);
        let (t2, _) = testutil::seed_message(&c, "d@e.f", "two", false);

        set(&c, t1, 1, 1_000, Some(1)).unwrap();
        set(&c, t2, 1, 5_000, None).unwrap();
        // upsert moves the wake time instead of duplicating
        set(&c, t2, 1, 6_000, None).unwrap();

        assert_eq!(next_wake_at(&c).unwrap(), Some(1_000));
        assert_eq!(woken(&c, 1_500).unwrap(), vec![t1]);
        assert_eq!(woken(&c, 10_000).unwrap().len(), 2);
        assert!(woken(&c, 500).unwrap().is_empty());

        clear(&c, t1).unwrap();
        assert_eq!(next_wake_at(&c).unwrap(), Some(6_000));
    }
}
