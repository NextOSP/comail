//! Changes that reach guests through a calendar provider. The provider tells
//! them by itself, so they don't pass the mail queue, and a server that starts
//! again from an older copy must not repeat them blindly:
//!
//! - the host's [`SendFence`] makes "this is about to be asked" durable first;
//! - an event is named before it is sent, by the op that made it, so asking
//!   again names the same event;
//! - after an unanswered request the provider is asked what it has.
//!
//! Only a server does this. Elsewhere the calls here do nothing.

use crate::db::Db;
use crate::error::Result;
use crate::queue::SendFence;
use rusqlite::{Connection, OptionalExtension};
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct Guard {
    pub fence: Option<Arc<dyn SendFence>>,
}

tokio::task_local! {
    static GUARD: Guard;
}

pub(crate) async fn guarded<T>(guard: Option<Guard>, work: impl Future<Output = T>) -> T {
    match guard {
        Some(guard) => GUARD.scope(guard, work).await,
        None => work.await,
    }
}

fn guard() -> Option<Guard> {
    GUARD.try_with(Clone::clone).ok()
}

/// Call it right before the request. True: an earlier request for this event
/// had no answer, so the provider may have it.
pub(crate) async fn before_change(db: &Db, event_id: i64, sequence: i64) -> Result<bool> {
    let Some(guard) = guard() else {
        return Ok(false);
    };
    let (asked, safe) = db
        .write(move |conn| {
            let state: Option<(bool, Option<i64>)> = conn
                .query_row(
                    "SELECT push_asked, push_safe FROM calendar_events WHERE id = ?1",
                    [event_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            conn.execute(
                "UPDATE calendar_events SET push_asked = 1 WHERE id = ?1 AND push_asked = 0",
                [event_id],
            )?;
            let (asked, safe) = state.unwrap_or_default();
            Ok((asked, asked && safe == Some(sequence)))
        })
        .await?;
    // A change that keeps failing doesn't cost a backup each time.
    if let Some(fence) = guard.fence.filter(|_| !safe) {
        fence.before_outside_change().await?;
        db.write(move |conn| {
            conn.execute(
                "UPDATE calendar_events SET push_safe = ?2 WHERE id = ?1",
                [event_id, sequence],
            )?;
            Ok(())
        })
        .await?;
    }
    Ok(asked)
}

/// Whether a request for this event is unanswered.
pub(crate) async fn unanswered(db: &Db, event_id: i64) -> Result<bool> {
    if guard().is_none() {
        return Ok(false);
    }
    db.read(move |conn| {
        Ok(conn
            .query_row(
                "SELECT push_asked FROM calendar_events WHERE id = ?1",
                [event_id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(false))
    })
    .await
}

/// The provider answered, and the answer is stored.
pub(crate) async fn answered(db: &Db, event_id: i64) -> Result<()> {
    if guard().is_none() {
        return Ok(());
    }
    db.write(move |conn| {
        conn.execute(
            "UPDATE calendar_events SET push_asked = 0, push_safe = NULL
             WHERE id = ?1 AND push_asked = 1",
            [event_id],
        )?;
        Ok(())
    })
    .await
}

/// The database comes from a backup: the provider may have every change that
/// still waits here.
pub(crate) fn doubt_all(conn: &Connection) -> Result<usize> {
    conn.execute("UPDATE zoom_changes SET fenced = 0, next_at = 0", [])?;
    Ok(conn.execute(
        "UPDATE calendar_events SET push_asked = 1, push_safe = NULL
         WHERE dirty = 1 OR deleted = 1",
        [],
    )?)
}

/// The name of an event made now. A repeated op gives the same one.
pub(crate) fn new_uid() -> String {
    match crate::replication::current_op()
        .filter(|op| op.len() <= 64 && op.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
    {
        Some(op) => format!("{op}@comail"),
        None => format!(
            "{}-{}@comail",
            crate::models::now_ms(),
            crate::mime::rand_token()
        ),
    }
}
