//! A copy's side: the outbox, pulled pages, and rows with changes the server
//! hasn't answered yet.

use super::schema::{self, Role, TABLES, Table, find, json_object, list};
use super::{created, kind_text, map_ids, remember_id, resolve_id};
use crate::db::repo;
use crate::error::{CoreError, Result};
use comail_protocol::ops::{IdKind, Op, OpResult};
use comail_protocol::sync::{Change, SETTINGS, SyncPage};
use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension, Transaction, params, params_from_iter};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

/// Where a pull goes on. Both `None` for a pull from the start.
pub fn position(conn: &Connection) -> Result<(Option<String>, Option<i64>)> {
    Ok(
        conn.query_row("SELECT epoch, NULLIF(seq, 0) FROM sync_state", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?,
    )
}

/// This copy's name: see [`comail_protocol::ops::OpsRequest::replica`].
pub fn replica_id(conn: &Connection) -> Result<String> {
    Ok(conn.query_row("SELECT replica FROM sync_state", [], |r| r.get(0))?)
}

/// Whether `id` is this copy's server. A new copy takes the first one it meets.
pub fn is_server(conn: &Connection, id: &str) -> Result<bool> {
    conn.execute(
        "UPDATE sync_state SET server = ?1 WHERE server IS NULL",
        [id],
    )?;
    Ok(conn.query_row("SELECT server = ?1 FROM sync_state", [id], |r| r.get(0))?)
}

// ---------- the outbox ----------

/// Record an op before its local change is made. It counts only if the change
/// happens: see [`settle`].
pub fn begin(conn: &Connection, op: &Op) -> Result<()> {
    conn.execute(
        "INSERT INTO sync_outbox (id, command, args, at, base) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![op.id, op.command, op.args.to_string(), op.at, op.base],
    )?;
    Ok(())
}

/// The local change is done: queue the op, or forget it when it changed
/// nothing.
pub fn settle(conn: &mut Connection, id: &str) -> Result<()> {
    let tx = conn.transaction()?;
    let touched: bool = tx
        .query_row("SELECT touched FROM sync_outbox WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .optional()?
        .unwrap_or(false);
    if touched {
        let command: String =
            tx.query_row("SELECT command FROM sync_outbox WHERE id = ?1", [id], |r| {
                r.get(0)
            })?;
        let mut creates = created(&tx, id)?;
        // Other commands may queue a different number of actions on the server,
        // so their actions are named by op: see `UndoArgs`.
        creates.retain(|c| c.kind != IdKind::Action || command == "queue_send");
        let creates = serde_json::to_string(&creates)?;
        tx.execute(
            "UPDATE sync_outbox SET state = 'queued', creates = ?2 WHERE id = ?1 AND state = 'local'",
            params![id, creates],
        )?;
        withdraw_cancelled_sends(&tx, id)?;
    } else {
        tx.execute("DELETE FROM sync_outbox WHERE id = ?1", [id])?;
    }
    tx.commit()?;
    Ok(())
}

/// A send that was cancelled before the server heard of it is taken out of the
/// outbox. Handing over "send" and then "cancel" would let the message go in
/// between when its time has passed.
fn withdraw_cancelled_sends(tx: &Transaction<'_>, by: &str) -> Result<()> {
    let sends: Vec<String> = tx
        .prepare(
            "SELECT o.id FROM sync_outbox o
             JOIN sync_touched t ON t.op = o.id AND t.tbl = 'pending_actions' AND t.inserted = 1
             JOIN pending_actions a ON a.id = json_extract(t.k, '$[0]')
             WHERE o.command = 'queue_send' AND o.state = 'queued'
               AND a.kind = 'send' AND a.state = 'cancelled'",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for send in &sends {
        tx.execute("DELETE FROM sync_outbox WHERE id = ?1", [send])?;
    }
    if sends.is_empty() {
        return Ok(());
    }
    // A plain cancel has nothing left to say. Its rows, and the send's, go back
    // to the server's version once no other op holds them.
    tx.execute(
        "DELETE FROM sync_outbox WHERE id = ?1
           AND (command = 'cancel_send'
                OR (command = 'undo_last' AND json_array_length(args, '$.ops') = 1
                    AND json_extract(args, '$.ops[0]') IN (SELECT value FROM json_each(?2))))",
        params![by, serde_json::to_string(&sends)?],
    )?;
    let gone: Vec<String> = tx
        .prepare(
            "SELECT DISTINCT op FROM sync_touched
             WHERE op NOT IN (SELECT id FROM sync_outbox)",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for op in gone {
        release(tx, &op)?;
    }
    Ok(())
}

/// After a start: ops whose local change was made before the process stopped are
/// queued, the others are forgotten.
pub fn recover(conn: &mut Connection) -> Result<()> {
    let open: Vec<String> = conn
        .prepare("SELECT id FROM sync_outbox WHERE state = 'local' ORDER BY n")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in open {
        settle(conn, &id)?;
    }
    Ok(())
}

/// The next ops to hand over, marked as possibly known to the server.
pub fn take(conn: &mut Connection, limit: usize) -> Result<Vec<Op>> {
    let tx = conn.transaction()?;
    let ops: Vec<Op> = {
        let mut stmt = tx.prepare(
            "SELECT id, command, args, at, creates, base FROM sync_outbox
             WHERE state IN ('queued', 'sent') ORDER BY n LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        })?;
        rows.map(|row| {
            let (id, command, args, at, creates, base) = row?;
            Ok(Op {
                id,
                command,
                args: serde_json::from_str(&args)?,
                at,
                creates: serde_json::from_str(&creates)?,
                base,
            })
        })
        .collect::<Result<_>>()?
    };
    for op in &ops {
        tx.execute(
            "UPDATE sync_outbox SET state = 'sent' WHERE id = ?1",
            [&op.id],
        )?;
    }
    tx.commit()?;
    Ok(ops)
}

/// How many changes the server hasn't confirmed.
pub fn waiting(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM sync_outbox WHERE state IN ('local', 'queued', 'sent')",
        [],
        |r| r.get(0),
    )?)
}

/// Take in the answer to an op, given by a server at `epoch`.
pub fn answered(conn: &mut Connection, result: &OpResult, epoch: &str) -> Result<()> {
    let known: Option<String> = conn.query_row("SELECT epoch FROM sync_state", [], |r| r.get(0))?;
    if known.is_some_and(|k| k != epoch) {
        // The answer's number means nothing to this copy until it has started
        // over too.
        reset(conn)?;
    }
    with_keys_off(conn, |tx| {
        let changed = tx.execute(
            "UPDATE sync_outbox SET state = 'answered', seq = ?2
             WHERE id = ?1 AND state IN ('queued', 'sent')",
            params![result.id, result.seq],
        )?;
        if changed == 0 {
            return Ok(());
        }
        for new in &result.ids {
            rename(tx, new.kind, new.local, new.id)?;
            remember_id(tx, "", new.kind, new.local, new.id)?;
        }
        if let Some(conflict) = &result.conflict {
            // Later edits belong to the copy, here as on the server.
            redirect_draft(tx, conflict.draft_id, conflict.copy_id)?;
        }
        release_reached(tx)
    })
}

/// Point unanswered ops on one draft at another.
fn redirect_draft(tx: &Transaction<'_>, from: i64, to: i64) -> Result<()> {
    let waiting: Vec<(i64, String)> = tx
        .prepare("SELECT n, args FROM sync_outbox WHERE state IN ('local', 'queued', 'sent')")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (n, text) in waiting {
        let mut args: Value = serde_json::from_str(&text)?;
        let mut changed = false;
        map_ids(&mut args, &mut |kind, id| {
            let named = match id {
                id if id < 0 => resolve_id(tx, "", kind, id)?.unwrap_or(id),
                id => id,
            };
            if kind == IdKind::Draft && named == from {
                changed = true;
                return Ok(to);
            }
            Ok(id)
        })?;
        if changed {
            tx.execute(
                "UPDATE sync_outbox SET args = ?2 WHERE n = ?1",
                params![n, args.to_string()],
            )?;
        }
    }
    Ok(())
}

/// Forget kept ops that are backed up, or all of them when the server makes no
/// promise about backups.
pub fn drop_backed_up(conn: &Connection, backed_up: Option<i64>) -> Result<()> {
    conn.execute(
        "DELETE FROM sync_outbox WHERE state = 'kept' AND seq <= ?1",
        [backed_up.unwrap_or(i64::MAX)],
    )?;
    Ok(())
}

/// The server can't continue from here: pull from the start, and hand over
/// every op it may have lost.
pub fn reset(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute(
        "UPDATE sync_state SET epoch = NULL, seq = 0, full_pull = 1",
        [],
    )?;
    tx.execute("DELETE FROM sync_seen", [])?;
    tx.execute(
        "UPDATE sync_outbox SET state = 'queued', seq = NULL WHERE state IN ('answered', 'kept')",
        [],
    )?;
    tx.commit()?;
    Ok(())
}

// ---------- pulled rows ----------

/// Rows arrive in the order they changed, which may be before their parents,
/// so foreign keys are off. The pragma works only outside a transaction.
fn with_keys_off<T>(
    conn: &mut Connection,
    work: impl FnOnce(&Transaction<'_>) -> Result<T>,
) -> Result<T> {
    conn.pragma_update(None, "foreign_keys", "OFF")?;
    let result = (|| {
        let tx = conn.transaction()?;
        let value = work(&tx)?;
        tx.commit()?;
        Ok(value)
    })();
    conn.pragma_update(None, "foreign_keys", "ON")?;
    result
}

/// Store a page and the position after it. Returns the threads that changed.
pub fn apply(conn: &mut Connection, page: &SyncPage) -> Result<Vec<i64>> {
    with_keys_off(conn, |tx| {
        let (epoch, seq, full): (Option<String>, i64, bool) =
            tx.query_row("SELECT epoch, seq, full_pull FROM sync_state", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
        if epoch.is_some_and(|e| e != page.epoch) {
            return Err(CoreError::Other("a page from another epoch".into()));
        }
        if page.next < seq {
            // An answer that was overtaken by a later one.
            return Ok(Vec::new());
        }
        let mut touched = Touched::default();
        // By conversation, so that several messages make one notification.
        let mut arrived = std::collections::BTreeMap::new();
        for change in &page.changes {
            if change.table != SETTINGS && find(&change.table).is_none() {
                continue;
            }
            let k = serde_json::to_string(&change.key)?;
            if full {
                tx.execute(
                    "INSERT OR IGNORE INTO sync_seen (tbl, k) VALUES (?1, ?2)",
                    params![change.table, k],
                )?;
            }
            store_digest(tx, change)?;
            if !full && change.table == "messages" {
                arrived.extend(arrival(tx, change)?);
            }
            if !update_shadow(tx, change, &k)? {
                put(tx, &change.table, &k, change.row.as_ref(), &mut touched)?;
            }
        }
        tx.execute(
            "UPDATE sync_state SET epoch = ?1, seq = ?2",
            params![page.epoch, page.next],
        )?;
        if full && !page.more {
            remove_unseen(tx, &mut touched)?;
            tx.execute("UPDATE sync_state SET full_pull = 0", [])?;
            tx.execute("DELETE FROM sync_seen", [])?;
        }
        touched.finish(tx)?;
        release_reached(tx)?;
        for message in arrived.into_values() {
            crate::db::repo::notifications::enqueue(tx, message)?;
        }
        Ok(touched.threads.into_iter().collect())
    })
}

/// `(conversation, message)` when a change brings mail that this device should
/// announce, by the rules a computer without a server uses.
fn arrival(tx: &Transaction<'_>, change: &Change) -> Result<Option<(i64, i64)>> {
    let Some((row, id)) = change.row.as_ref().zip(change.key[0].as_i64()) else {
        return Ok(None);
    };
    let number = |name: &str| row.get(name).and_then(Value::as_i64);
    let when = number("internal_date").or(number("date")).unwrap_or(0);
    let candidate = ["is_read", "is_outgoing", "is_draft"]
        .iter()
        .all(|flag| number(flag) == Some(0))
        && crate::models::now_ms() - when < crate::sync::engine::CHIME_RECENT_MS;
    let known: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM messages WHERE id = ?1)",
        [id],
        |r| r.get(0),
    )?;
    Ok(number("thread_id")
        .filter(|_| candidate && !known)
        .map(|thread| (thread, id)))
}

fn store_digest(tx: &Transaction<'_>, change: &Change) -> Result<()> {
    if change.table != "messages" {
        return Ok(());
    }
    let id = change.key[0].as_i64();
    match &change.digest {
        Some(digest) => tx.execute(
            "INSERT INTO sync_drafts (device, draft_id, digest) VALUES ('', ?1, ?2)
             ON CONFLICT DO UPDATE SET digest = excluded.digest",
            params![id, digest],
        )?,
        None => tx.execute(
            "DELETE FROM sync_drafts WHERE device = '' AND draft_id = ?1",
            [id],
        )?,
    };
    Ok(())
}

/// The version of a draft the server sent last.
pub fn draft_base(conn: &Connection, draft_id: i64) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT digest FROM sync_drafts WHERE device = '' AND draft_id = ?1",
            [draft_id],
            |r| r.get(0),
        )
        .optional()?)
}

/// When a row is held by an op, keep what the server says for later. False:
/// the row is free.
fn update_shadow(tx: &Transaction<'_>, change: &Change, k: &str) -> Result<bool> {
    let shadow: Option<Option<String>> = tx
        .prepare_cached("SELECT row FROM sync_shadow WHERE tbl = ?1 AND k = ?2")?
        .query_row(params![change.table, k], |r| r.get(0))
        .optional()?;
    let Some(shadow) = shadow else {
        return Ok(false);
    };
    let row = match &change.row {
        None => None,
        Some(new) => {
            let mut row: Map<String, Value> = match &shadow {
                Some(text) => serde_json::from_str(text)?,
                None => Map::new(),
            };
            row.extend(new.clone());
            Some(serde_json::to_string(&row)?)
        }
    };
    tx.execute(
        "UPDATE sync_shadow SET row = ?3 WHERE tbl = ?1 AND k = ?2",
        params![change.table, k, row],
    )?;
    Ok(true)
}

/// What has to be brought up to date after rows changed.
#[derive(Default)]
struct Touched {
    messages: BTreeSet<i64>,
    threads: BTreeSet<i64>,
}

impl Touched {
    fn note(&mut self, tx: &Transaction<'_>, table: &str, k: &str) -> Result<()> {
        let id = || -> Result<Option<i64>> {
            Ok(serde_json::from_str::<Vec<Value>>(k)?
                .first()
                .and_then(Value::as_i64))
        };
        let message = match table {
            "threads" | "snoozes" => {
                self.threads.extend(id()?);
                None
            }
            "messages" | "message_bodies" => {
                let message = id()?;
                self.messages.extend(message);
                message
            }
            "message_labels" | "follow_ups" | "message_opens" | "drafts_meta" => id()?,
            _ => None,
        };
        if let Some(message) = message {
            let thread: Option<Option<i64>> = tx
                .prepare_cached("SELECT thread_id FROM messages WHERE id = ?1")?
                .query_row([message], |r| r.get(0))
                .optional()?;
            self.threads.extend(thread.flatten());
        }
        Ok(())
    }

    /// The search index and "is the text here" belong to this copy.
    fn finish(&self, tx: &Transaction<'_>) -> Result<()> {
        for id in &self.messages {
            // Foreign keys are off, so what hangs on a deleted message stays
            // behind unless it is removed here.
            tx.prepare_cached(
                "DELETE FROM message_refs WHERE message_id = ?1
                   AND NOT EXISTS (SELECT 1 FROM messages WHERE id = ?1)",
            )?
            .execute([id])?;
            tx.prepare_cached(
                "UPDATE messages SET body_state = CASE WHEN EXISTS
                     (SELECT 1 FROM message_bodies WHERE message_id = ?1) THEN 'cached' ELSE 'none' END
                 WHERE id = ?1",
            )?
            .execute([id])?;
            repo::search::index_message(tx, *id)?;
        }
        Ok(())
    }
}

fn to_sql(value: &Value) -> Sql {
    match value {
        Value::Null => Sql::Null,
        Value::Bool(b) => Sql::Integer(*b as i64),
        Value::Number(n) => match n.as_i64() {
            Some(i) => Sql::Integer(i),
            None => Sql::Real(n.as_f64().unwrap_or(0.0)),
        },
        Value::String(s) => Sql::Text(s.clone()),
        other => Sql::Text(other.to_string()),
    }
}

/// Make a row what it should be, or remove it.
fn put(
    tx: &Transaction<'_>,
    table: &str,
    k: &str,
    row: Option<&Map<String, Value>>,
    touched: &mut Touched,
) -> Result<()> {
    if table == SETTINGS {
        return put_setting(tx, k, row);
    }
    let table = find(table).ok_or_else(|| CoreError::Other(format!("unknown table {table}")))?;
    touched.note(tx, table.name, k)?;
    let Some(row) = row else {
        tx.prepare_cached(&format!(
            "DELETE FROM {} WHERE {}",
            table.name,
            table.key_match()
        ))?
        .execute([k])?;
        return Ok(());
    };
    let known = table.columns(tx)?;
    let mut values: Vec<(&str, Sql)> = Vec::with_capacity(row.len() + 2);
    let key: Vec<Value> = serde_json::from_str(k)?;
    for (column, value) in table.key.iter().zip(&key) {
        values.push((column, to_sql(value)));
    }
    for (column, value) in row {
        if known.iter().any(|c| c == column) && !table.key.contains(&column.as_str()) {
            values.push((column, to_sql(value)));
        }
    }
    if table.name == "draft_attachments" && !row.contains_key("file_path") {
        values.push(("file_path", Sql::Text(blob_path(tx, row)?)));
    }
    clear_clashes(tx, table, k, &values)?;
    let columns: Vec<&str> = values.iter().map(|(c, _)| *c).collect();
    let updates = list(&columns, |c| format!("{c} = excluded.{c}"));
    tx.prepare_cached(&format!(
        "INSERT INTO {} ({}) VALUES ({}) ON CONFLICT ({}) DO UPDATE SET {updates}",
        table.name,
        columns.join(", "),
        list(&columns, |_| "?".into()),
        table.key.join(", "),
    ))?
    .execute(params_from_iter(values.iter().map(|(_, v)| v)))?;
    touched.note(tx, table.name, k)
}

/// Remove other rows that hold a unique value this one needs. Either they
/// changed too, and their new version comes later in the same pull, or an op
/// made them here (two devices sent the same draft), and then the server's row
/// is the one that counts.
fn clear_clashes(
    tx: &Transaction<'_>,
    table: &Table,
    k: &str,
    values: &[(&str, Sql)],
) -> Result<()> {
    let mut stmt = tx.prepare_cached(
        "SELECT group_concat(c.name, ','), i.partial, s.sql
         FROM pragma_index_list(?1) i, pragma_index_info(i.name) c
         LEFT JOIN sqlite_schema s ON s.type = 'index' AND s.name = i.name
         WHERE i.\"unique\" = 1 AND i.origin <> 'pk'
         GROUP BY i.name HAVING COUNT(*) = COUNT(c.name)",
    )?;
    let indexes: Vec<(String, bool, Option<String>)> = stmt
        .query_map([table.name], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (index, partial, sql) in indexes {
        let columns: Vec<&str> = index.split(',').collect();
        let wanted: Option<Vec<&Sql>> = columns
            .iter()
            .map(|c| values.iter().find(|(name, _)| name == c).map(|(_, v)| v))
            .collect();
        // NULLs never clash.
        let Some(wanted) = wanted.filter(|w| !w.iter().any(|v| **v == Sql::Null)) else {
            continue;
        };
        let condition = match (partial, sql.as_deref().and_then(partial_condition)) {
            (false, _) => "1".to_owned(),
            (true, Some(condition)) => {
                // The index covers this row only if the row meets the condition.
                let row = list(&values.iter().map(|(c, _)| *c).collect::<Vec<_>>(), |c| {
                    format!("? AS {c}")
                });
                let covered: Option<bool> = tx
                    .prepare_cached(&format!("SELECT ({condition}) FROM (SELECT {row})"))?
                    .query_row(params_from_iter(values.iter().map(|(_, v)| v)), |r| {
                        r.get(0)
                    })?;
                if covered != Some(true) {
                    continue;
                }
                condition.to_owned()
            }
            (true, None) => continue,
        };
        let matches: Vec<String> = columns
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{c} = ?{}", i + 2))
            .collect();
        let mut args: Vec<Sql> = vec![Sql::Text(k.to_owned())];
        args.extend(wanted.into_iter().cloned());
        tx.prepare_cached(&format!(
            "DELETE FROM {} WHERE {} AND ({condition}) AND NOT ({})",
            table.name,
            matches.join(" AND "),
            table.key_match()
        ))?
        .execute(params_from_iter(args))?;
    }
    Ok(())
}

/// The part after WHERE in the statement that made an index.
fn partial_condition(sql: &str) -> Option<&str> {
    let at = sql.to_ascii_uppercase().rfind("WHERE")?;
    Some(sql[at + 5..].trim())
}

/// Where a draft's file is kept here, whether or not it was downloaded.
fn blob_path(tx: &Transaction<'_>, row: &Map<String, Value>) -> Result<String> {
    let blob = row.get("blob").and_then(Value::as_str).unwrap_or("missing");
    let name: String = tx.query_row("SELECT blob_name(?1)", [blob], |r| r.get(0))?;
    let dir: String = tx
        .query_row(
            "SELECT value FROM app_settings WHERE key = 'sync_blob_dir'",
            [],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or_default();
    Ok(std::path::Path::new(&dir)
        .join(name)
        .to_string_lossy()
        .into_owned())
}

fn put_setting(tx: &Transaction<'_>, k: &str, row: Option<&Map<String, Value>>) -> Result<()> {
    let key: Vec<String> = serde_json::from_str(k)?;
    let Some(name) = key.first().filter(|n| !super::feed::device_or_secret(n)) else {
        return Ok(());
    };
    tx.execute(
        "INSERT INTO app_settings (key, value) VALUES ('settings', '{}') ON CONFLICT DO NOTHING",
        [],
    )?;
    let path = format!("$.\"{name}\"");
    match row.and_then(|r| r.get("value")) {
        Some(value) => tx.execute(
            "UPDATE app_settings SET value = json_set(value, ?1, json(?2)) WHERE key = 'settings'",
            params![path, value.to_string()],
        )?,
        None => tx.execute(
            "UPDATE app_settings SET value = json_remove(value, ?1) WHERE key = 'settings'",
            [path],
        )?,
    };
    Ok(())
}

/// At the end of a complete pull, rows it didn't mention no longer exist.
fn remove_unseen(tx: &Transaction<'_>, touched: &mut Touched) -> Result<()> {
    for table in TABLES {
        let unseen: Vec<String> = tx
            .prepare(&format!(
                "SELECT k FROM (SELECT {} AS k FROM {} t)
                 WHERE k NOT IN (SELECT k FROM sync_seen WHERE tbl = '{}')",
                table.key_sql("t"),
                table.name,
                table.name
            ))?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for k in unseen {
            let held = tx.execute(
                "UPDATE sync_shadow SET row = NULL WHERE tbl = ?1 AND k = ?2",
                params![table.name, k],
            )?;
            if held == 0 {
                put(tx, table.name, &k, None, touched)?;
            }
        }
    }
    let settings: Vec<String> = tx
        .prepare(
            "SELECT s.key FROM app_settings a, json_each(a.value) s
             WHERE a.key = 'settings' AND json_array(s.key) NOT IN
                 (SELECT k FROM sync_seen WHERE tbl = 'settings')",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for name in settings {
        let k = json!([name]).to_string();
        if tx.execute(
            "UPDATE sync_shadow SET row = NULL WHERE tbl = 'settings' AND k = ?1",
            [&k],
        )? == 0
        {
            put_setting(tx, &k, None)?;
        }
    }
    // Rows deleted here by a waiting op exist only as the server's version.
    tx.execute(
        "UPDATE sync_shadow SET row = NULL WHERE tbl <> 'settings' AND NOT EXISTS
             (SELECT 1 FROM sync_seen s WHERE s.tbl = sync_shadow.tbl AND s.k = sync_shadow.k)",
        [],
    )?;
    Ok(())
}

// ---------- giving rows back ----------

/// Release the ops whose effect the server's rows now show.
fn release_reached(tx: &Transaction<'_>) -> Result<()> {
    let done: Vec<String> = tx
        .prepare(
            "SELECT id FROM sync_outbox WHERE state = 'answered'
               AND seq <= (SELECT CASE WHEN full_pull THEN -1 ELSE seq END FROM sync_state)
             ORDER BY n",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in done {
        tx.execute("UPDATE sync_outbox SET state = 'kept' WHERE id = ?1", [&id])?;
        release(tx, &id)?;
    }
    Ok(())
}

/// An op no longer holds its rows. Those no other op holds become what the
/// server says.
fn release(tx: &Transaction<'_>, op: &str) -> Result<()> {
    let rows: Vec<(String, String)> = tx
        .prepare("SELECT DISTINCT tbl, k FROM sync_touched WHERE op = ?1")?
        .query_map([op], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    tx.execute("DELETE FROM sync_touched WHERE op = ?1", [op])?;
    let mut touched = Touched::default();
    for (table, k) in rows {
        let held: bool = tx
            .prepare_cached("SELECT EXISTS (SELECT 1 FROM sync_touched WHERE tbl = ?1 AND k = ?2)")?
            .query_row(params![table, k], |r| r.get(0))?;
        if held {
            continue;
        }
        let shadow: Option<Option<String>> = tx
            .query_row(
                "DELETE FROM sync_shadow WHERE tbl = ?1 AND k = ?2 RETURNING row",
                params![table, k],
                |r| r.get(0),
            )
            .optional()?;
        let Some(shadow) = shadow else { continue };
        let row: Option<Map<String, Value>> =
            shadow.as_deref().map(serde_json::from_str).transpose()?;
        put(tx, &table, &k, row.as_ref(), &mut touched)?;
    }
    touched.finish(tx)
}

/// Columns that name a row of each kind: `(table, column)`.
fn references(kind: IdKind) -> &'static [(&'static str, &'static str)] {
    match kind {
        IdKind::Draft => &[
            ("messages", "id"),
            ("message_bodies", "message_id"),
            ("drafts_meta", "message_id"),
            ("drafts_meta", "in_reply_to_message_id"),
            ("draft_attachments", "draft_id"),
            ("follow_ups", "message_id"),
            ("message_opens", "message_id"),
            ("message_labels", "message_id"),
            ("attachments", "message_id"),
            ("pending_actions", "message_id"),
            ("calendar_events", "message_id"),
        ],
        IdKind::Thread => &[
            ("threads", "id"),
            ("messages", "thread_id"),
            ("snoozes", "thread_id"),
            ("pending_actions", "thread_id"),
            ("search_events", "thread_id"),
        ],
        IdKind::Action => &[("pending_actions", "id")],
        IdKind::Event => &[("calendar_events", "id")],
    }
}

/// Give a row made here the id the server chose. Later ops on it then hold the
/// same row the server sends.
fn rename(tx: &Transaction<'_>, kind: IdKind, local: i64, id: i64) -> Result<()> {
    for (table, column) in references(kind) {
        let Some(info) = find(table) else { continue };
        if info.key[0] != *column {
            tx.execute(
                &format!("UPDATE {table} SET {column} = ?2 WHERE {column} = ?1"),
                params![local, id],
            )?;
            continue;
        }
        let rows: Vec<(String, String)> = tx
            .prepare(&format!(
                "SELECT {old}, json_set({old}, '$[0]', ?2) FROM {table} t WHERE t.{column} = ?1",
                old = info.key_sql("t"),
            ))?
            .query_map([local, id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (_, new) in &rows {
            // The server's row may be here already. It becomes the version to
            // go back to, and what the person sees stays.
            let arrived: Option<String> = tx
                .query_row(
                    &format!(
                        "SELECT {} FROM {table} t WHERE {}",
                        json_object(&info.columns(tx)?, "t"),
                        info.key_match()
                    ),
                    [new],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(arrived) = arrived {
                tx.execute(
                    "INSERT INTO sync_shadow (tbl, k, row) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
                    params![table, new, arrived],
                )?;
                tx.execute(
                    &format!("DELETE FROM {table} WHERE {}", info.key_match()),
                    [new],
                )?;
            }
        }
        tx.execute(
            &format!("UPDATE {table} SET {column} = ?2 WHERE {column} = ?1"),
            params![local, id],
        )?;
        // The marks of ops go along, also for rows deleted here since.
        tx.execute(
            "UPDATE OR IGNORE sync_shadow SET k = json_set(k, '$[0]', ?3)
             WHERE tbl = ?1 AND json_extract(k, '$[0]') = ?2",
            params![table, local, id],
        )?;
        tx.execute(
            "DELETE FROM sync_shadow WHERE tbl = ?1 AND json_extract(k, '$[0]') = ?2",
            params![table, local],
        )?;
        tx.execute(
            "UPDATE sync_touched SET k = json_set(k, '$[0]', ?3)
             WHERE tbl = ?1 AND json_extract(k, '$[0]') = ?2",
            params![table, local, id],
        )?;
    }
    if kind == IdKind::Event {
        tx.execute(
            "UPDATE pending_actions SET payload = json_set(payload, '$.eventId', ?2)
             WHERE json_valid(payload) AND json_extract(payload, '$.eventId') = ?1",
            params![local, id],
        )?;
    }
    if kind == IdKind::Draft {
        tx.execute("DELETE FROM message_refs WHERE message_id = ?1", [local])?;
        repo::search::index_message(tx, local)?;
        repo::search::index_message(tx, id)?;
        tx.execute(
            "UPDATE pending_actions SET payload = json_set(payload, '$.draftId', ?2)
             WHERE json_valid(payload) AND json_extract(payload, '$.draftId') = ?1",
            params![local, id],
        )?;
    }
    Ok(())
}

/// The local ids of an op that made `id` here, if the server may not have it
/// in a backup yet. Ops name such rows by their local id, which the server
/// keeps understanding after it was restored.
pub fn local_name(conn: &Connection, kind: IdKind, id: i64) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT local FROM sync_ids WHERE device = '' AND kind = ?1 AND id = ?2",
            params![kind_text(kind), id],
            |r| r.get(0),
        )
        .optional()?)
}

/// The op that made an action here, while the server hasn't answered it.
pub fn op_of_action(conn: &Connection, action_id: i64) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT op FROM sync_touched
             WHERE tbl = 'pending_actions' AND k = json_array(?1) AND inserted = 1",
            [action_id],
            |r| r.get(0),
        )
        .optional()?)
}

// ---------- leaving the server ----------

/// What became of messages waiting to go out when a copy left its server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Left {
    /// Drafts the server never heard of. They are shown as not sent.
    pub not_sent: Vec<i64>,
    /// Drafts the server may have: it was told, but didn't answer.
    pub unsure: Vec<i64>,
    /// Drafts the server accepted and sends itself.
    pub at_server: Vec<i64>,
}

/// Make a copy an ordinary database, for a device that leaves its server. All
/// that was done here stays, also what the server never heard of. Nothing goes
/// out by itself afterwards: what the server has it sends, and the rest is for
/// the person to decide.
pub fn detach(conn: &mut Connection) -> Result<Left> {
    if schema::role(conn)? != Some(Role::Replica) {
        return Err(CoreError::Other("this database is not a copy".into()));
    }
    with_keys_off(conn, |tx| {
        // First, so that nothing below looks like an op.
        schema::drop_triggers(tx)?;
        let mut left = Left::default();
        let sends: Vec<(i64, i64, Option<String>)> = tx
            .prepare(
                "SELECT a.id, a.message_id,
                        (SELECT o.state FROM sync_touched t JOIN sync_outbox o ON o.id = t.op
                         WHERE t.tbl = 'pending_actions' AND t.k = json_array(a.id)
                           AND t.inserted = 1)
                 FROM pending_actions a
                 WHERE a.kind = 'send' AND a.state IN ('pending', 'inflight')
                   AND a.message_id IS NOT NULL
                 ORDER BY a.id",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let left_as = ["not_sent", "unsure", "server"];
        let mut found = Vec::new();
        for (action, draft, op) in sends {
            // A send phase keeps a message from being edited or sent again by
            // accident; one that never left needs no such care.
            let (list, phase, why) = match op.as_deref() {
                Some("local" | "queued") => (0, None, "This message was not sent."),
                Some("sent") => (
                    1,
                    Some("dispatching"),
                    "Your server may still send this message.",
                ),
                _ => (
                    2,
                    Some("dispatching"),
                    "Your server has this message and sends it.",
                ),
            };
            tx.execute(
                "UPDATE pending_actions SET state = 'failed', finished_at = ?2, send_phase = ?3,
                        last_error = ?4, left_as = ?5 WHERE id = ?1",
                params![action, crate::models::now_ms(), phase, why, left_as[list]],
            )?;
            found.push((list, draft));
        }
        // The server carries out what it knows. Only what it never heard of is
        // left to do here.
        tx.execute(
            "DELETE FROM pending_actions WHERE kind <> 'send' AND state IN ('pending', 'inflight')
               AND NOT EXISTS
                   (SELECT 1 FROM sync_touched t JOIN sync_outbox o ON o.id = t.op
                    WHERE t.tbl = 'pending_actions' AND t.k = json_array(pending_actions.id)
                      AND t.inserted = 1 AND o.state IN ('local', 'queued', 'sent'))",
            [],
        )?;
        let mut new_ids = std::collections::HashMap::new();
        for (kind, table) in [
            (IdKind::Thread, "threads"),
            (IdKind::Draft, "messages"),
            (IdKind::Event, "calendar_events"),
            (IdKind::Action, "pending_actions"),
        ] {
            for id in local_rows(tx, table)? {
                let new = next_id(tx, table)?;
                rename(tx, kind, id, new)?;
                if kind == IdKind::Draft {
                    new_ids.insert(id, new);
                }
            }
        }
        for table in ["draft_attachments", "search_events"] {
            for id in local_rows(tx, table)? {
                let new = next_id(tx, table)?;
                tx.execute(
                    &format!("UPDATE {table} SET id = ?2 WHERE id = ?1"),
                    params![id, new],
                )?;
            }
        }
        for (list, draft) in found {
            let draft = new_ids.get(&draft).copied().unwrap_or(draft);
            [&mut left.not_sent, &mut left.unsure, &mut left.at_server][list].push(draft);
        }
        schema::uninstall_replica(tx)?;
        // The server goes on trying.
        tx.execute("DELETE FROM stuck_changes", [])?;
        // Their passwords are on the server only.
        tx.execute("UPDATE accounts SET sync_state = 'needs_reauth'", [])?;
        Ok(left)
    })
}

/// Rows made here that the server hasn't named, oldest first.
fn local_rows(tx: &Transaction<'_>, table: &str) -> Result<Vec<i64>> {
    let mut stmt = tx.prepare(&format!(
        "SELECT id FROM {table} WHERE id < 0 ORDER BY id DESC"
    ))?;
    let ids = stmt
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}

fn next_id(tx: &Transaction<'_>, table: &str) -> Result<i64> {
    Ok(tx.query_row(
        &format!("SELECT MAX(0, COALESCE(MAX(id), 0)) + 1 FROM {table}"),
        [],
        |r| r.get(0),
    )?)
}

/// For tests and support: every shared row as text, without what is private to
/// a device. Equal databases give equal lists.
pub fn snapshot(conn: &Connection) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for table in TABLES {
        let columns = table.shared_columns(conn)?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {}, {} FROM {} t",
            table.key_sql("t"),
            json_object(&columns, "t"),
            table.name
        ))?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let mut value: Map<String, Value> = serde_json::from_str(&row.get::<_, String>(1)?)?;
            if table.name == "pending_actions" && value.get("kind") == Some(&json!("file_sent")) {
                continue;
            }
            if table.name == "accounts" && value.get("sync_state") != Some(&json!("needs_reauth")) {
                value.insert("sync_state".into(), "idle".into());
            }
            out.push(format!(
                "{} {} {}",
                table.name,
                row.get::<_, String>(0)?,
                Value::Object(value)
            ));
        }
    }
    let settings: Option<String> = conn
        .query_row(
            "SELECT value FROM app_settings WHERE key = 'settings'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(settings) = settings {
        let settings: Map<String, Value> = serde_json::from_str(&settings)?;
        for (name, value) in settings {
            if !super::feed::device_or_secret(&name) {
                out.push(format!("settings {name} {value}"));
            }
        }
    }
    out.sort();
    Ok(out)
}
