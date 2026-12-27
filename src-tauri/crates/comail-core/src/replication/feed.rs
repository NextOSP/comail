//! The server's side: pages of changed rows, and the record of ops.

use super::schema::{self, TABLES, find, json_object};
use crate::db::Db;
use crate::error::Result;
use crate::models::now_ms;
use comail_protocol::blob::BlobId;
use comail_protocol::ops::OpResult;
use comail_protocol::sync::{Change, MAX_PAGE, SETTINGS, SyncPage};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

/// Pages end at about this many bytes of JSON.
const PAGE_BYTES: usize = 1024 * 1024;
/// How long an op's answer and a deletion are remembered. A copy away for
/// longer downloads everything again.
const KEEP_MS: i64 = 180 * 24 * 60 * 60 * 1000;

/// What a page is asked with.
#[derive(Debug, Clone, Default)]
pub struct PageRequest {
    /// Both `None` for a new copy.
    pub epoch: Option<String>,
    pub cursor: Option<i64>,
    pub limit: Option<u32>,
    /// Send the text of messages this many days old or newer. Drafts always
    /// have theirs.
    pub body_days: Option<i64>,
}

/// `None`: the cursor can't be continued, and the copy starts over.
pub async fn page(db: &Db, request: PageRequest) -> Result<Option<SyncPage>> {
    let page = db.read(move |conn| read_page(conn, &request)).await?;
    let Some((mut page, files)) = page else {
        return Ok(None);
    };
    // Files staged on the server itself have no content name yet.
    for (index, path) in files {
        let blob = blob_of(db, &path).await?;
        if let Some(row) = page.changes[index].row.as_mut() {
            row.insert(
                "blob".into(),
                blob.map_or(Value::Null, |b| Value::from(b.as_str())),
            );
        }
    }
    Ok(Some(page))
}

/// The content name of a staged file, computed once per path. `None` when the
/// file is gone.
pub async fn blob_of(db: &Db, path: &str) -> Result<Option<BlobId>> {
    let key = path.to_owned();
    let known: Option<String> = db
        .read(move |conn| {
            Ok(conn
                .query_row("SELECT blob FROM sync_blobs WHERE path = ?1", [key], |r| {
                    r.get(0)
                })
                .optional()?)
        })
        .await?;
    if let Some(blob) = known.as_deref().and_then(BlobId::parse) {
        return Ok(Some(blob));
    }
    let bytes = match db.files().read(path).await {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let blob = BlobId::from_digest(&Sha256::digest(&bytes).into());
    let (key, name) = (path.to_owned(), blob.clone());
    db.write(move |conn| {
        conn.execute(
            "INSERT INTO sync_blobs (path, blob) VALUES (?1, ?2)
             ON CONFLICT DO UPDATE SET blob = excluded.blob",
            params![key, name.as_str()],
        )?;
        Ok(())
    })
    .await?;
    Ok(Some(blob))
}

/// Draft attachments of a page that need a content name: index and path.
type Files = Vec<(usize, String)>;

fn read_page(conn: &mut Connection, request: &PageRequest) -> Result<Option<(SyncPage, Files)>> {
    // One transaction, so all rows are from the same moment.
    let tx = conn.transaction()?;
    let (epoch, last, pruned): (String, i64, i64) = tx.query_row(
        "SELECT epoch, seq, pruned FROM sync_state WHERE role = 'server'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let cursor = request.cursor.unwrap_or(0);
    let continues = match request.epoch.as_deref() {
        None => cursor == 0,
        Some(known) => known == epoch && (cursor == 0 || (pruned..=last).contains(&cursor)),
    };
    if !continues {
        return Ok(None);
    }
    let limit = request.limit.unwrap_or(MAX_PAGE).clamp(1, MAX_PAGE) as usize;
    let bodies_from = request.body_days.map_or(i64::MIN, |days| {
        now_ms() - days.clamp(0, 36_500) * 86_400_000
    });

    let mut selects: HashMap<&str, String> = HashMap::new();
    for t in TABLES {
        let mut columns = t.shared_columns(&tx)?;
        columns.retain(|c| !t.key.contains(&c.as_str()) || t.key.len() == 1);
        selects.insert(
            t.name,
            format!(
                "SELECT {} FROM {} t WHERE {}",
                json_object(&columns, "t"),
                t.name,
                t.key_match()
            ),
        );
    }

    let mut listed = tx.prepare(
        "SELECT tbl, k, seq, deleted FROM sync_changes WHERE seq > ?1 ORDER BY seq LIMIT ?2",
    )?;
    let rows: Vec<(String, String, i64, bool)> = listed
        .query_map(params![cursor, limit as i64 + 1], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut more = rows.len() > limit;
    let mut changes = Vec::new();
    let mut files = Vec::new();
    let mut next = cursor;
    let mut bytes = 0;
    for (table, k, seq, deleted) in rows.into_iter().take(limit) {
        if bytes >= PAGE_BYTES {
            more = true;
            break;
        }
        next = seq;
        let mut change = Change {
            key: serde_json::from_str(&k)?,
            table,
            seq,
            row: None,
            digest: None,
        };
        if !deleted {
            let text: Option<String> = if change.table == SETTINGS {
                setting(&tx, change.key[0].as_str().unwrap_or_default())?
            } else if let Some(select) = selects.get(change.table.as_str()) {
                tx.prepare_cached(select)?
                    .query_row([&k], |r| r.get(0))
                    .optional()?
            } else {
                continue;
            };
            change.row = text.as_deref().map(serde_json::from_str).transpose()?;
            if let Some(row) = change.row.as_mut() {
                if !shape(&tx, &change.table, &change.key, row, bodies_from)? {
                    continue;
                }
                match change.table.as_str() {
                    "messages" if row.get("is_draft") == Some(&Value::from(1)) => {
                        change.digest = change.key[0]
                            .as_i64()
                            .map(|id| draft_digest(&tx, id))
                            .transpose()?
                            .flatten();
                    }
                    "draft_attachments" => {
                        let path = tx.query_row(
                            "SELECT file_path FROM draft_attachments WHERE id = json_extract(?1, '$[0]')",
                            [&k],
                            |r| r.get(0),
                        )?;
                        files.push((changes.len(), path));
                    }
                    _ => {}
                }
            }
            bytes += text.map_or(0, |t| t.len());
        }
        changes.push(change);
    }
    if !more {
        // Numbers without a row (it was changed again) are done with too.
        next = next.max(last);
    }
    let schema = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    Ok(Some((
        SyncPage {
            epoch,
            schema,
            changes,
            next,
            more,
            backed_up_seq: None,
        },
        files,
    )))
}

fn setting(conn: &Connection, name: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT json_object('value', json(value -> ?1)) FROM app_settings
             WHERE key = 'settings' AND (value -> ?1) IS NOT NULL",
            [format!("$.\"{name}\"")],
            |r| r.get(0),
        )
        .optional()?)
}

/// Adjust a row for the copies. False: leave it out.
fn shape(
    conn: &Connection,
    table: &str,
    key: &[Value],
    row: &mut Map<String, Value>,
    bodies_from: i64,
) -> Result<bool> {
    match table {
        "accounts" if row.get("sync_state") != Some(&Value::from("needs_reauth")) => {
            row.insert("sync_state".into(), "idle".into());
        }
        "pending_actions" => return Ok(row.get("kind") != Some(&Value::from("file_sent"))),
        "message_bodies" if bodies_from > i64::MIN => {
            let wanted: Option<bool> = conn
                .prepare_cached("SELECT is_draft = 1 OR date >= ?2 FROM messages WHERE id = ?1")?
                .query_row(params![key[0].as_i64(), bodies_from], |r| r.get(0))
                .optional()?;
            return Ok(wanted.unwrap_or(false));
        }
        _ => {}
    }
    Ok(true)
}

/// Names a draft's content, so an edit can tell which version it started from.
pub fn draft_digest(conn: &Connection, draft_id: i64) -> Result<Option<String>> {
    let content: Option<String> = conn
        .prepare_cached(
            "SELECT json_array(m.account_id, m.subject, m.to_json, m.cc_json, m.bcc_json,
                        COALESCE(b.text_body, ''), COALESCE(b.html_body, ''),
                        d.planned_send_at, COALESCE(d.planned_done, 0),
                        (SELECT json_group_array(f.filename || '/' || f.file_path)
                         FROM (SELECT filename, file_path FROM draft_attachments
                               WHERE draft_id = m.id ORDER BY id) f))
                    -- Only when set: other drafts keep the digest devices know.
                    || COALESCE('|' || d.track_opens, '')
             FROM messages m
             LEFT JOIN message_bodies b ON b.message_id = m.id
             LEFT JOIN drafts_meta d ON d.message_id = m.id
             WHERE m.id = ?1 AND m.is_draft = 1",
        )?
        .query_row([draft_id], |r| r.get(0))
        .optional()?;
    Ok(content.map(|c| {
        let digest: [u8; 32] = Sha256::digest(c.as_bytes()).into();
        BlobId::from_digest(&digest).as_str()[..32].to_owned()
    }))
}

/// The number after everything that has happened so far.
pub fn last_seq(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("SELECT seq FROM sync_state", [], |r| r.get(0))?)
}

pub fn epoch(conn: &Connection) -> Result<String> {
    Ok(conn.query_row("SELECT epoch FROM sync_state", [], |r| r.get(0))?)
}

/// What the server knows about an op it is asked to apply.
#[derive(Debug, Clone, PartialEq)]
pub enum Known {
    /// Not applied yet; `attempts` earlier tries had no effect.
    New {
        attempts: i64,
    },
    /// Applied, but the process stopped before the answer was stored.
    Interrupted,
    Answered(Box<OpResult>),
    /// The id belongs to other contents.
    Reused,
}

/// Record that an op is about to run. `digest` names its contents.
pub fn begin(conn: &mut Connection, id: &str, device: &str, digest: &str) -> Result<Known> {
    let tx = conn.transaction()?;
    let row: Option<(String, String, i64, bool, Option<String>)> = tx
        .query_row(
            "SELECT device, digest, attempts, touched, result FROM sync_ops WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let known = match row {
        Some((d, c, ..)) if d != device || c != digest => Known::Reused,
        Some((.., Some(result))) => Known::Answered(serde_json::from_str(&result)?),
        Some((_, _, _, true, None)) => Known::Interrupted,
        Some((_, _, attempts, false, None)) => {
            tx.execute(
                "UPDATE sync_ops SET attempts = attempts + 1 WHERE id = ?1",
                [id],
            )?;
            Known::New { attempts }
        }
        None => {
            tx.execute(
                "INSERT INTO sync_ops (id, device, digest, received_at, attempts)
                 VALUES (?1, ?2, ?3, ?4, 1)",
                params![id, device, digest, now_ms()],
            )?;
            Known::New { attempts: 0 }
        }
    };
    tx.commit()?;
    Ok(known)
}

/// What is known of the Zoom meeting an op makes. Zoom can't be told that a
/// request is a repeat, so an unanswered one is never repeated.
#[derive(Debug, PartialEq, Eq)]
pub enum ZoomAsked {
    First,
    Unanswered,
    Made { id: String, join_url: String },
}

pub fn ask_zoom(conn: &Connection, op: &str) -> Result<ZoomAsked> {
    let first = conn.execute(
        "UPDATE sync_ops SET zoom = '{}' WHERE id = ?1 AND zoom IS NULL",
        [op],
    )? == 1;
    if first {
        return Ok(ZoomAsked::First);
    }
    let made: Option<(Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT zoom ->> '$.id', zoom ->> '$.url' FROM sync_ops WHERE id = ?1",
            [op],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(match made {
        Some((Some(id), Some(join_url))) => ZoomAsked::Made { id, join_url },
        _ => ZoomAsked::Unanswered,
    })
}

/// `None`: there is no meeting, and one may be made.
pub fn set_zoom(conn: &Connection, op: &str, made: Option<(&str, &str)>) -> Result<()> {
    let made = made.map(|(id, url)| serde_json::json!({ "id": id, "url": url }).to_string());
    conn.execute(
        "UPDATE sync_ops SET zoom = ?2 WHERE id = ?1",
        params![op, made],
    )?;
    Ok(())
}

/// Store the answer to an op, for good.
pub fn finish(conn: &Connection, result: &OpResult) -> Result<()> {
    conn.execute(
        "UPDATE sync_ops SET result = ?2 WHERE id = ?1",
        params![result.id, serde_json::to_string(result)?],
    )?;
    // The actions stay known, for a later undo of this op.
    conn.execute(
        "DELETE FROM sync_touched WHERE op = ?1 AND tbl <> 'pending_actions'",
        [&result.id],
    )?;
    Ok(())
}

/// Forget old answers and deletions. Run now and then, such as once a day.
pub fn prune(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction()?;
    let before = now_ms() - KEEP_MS;
    // The numbers have no dates of their own; an op's answer has both.
    let seq: Option<i64> = tx.query_row(
        "SELECT MAX(json_extract(result, '$.seq')) FROM sync_ops
         WHERE received_at < ?1 AND result IS NOT NULL",
        [before],
        |r| r.get(0),
    )?;
    if let Some(seq) = seq {
        tx.execute(
            "DELETE FROM sync_changes WHERE deleted = 1 AND seq <= ?1",
            [seq],
        )?;
        tx.execute("UPDATE sync_state SET pruned = MAX(pruned, ?1)", [seq])?;
    }
    tx.execute(
        "DELETE FROM sync_ops WHERE received_at < ?1 AND result IS NOT NULL",
        [before],
    )?;
    tx.execute(
        "DELETE FROM sync_touched WHERE op NOT IN (SELECT id FROM sync_ops)",
        [],
    )?;
    tx.commit()?;
    Ok(())
}

/// What an op queued, newest first.
pub fn actions_of(conn: &Connection, op: &str) -> Result<Vec<i64>> {
    let mut stmt = conn.prepare(
        "SELECT json_extract(k, '$[0]') FROM sync_touched
         WHERE op = ?1 AND tbl = 'pending_actions' AND inserted = 1 ORDER BY n DESC",
    )?;
    let ids = stmt
        .query_map([op], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}

/// When an op first arrived.
pub fn received_at(conn: &Connection, op: &str) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT received_at FROM sync_ops WHERE id = ?1",
        [op],
        |r| r.get(0),
    )?)
}

/// Whether an op changed anything so far.
pub fn had_effect(conn: &Connection, op: &str) -> Result<bool> {
    Ok(conn
        .query_row("SELECT touched FROM sync_ops WHERE id = ?1", [op], |r| {
            r.get(0)
        })
        .optional()?
        .unwrap_or(false))
}

/// Note the draft version a device wrote. Its next edit starts from there.
pub fn remember_draft(conn: &Connection, device: &str, draft_id: i64) -> Result<()> {
    if let Some(digest) = draft_digest(conn, draft_id)? {
        conn.execute(
            "INSERT INTO sync_drafts (device, draft_id, digest) VALUES (?1, ?2, ?3)
             ON CONFLICT DO UPDATE SET digest = excluded.digest",
            params![device, draft_id, digest],
        )?;
    }
    Ok(())
}

/// Whether a device may change a draft in place: the version it started from,
/// or the one it wrote last, is still the current one.
pub fn is_current(
    conn: &Connection,
    device: &str,
    draft_id: i64,
    base: Option<&str>,
) -> Result<bool> {
    let Some(now) = draft_digest(conn, draft_id)? else {
        return Ok(false);
    };
    if base == Some(now.as_str()) {
        return Ok(true);
    }
    let own: Option<String> = conn
        .query_row(
            "SELECT digest FROM sync_drafts WHERE device = ?1 AND draft_id = ?2",
            params![device, draft_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(own.as_deref() == Some(now.as_str()))
}

/// When a setting was last changed, for [`comail_protocol::ops::SettingsPatch`].
pub fn setting_time(conn: &Connection, name: &str) -> Result<i64> {
    Ok(conn
        .query_row(
            "SELECT at FROM sync_setting_times WHERE name = ?1",
            [name],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

pub fn set_setting_time(conn: &Connection, name: &str, at: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO sync_setting_times (name, at) VALUES (?1, ?2)
         ON CONFLICT DO UPDATE SET at = excluded.at",
        params![name, at],
    )?;
    Ok(())
}

/// Whether a table travels at all.
pub fn is_shared(table: &str) -> bool {
    table == SETTINGS || find(table).is_some()
}

pub fn device_or_secret(setting: &str) -> bool {
    schema::DEVICE_SETTINGS.contains(&setting) || schema::SECRET_SETTINGS.contains(&setting)
}
