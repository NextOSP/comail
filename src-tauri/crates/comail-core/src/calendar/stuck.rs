//! Changes to events and meetings that don't reach Zoom or a calendar provider.
//! They are repeated until the provider takes them; when that takes long, the
//! person sees them here. The list is shared with a server's devices.

use crate::db::Db;
use crate::error::{CoreError, Result};
use crate::events::{CoreEvent, EventBus};
use crate::models::now_ms;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

/// Failures before the person hears of it. A provider's bad minute isn't news.
pub(crate) const TELL_AFTER: i64 = 4;

/// The columns of `stuck_changes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StuckChange {
    pub id: String,
    /// "zoom" or "calendar"
    pub service: String,
    /// "update" or "delete"
    pub change: String,
    pub title: Option<String>,
    pub error: String,
    pub since: i64,
}

/// True when the person doesn't know yet.
pub(crate) fn tell(conn: &Connection, c: &StuckChange) -> Result<bool> {
    let known: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM stuck_changes WHERE id = ?1 AND change = ?2)",
        [&c.id, &c.change],
        |r| r.get(0),
    )?;
    // Written only when something is new: each write goes to every device.
    conn.execute(
        "INSERT INTO stuck_changes (id, service, change, title, error, since)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (id) DO UPDATE SET change = excluded.change, title = excluded.title,
             error = excluded.error
         WHERE change <> excluded.change OR title IS NOT excluded.title OR error <> excluded.error",
        params![c.id, c.service, c.change, c.title, c.error, c.since],
    )?;
    Ok(!known)
}

/// True when there was something to clear.
pub(crate) fn clear(conn: &Connection, id: &str) -> Result<bool> {
    Ok(conn.execute("DELETE FROM stuck_changes WHERE id = ?1", [id])? > 0)
}

pub fn list(conn: &Connection) -> Result<Vec<StuckChange>> {
    let mut stmt = conn.prepare(
        "SELECT id, service, change, title, error, since FROM stuck_changes s
         -- A calendar that was disconnected takes its events along.
         WHERE service <> 'calendar' OR EXISTS
             (SELECT 1 FROM calendar_events e
              WHERE 'event:' || e.ical_uid = s.id AND (e.dirty = 1 OR e.deleted = 1))
         ORDER BY since, id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(StuckChange {
            id: r.get(0)?,
            service: r.get(1)?,
            change: r.get(2)?,
            title: r.get(3)?,
            error: r.get(4)?,
            since: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// A calendar provider didn't take an event's change.
pub(crate) async fn push_failed(
    db: &Db,
    bus: &EventBus,
    row: &crate::db::repo::calendar::SyncRow,
    error: &CoreError,
) -> Result<()> {
    if matches!(error, CoreError::Offline) {
        return Ok(());
    }
    let id = row.event.id;
    let change = StuckChange {
        id: format!("event:{}", row.ical_uid),
        service: "calendar".into(),
        change: if row.deleted { "delete" } else { "update" }.into(),
        title: row.event.summary.clone(),
        error: error.to_string(),
        since: now_ms(),
    };
    let news = db
        .write(move |conn| {
            conn.execute(
                "UPDATE calendar_events SET push_tries = push_tries + 1 WHERE id = ?1",
                [id],
            )?;
            let tries: i64 = conn.query_row(
                "SELECT COALESCE((SELECT push_tries FROM calendar_events WHERE id = ?1), 0)",
                [id],
                |r| r.get(0),
            )?;
            Ok((tries >= TELL_AFTER && tell(conn, &change)?).then_some(change))
        })
        .await?;
    if let Some(change) = news {
        bus.emit(CoreEvent::ChangeStuck(Some(change)));
    }
    Ok(())
}

/// It took the change.
pub(crate) async fn push_worked(
    db: &Db,
    bus: &EventBus,
    row: &crate::db::repo::calendar::SyncRow,
) -> Result<()> {
    let (id, key) = (row.event.id, format!("event:{}", row.ical_uid));
    let cleared = db
        .write(move |conn| {
            conn.execute(
                "UPDATE calendar_events SET push_tries = 0 WHERE id = ?1 AND push_tries > 0",
                [id],
            )?;
            clear(conn, &key)
        })
        .await?;
    if cleared {
        bus.emit(CoreEvent::ChangeStuck(None));
    }
    Ok(())
}
