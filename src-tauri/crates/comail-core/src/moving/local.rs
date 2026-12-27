//! The computer's side of a move. What has happened so far is in the database,
//! so a crash at any point leaves one of two situations: the server can't own
//! anything yet, and sending resumes; or it may, and the messages that were
//! part of the move wait until the server says.

use super::{Row, digest, rows};
use crate::accounts::credentials::{Slot, slot_key};
use crate::db::repo;
use crate::error::{CoreError, Result};
use crate::models::{AuthKind, Provider, now_ms};
use crate::replication::feed;
use crate::replication::schema::{DEVICE_SETTINGS, SECRET_SETTINGS};
use crate::settings_transfer::{NEVER_EXPORT, collect_extras};
use crate::{Core, SyncRole};
use comail_protocol::blob::{BlobFile, BlobId};
use comail_protocol::moving::{Mark, MessageMark, MoveBundle, MovedAccount, MovedDraft, Scheduled};
use comail_protocol::secret::Secret;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

/// Settings that never go into a file, but the person's own server has all
/// their mail anyway.
const WRITING_STYLE: &[&str] = &["voiceProfile", "voiceLearnedAt"];

/// JSON array in `app_settings`: the drafts not to send now, or `"all"`. The
/// queue looks at it before it takes a message (`repo::actions`).
const PAUSED: &str = "sending_paused";
const MOVE: &str = "server_move";
/// Moves the person gave up on, to be told to the server when it answers.
const GIVEN_UP: &str = "server_moves_given_up";
/// Accounts whose passwords this computer no longer needs.
const FORGET: &str = "forget_passwords";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Stage {
    /// The server was not asked to take over.
    Preparing,
    /// It was, and may have.
    Committing,
}

/// The move under way, as remembered here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenMove {
    pub id: String,
    pub stage: Stage,
    #[serde(default)]
    pub bundle_digest: String,
    #[serde(default)]
    pub secrets_proof: String,
    /// The drafts in it, with a digest of each.
    #[serde(default)]
    pub drafts: BTreeMap<i64, String>,
}

/// A scheduled message whose fate the server knows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldSend {
    pub draft_id: i64,
    pub subject: String,
    pub send_at: i64,
}

/// What to upload.
#[derive(Debug, Clone, Default)]
pub struct Collected {
    pub bundle: MoveBundle,
    /// The drafts' files: where they are here.
    pub files: BTreeMap<BlobId, String>,
}

fn put(conn: &Connection, key: &str, value: &Value) -> Result<()> {
    conn.execute(
        "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
         ON CONFLICT DO UPDATE SET value = excluded.value",
        params![key, value.to_string()],
    )?;
    Ok(())
}

fn get<T: serde::de::DeserializeOwned>(conn: &Connection, key: &str) -> Result<Option<T>> {
    let text: Option<String> = conn
        .query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            [key],
            |r| r.get(0),
        )
        .optional()?;
    Ok(text.map(|t| serde_json::from_str(&t)).transpose()?)
}

fn end(conn: &Connection) -> Result<()> {
    conn.execute(
        "DELETE FROM app_settings WHERE key IN (?1, ?2)",
        [PAUSED, MOVE],
    )?;
    Ok(())
}

fn held(conn: &Connection) -> Result<Vec<HeldSend>> {
    let Some(open) = get::<OpenMove>(conn, MOVE)?.filter(|m| m.stage == Stage::Committing) else {
        return Ok(Vec::new());
    };
    let mut stmt = conn.prepare(
        "SELECT m.id, m.subject, COALESCE(a.not_before, a.created_at)
         FROM pending_actions a JOIN messages m ON m.id = a.message_id
         WHERE a.kind = 'send' AND a.state = 'pending' ORDER BY 3, 1",
    )?;
    let sends = stmt
        .query_map([], |r| {
            Ok(HeldSend {
                draft_id: r.get(0)?,
                subject: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                send_at: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(sends
        .into_iter()
        .filter(|s| open.drafts.contains_key(&s.draft_id))
        .collect())
}

impl Core {
    /// The move under way, if there is one. After a start this says how the
    /// last one was interrupted.
    pub async fn open_move(&self) -> Result<Option<OpenMove>> {
        self.db.read(|c| get(c, MOVE)).await
    }

    /// Stop sending, durably, and note that a move has begun.
    pub async fn begin_move(&self, id: &str) -> Result<()> {
        if self.role != SyncRole::Standalone {
            return Err(CoreError::Other("only a computer's own data moves".into()));
        }
        let open = OpenMove {
            id: id.to_owned(),
            stage: Stage::Preparing,
            bundle_digest: String::new(),
            secrets_proof: String::new(),
            drafts: BTreeMap::new(),
        };
        self.db
            .write(move |conn| {
                let tx = conn.transaction()?;
                if get::<OpenMove>(&tx, MOVE)?.is_some() {
                    return Err(CoreError::Other("a move is already under way".into()));
                }
                put(&tx, PAUSED, &json!(["all"]))?;
                put(&tx, MOVE, &serde_json::to_value(&open)?)?;
                tx.commit()?;
                Ok(())
            })
            .await
    }

    /// Wait until no message is on its way out and every other change has
    /// reached the mail provider. False when that takes longer than `wait`.
    pub async fn settle_actions(&self, wait: Duration) -> Result<bool> {
        let until = tokio::time::Instant::now() + wait;
        loop {
            let busy: bool = self
                .db
                .read(|conn| {
                    Ok(conn.query_row(
                        "SELECT EXISTS (SELECT 1 FROM pending_actions
                         WHERE state = 'inflight' OR (state = 'pending' AND kind <> 'send'))",
                        [],
                        |r| r.get(0),
                    )?)
                })
                .await?;
            if !busy {
                return Ok(true);
            }
            if tokio::time::Instant::now() >= until {
                return Ok(false);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Everything only this computer knows, without secrets.
    pub async fn collect_move(&self) -> Result<Collected> {
        let oauth = self.tokens.oauth().clone();
        let (mut bundle, files) = self
            .db
            .read(|conn| {
                // One moment for all of it.
                let tx = conn.transaction()?;
                collect(&tx)
            })
            .await?;
        for provider in [Provider::Gmail, Provider::Microsoft, Provider::Emayler] {
            if let Ok((id, _)) = oauth.resolve_credentials(provider) {
                bundle
                    .oauth_clients
                    .insert(provider.as_str().to_owned(), id);
            }
        }
        let mut found = BTreeMap::new();
        for (draft, file, path) in files {
            let blob = feed::blob_of(&self.db, &path).await?.ok_or_else(|| {
                CoreError::NotFound(format!("a file of the draft {draft}"))
                    .localized("draft_file_missing")
            })?;
            let entry = bundle
                .drafts
                .iter_mut()
                .find(|d| d.id == draft)
                .and_then(|d| d.attachments.get_mut(file));
            if let Some(entry) = entry {
                entry.blob = blob.clone();
            }
            found.insert(blob, path);
        }
        Ok(Collected {
            bundle,
            files: found,
        })
    }

    /// The secrets that belong to a bundle. Keep them in memory only.
    pub async fn collect_move_secrets(
        &self,
        bundle: &MoveBundle,
    ) -> Result<BTreeMap<String, Secret>> {
        let mut keys = Vec::new();
        for account in &bundle.accounts {
            for slot in [
                Slot::Password,
                Slot::RefreshToken,
                Slot::CaldavPassword,
                Slot::CarddavPassword,
            ] {
                keys.push(slot_key(account.id, &slot));
            }
        }
        for slot in [
            Slot::AiApiKey,
            Slot::DecisionApiKey,
            Slot::DecisionOpenAiKey,
            Slot::DecisionCustomKey,
            Slot::ZoomRefreshToken,
        ] {
            keys.push(slot_key(0, &slot));
        }
        let settings = self.get_settings().await?;
        for rule in &settings.ai_automation_rules {
            keys.push(slot_key(0, &Slot::WebhookToken(rule.id.clone())));
        }
        let credentials = self.credentials().clone();
        let mut values = tokio::task::spawn_blocking(move || {
            let mut values = BTreeMap::new();
            for key in keys {
                // A locked keychain is an error, not a missing password.
                if let Some(secret) = credentials.load_key(&key)? {
                    values.insert(key, Secret::new(secret));
                }
            }
            Ok::<_, CoreError>(values)
        })
        .await
        .map_err(|e| CoreError::Other(e.to_string()))??;
        let settings = serde_json::to_value(&settings)?;
        for name in SECRET_SETTINGS {
            if let Some(secret) = settings[name].as_str().filter(|s| !s.is_empty()) {
                values.insert(format!("setting:{name}"), Secret::new(secret));
            }
        }
        Ok(values)
    }

    /// Note that the server is about to be asked to take over. From here on
    /// only its answer, or the person giving up, ends the move.
    pub async fn committing_move(
        &self,
        id: &str,
        bundle: &MoveBundle,
        bundle_digest: &str,
        secrets_proof: &str,
    ) -> Result<()> {
        let open = OpenMove {
            id: id.to_owned(),
            stage: Stage::Committing,
            bundle_digest: bundle_digest.to_owned(),
            secrets_proof: secrets_proof.to_owned(),
            drafts: bundle
                .drafts
                .iter()
                .map(|d| Ok((d.id, digest(d)?)))
                .collect::<Result<_>>()?,
        };
        self.db
            .write(move |conn| {
                // On disk before the request leaves, not at the next checkpoint.
                conn.pragma_update(None, "synchronous", "FULL")?;
                let result = put(conn, MOVE, &serde_json::to_value(&open)?);
                conn.pragma_update(None, "synchronous", "NORMAL")?;
                result
            })
            .await
    }

    /// The answer was lost: hold the messages that were part of the move, and
    /// let everything else go out as usual.
    pub async fn hold_moved(&self) -> Result<Vec<HeldSend>> {
        let held = self
            .db
            .write(|conn| {
                let tx = conn.transaction()?;
                if let Some(open) =
                    get::<OpenMove>(&tx, MOVE)?.filter(|m| m.stage == Stage::Committing)
                {
                    let ids: Vec<i64> = open.drafts.keys().copied().collect();
                    put(&tx, PAUSED, &json!(ids))?;
                }
                let held = held(&tx)?;
                tx.commit()?;
                Ok(held)
            })
            .await?;
        self.run_actions().await;
        Ok(held)
    }

    /// Scheduled messages waiting for the server's answer.
    pub async fn held_sends(&self) -> Result<Vec<HeldSend>> {
        self.db.read(|c| held(c)).await
    }

    /// The server took nothing over: everything is as before the move.
    pub async fn resume_sending(&self) -> Result<()> {
        self.db.write(|c| end(c)).await?;
        self.run_actions().await;
        Ok(())
    }

    /// The person stopped waiting for the answer. The held messages become
    /// drafts to review: the server may have sent them.
    pub async fn give_up_move(&self) -> Result<Vec<HeldSend>> {
        let given_up = self
            .db
            .write(|conn| {
                let tx = conn.transaction()?;
                let open = get::<OpenMove>(&tx, MOVE)?
                    .filter(|m| m.stage == Stage::Committing)
                    .ok_or_else(|| CoreError::Other("no answer is awaited".into()))?;
                let held = held(&tx)?;
                for send in &held {
                    tx.execute(
                        "UPDATE pending_actions SET state = 'failed', finished_at = ?2,
                                send_phase = 'dispatching', left_as = 'unsure',
                                last_error = 'Your server may already have sent this message.'
                         WHERE kind = 'send' AND state = 'pending' AND message_id = ?1",
                        params![send.draft_id, now_ms()],
                    )?;
                }
                let mut moves: Vec<String> = get(&tx, GIVEN_UP)?.unwrap_or_default();
                moves.push(open.id);
                put(&tx, GIVEN_UP, &json!(moves))?;
                end(&tx)?;
                tx.commit()?;
                Ok(held)
            })
            .await?;
        self.run_actions().await;
        Ok(given_up)
    }

    /// On a new copy: the computer's own passwords are to be removed once the
    /// copy is in use. They are filed under account numbers, and the server
    /// numbers accounts differently: left behind, one could later be sent to
    /// another account's provider.
    pub async fn forget_later(&self, accounts: Vec<i64>) -> Result<()> {
        self.db
            .write(move |c| put(c, FORGET, &json!(accounts)))
            .await
    }

    /// Do what [`Core::forget_later`] noted. Call it after every start.
    pub async fn forget_noted(&self) -> Result<()> {
        let Some(accounts) = self.db.read(|c| get::<Vec<i64>>(c, FORGET)).await? else {
            return Ok(());
        };
        let credentials = self.credentials().clone();
        tokio::task::spawn_blocking(move || {
            for account in accounts {
                for slot in [
                    Slot::Password,
                    Slot::RefreshToken,
                    Slot::AccessToken,
                    Slot::CaldavPassword,
                    Slot::CarddavPassword,
                ] {
                    credentials.delete_key(&slot_key(account, &slot))?;
                }
            }
            // The server has replaced it by now.
            credentials.delete_key(&slot_key(0, &Slot::ZoomRefreshToken))
        })
        .await
        .map_err(|e| CoreError::Other(e.to_string()))??;
        self.db
            .write(|c| {
                c.execute("DELETE FROM app_settings WHERE key = ?1", [FORGET])?;
                Ok(())
            })
            .await
    }

    /// Moves to tell the server to discard.
    pub async fn moves_given_up(&self) -> Result<Vec<String>> {
        self.db
            .read(|c| Ok(get(c, GIVEN_UP)?.unwrap_or_default()))
            .await
    }

    /// The server discarded a move.
    pub async fn forget_move(&self, id: &str) -> Result<()> {
        let id = id.to_owned();
        self.db
            .write(move |conn| {
                let tx = conn.transaction()?;
                let mut moves: Vec<String> = get(&tx, GIVEN_UP)?.unwrap_or_default();
                moves.retain(|m| *m != id);
                put(&tx, GIVEN_UP, &json!(moves))?;
                tx.commit()?;
                Ok(())
            })
            .await
    }

    async fn run_actions(&self) {
        self.nudge(None, || crate::sync::engine::SyncCmd::RunActions)
            .await;
    }
}

/// Drafts of `now` that the move `open` didn't contain as they are now: written
/// or changed while the server's answer was awaited.
pub fn changed_since(open: &OpenMove, now: &MoveBundle) -> Result<Vec<MovedDraft>> {
    let mut changed = Vec::new();
    for draft in &now.drafts {
        if open.drafts.get(&draft.id) != Some(&digest(draft)?) {
            changed.push(draft.clone());
        }
    }
    Ok(changed)
}

/// `(draft, position in its attachments, path)`.
type DraftFiles = Vec<(i64, usize, String)>;

fn collect(tx: &rusqlite::Transaction<'_>) -> Result<(MoveBundle, DraftFiles)> {
    let settings = repo::settings::get(tx)?;
    let extras = collect_extras(tx, &settings, Map::new())?;
    let mut accounts = Vec::new();
    for mut row in rows(tx, "SELECT * FROM accounts ORDER BY id", [])? {
        let id = row
            .remove("id")
            .and_then(|v| v.as_i64())
            .ok_or_else(|| CoreError::Other("an account without an id".into()))?;
        row.remove("sync_state");
        let email = row["email"].as_str().unwrap_or_default().to_owned();
        let connection = |table: &str| -> Result<Option<Row>> {
            let sql = format!("SELECT * FROM {table} WHERE account_id = ?1");
            Ok(rows(tx, &sql, [id])?.pop().map(|mut row| {
                for state in ["account_id", "last_error", "last_synced_at"] {
                    row.remove(state);
                }
                row
            }))
        };
        let mut calendars = rows(
            tx,
            "SELECT * FROM calendars WHERE account_id = ?1 ORDER BY id",
            [id],
        )?;
        for calendar in &mut calendars {
            // Without a position the server reads each calendar from the start.
            for state in ["id", "account_id", "ctag", "sync_token", "last_synced_at"] {
                calendar.remove(state);
            }
        }
        let prefs = extras
            .accounts
            .get(&email.trim().to_lowercase())
            .map(object)
            .transpose()?
            .unwrap_or_default();
        accounts.push(MovedAccount {
            id,
            email,
            row,
            prefs,
            calendar_off: repo::caldav::was_disconnected(tx, id)?,
            calendar: connection("caldav_config")?,
            contacts: connection("carddav_config")?,
            calendars,
        });
    }
    let mut all = object(&settings)?;
    all.retain(|name, _| {
        WRITING_STYLE.contains(&name.as_str())
            || ![DEVICE_SETTINGS, SECRET_SETTINGS, NEVER_EXPORT]
                .concat()
                .contains(&name.as_str())
    });
    let mut files = DraftFiles::new();
    Ok((
        MoveBundle {
            accounts,
            oauth_clients: BTreeMap::new(),
            settings: all,
            zoom_app: crate::zoom::signed_in_app(tx)?,
            zoom_changes: rows(
                tx,
                "SELECT meeting, topic, agenda, start_ms, end_ms, deleted FROM zoom_changes
                 ORDER BY meeting",
                [],
            )?,
            snippets: extras.snippets.iter().map(object).collect::<Result<_>>()?,
            labels: extras.labels.iter().map(object).collect::<Result<_>>()?,
            tabs: extras.splits.iter().map(object).collect::<Result<_>>()?,
            marks: marks(tx)?,
            drafts: drafts(tx, &mut files)?,
        },
        files,
    ))
}

fn object<T: Serialize>(value: &T) -> Result<Row> {
    match serde_json::to_value(value)? {
        Value::Object(map) => Ok(map),
        _ => Err(CoreError::Other("not an object".into())),
    }
}

/// What is attached to messages the server will find by their Message-ID.
fn marks(tx: &Connection) -> Result<Vec<MessageMark>> {
    let mut marks = Vec::new();
    let mut add = |sql: &str, mark: &dyn Fn(Value) -> Option<Mark>| -> Result<()> {
        for row in rows(tx, sql, [])? {
            let (Some(account), Some(message_id), Some(mark)) = (
                row["account"].as_i64(),
                row["message_id"].as_str().filter(|id| !id.is_empty()),
                mark(row["value"].clone()),
            ) else {
                continue;
            };
            marks.push(MessageMark {
                account,
                message_id: message_id.to_owned(),
                mark,
            });
        }
        Ok(())
    };
    // A conversation is named by its newest message.
    let newest = |value: &str, from: &str| {
        format!(
            "SELECT t.account_id AS account, {value} AS value,
                    (SELECT m.message_id FROM messages m
                     WHERE m.thread_id = t.id AND m.is_draft = 0 AND m.message_id IS NOT NULL
                     ORDER BY m.date DESC, m.id DESC LIMIT 1) AS message_id
             FROM threads t {from} ORDER BY t.id"
        )
    };
    add(
        &newest("s.wake_at", "JOIN snoozes s ON s.thread_id = t.id"),
        &|v| {
            Some(Mark::Snoozed {
                wake_at: v.as_i64()?,
            })
        },
    )?;
    add(
        &newest("t.tab_override", "WHERE t.tab_override IS NOT NULL"),
        &|v| {
            Some(Mark::InTab {
                tab: v.as_str()?.to_owned(),
            })
        },
    )?;
    add(
        "SELECT m.account_id AS account, f.remind_at AS value, m.message_id
         FROM follow_ups f JOIN messages m ON m.id = f.message_id
         WHERE f.fired_at IS NULL AND m.is_draft = 0 ORDER BY m.id",
        &|v| {
            Some(Mark::FollowUp {
                remind_at: v.as_i64()?,
            })
        },
    )?;
    add(
        "SELECT m.account_id AS account, l.label_id AS value, m.message_id
         FROM message_labels l JOIN messages m ON m.id = l.message_id
         JOIN labels n ON n.id = l.label_id
         WHERE n.is_auto = 0 AND m.is_draft = 0 ORDER BY m.id, l.label_id",
        &|v| Some(Mark::Labeled { label: v.as_i64()? }),
    )?;
    Ok(marks)
}

/// Drafts written here. One that only lies in the provider's Drafts folder
/// reaches the server from there.
fn drafts(tx: &Connection, files: &mut DraftFiles) -> Result<Vec<MovedDraft>> {
    let ids: Vec<(i64, Option<String>)> = tx
        .prepare(
            "SELECT m.id, m.message_id FROM messages m JOIN drafts_meta d ON d.message_id = m.id
             WHERE m.is_draft = 1 ORDER BY m.id",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut drafts = Vec::with_capacity(ids.len());
    for (id, message_id) in ids {
        let draft = crate::load_draft(tx, id)?;
        let mut references: Vec<String> = Vec::new();
        if let Some(parent) = draft.in_reply_to_message_id {
            references = tx
                .prepare("SELECT ref_message_id FROM message_refs WHERE message_id = ?1")?
                .query_map([parent], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            references.extend(
                tx.query_row(
                    "SELECT message_id FROM messages WHERE id = ?1",
                    [parent],
                    |r| r.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten(),
            );
        }
        let send: Option<(String, Option<i64>, bool)> = tx
            .query_row(
                "SELECT state, not_before, send_phase IS NOT NULL FROM pending_actions
                 WHERE kind = 'send' AND message_id = ?1
                   AND (state = 'pending' OR send_phase IS NOT NULL)
                 ORDER BY id DESC LIMIT 1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let scheduled = match &send {
            Some((state, at, false)) if state == "pending" => Some(Scheduled {
                send_at: at.unwrap_or(0),
                follow_up_at: tx
                    .query_row(
                        "SELECT remind_at FROM follow_ups WHERE message_id = ?1",
                        [id],
                        |r| r.get(0),
                    )
                    .optional()?,
            }),
            _ => None,
        };
        let mut args = object(&draft)?;
        for name in ["draftId", "inReplyToMessageId", "attachments"] {
            args.remove(name);
        }
        let mut attachments = Vec::new();
        for (i, file) in draft.attachments.into_iter().enumerate() {
            files.push((id, i, file.file_path));
            attachments.push(BlobFile {
                // Filled in once the file was read.
                blob: BlobId::from_digest(&[0; 32]),
                filename: file.filename,
                mime_type: None,
            });
        }
        drafts.push(MovedDraft {
            id,
            args,
            message_id,
            references,
            attachments,
            unconfirmed: send.is_some_and(|(_, _, begun)| begun),
            scheduled,
        });
    }
    Ok(drafts)
}

/// Accounts whose sign-in works only with this computer's app registration.
pub fn needs_sign_in(
    bundle: &MoveBundle,
    server: impl Fn(Provider) -> Option<String>,
) -> Vec<String> {
    bundle
        .accounts
        .iter()
        .filter(|a| {
            a.row.get("auth_kind").and_then(Value::as_str) == Some(AuthKind::Oauth2.as_str())
        })
        .filter(|a| {
            let provider = a.row.get("provider").and_then(Value::as_str);
            let here = provider.and_then(|p| bundle.oauth_clients.get(p));
            let there = provider.map(Provider::from_str).and_then(&server);
            here.is_none() || here != there.as_ref()
        })
        .map(|a| a.email.clone())
        .collect()
}
