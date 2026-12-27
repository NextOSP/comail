//! One mailbox on a server, with copies on the person's devices.
//!
//! `comail-protocol` says what travels and fixes the rules. This module keeps
//! the records on both sides; `comail-api` runs the commands, since it knows
//! them.
//!
//! Both sides rest on the same trick. While a command runs for an op, every
//! write job on the database is marked with the op's id, and triggers note the
//! rows it changes in the job's own transaction. So whether an op took effect
//! is never in doubt, wherever the process stops:
//! - the server knows a repeated op was already applied ([`feed`]);
//! - a copy knows a local change has to be handed over ([`copy`]).
//!
//! A copy also sets aside the server's version of each row before an op first
//! changes it. Pulls update that version instead of the row, and once the op is
//! answered the row becomes the server's version again. A copy with nothing
//! left to hand over is therefore equal to the server, whatever happened on the
//! way.

pub mod copy;
pub mod feed;
pub mod schema;

use crate::error::Result;
use comail_protocol::ops::{IdKind, LocalId};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use std::future::Future;

tokio::task_local! {
    static OP: String;
}

/// Run `work` so that all it writes counts as the effect of op `id`. Work it
/// hands to other tasks does not.
pub async fn as_op<T>(id: String, work: impl Future<Output = T>) -> T {
    OP.scope(id, work).await
}

pub(crate) fn current_op() -> Option<String> {
    OP.try_with(Clone::clone).ok()
}

/// Run a write job for an op. The mark is a row because triggers can only read
/// the database. No other job runs meanwhile: there is one writer.
pub(crate) fn marked<T>(
    conn: &mut Connection,
    op: &str,
    job: impl FnOnce(&mut Connection) -> Result<T>,
) -> Result<T> {
    conn.execute("UPDATE sync_state SET op = ?1", [op])?;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(conn)));
    if !conn.is_autocommit() {
        let _ = conn.execute_batch("ROLLBACK");
    }
    conn.execute("UPDATE sync_state SET op = NULL", [])?;
    result.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

pub fn kind_text(kind: IdKind) -> &'static str {
    match kind {
        IdKind::Draft => "draft",
        IdKind::Thread => "thread",
        IdKind::Action => "action",
        IdKind::Event => "event",
    }
}

/// The rows an op made, by the kinds other ops can name, oldest first.
pub fn created(conn: &Connection, op: &str) -> Result<Vec<LocalId>> {
    let mut stmt = conn.prepare(
        "SELECT tbl, json_extract(k, '$[0]') FROM sync_touched
         WHERE op = ?1 AND inserted = 1
           AND tbl IN ('messages', 'threads', 'pending_actions', 'calendar_events')
         ORDER BY n",
    )?;
    let rows = stmt
        .query_map([op], |r| {
            Ok(LocalId {
                kind: match r.get_ref(0)?.as_str()? {
                    "messages" => IdKind::Draft,
                    "threads" => IdKind::Thread,
                    "pending_actions" => IdKind::Action,
                    _ => IdKind::Event,
                },
                id: r.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

/// What a device's local id became.
pub fn resolve_id(
    conn: &Connection,
    device: &str,
    kind: IdKind,
    local: i64,
) -> Result<Option<i64>> {
    Ok(conn
        .prepare_cached("SELECT id FROM sync_ids WHERE device = ?1 AND kind = ?2 AND local = ?3")?
        .query_row(params![device, kind_text(kind), local], |r| r.get(0))
        .optional()?)
}

pub fn remember_id(
    conn: &Connection,
    device: &str,
    kind: IdKind,
    local: i64,
    id: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO sync_ids (device, kind, local, id) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT DO UPDATE SET id = excluded.id",
        params![device, kind_text(kind), local, id],
    )?;
    Ok(())
}

/// Pass every id in a command's arguments that names something an op can make
/// through `f`. The commands take them at the top or inside `args`.
pub fn map_ids(args: &mut Value, f: &mut impl FnMut(IdKind, i64) -> Result<i64>) -> Result<()> {
    let Some(fields) = args.as_object_mut() else {
        return Ok(());
    };
    for (name, value) in fields {
        let kind = match name.as_str() {
            "draftId" | "messageId" | "inReplyToMessageId" => IdKind::Draft,
            "threadId" | "threadIds" => IdKind::Thread,
            "actionId" | "actionIds" => IdKind::Action,
            "eventId" => IdKind::Event,
            "args" => {
                map_ids(value, f)?;
                continue;
            }
            _ => continue,
        };
        match value {
            Value::Array(ids) => {
                for id in ids {
                    if let Some(n) = id.as_i64() {
                        *id = f(kind, n)?.into();
                    }
                }
            }
            id => {
                if let Some(n) = id.as_i64() {
                    *id = f(kind, n)?.into();
                }
            }
        }
    }
    Ok(())
}

/// The arguments of a command that takes a single `args` object.
pub fn inner(args: &Value) -> &Value {
    args.get("args").unwrap_or(args)
}
