//! The server's side of a move. Uploads only wait here; `commit` puts
//! everything in place in one transaction, scheduled messages included, so the
//! server owns either all of a move or nothing of it.
//!
//! The caller lets one of these run at a time.

use super::local::needs_sign_in;
use super::{Row, digest, secrets_proof};
use crate::accounts::credentials::{Slot, slot_key};
use crate::db::repo;
use crate::error::{CoreError, Result};
use crate::models::{DraftAttachmentIn, Provider, SaveDraftArgs, Settings, now_ms};
use crate::settings_transfer::{AccountPrefs, Extras, apply_extras};
use crate::{Core, route};
use comail_protocol::error::{ApiError, ErrorCode};
use comail_protocol::moving::{
    Mark, MoveBegin, MoveBundle, MoveCommit, MoveReceipt, MoveSecrets, MoveState, MoveStatus,
};
use comail_protocol::secret::Secret;
use rusqlite::{Connection, OptionalExtension, Transaction, params, params_from_iter};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

/// An open move is forgotten after this long, like its uploaded files.
const KEEP_OPEN_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug)]
pub enum MoveError {
    Refused(ApiError),
    Failed(CoreError),
}

impl From<CoreError> for MoveError {
    fn from(e: CoreError) -> Self {
        MoveError::Failed(e)
    }
}

impl From<rusqlite::Error> for MoveError {
    fn from(e: rusqlite::Error) -> Self {
        MoveError::Failed(e.into())
    }
}

fn refused(code: ErrorCode, message: &str) -> MoveError {
    MoveError::Refused(ApiError::new(code, message))
}

type Answer = std::result::Result<MoveStatus, MoveError>;

/// What a commit made, for the steps after it and for `abandon`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Made {
    /// Accounts the move added.
    accounts: Vec<i64>,
    /// Scheduled drafts: their ids on the computer and here.
    sends: BTreeMap<i64, i64>,
    /// Staged secrets and the names they get. Empty once they are in place.
    secrets: BTreeMap<String, String>,
    #[serde(default)]
    already_sent: Vec<i64>,
}

struct Stored {
    state: MoveState,
    bundle: Option<String>,
    /// Names of the secrets waiting under [`staged`] names.
    secrets: Vec<String>,
    begun_at: i64,
    made: Made,
}

fn staged(id: &str, name: &str) -> String {
    format!("move/{id}/{name}")
}

fn state_name(state: MoveState) -> &'static str {
    match state {
        MoveState::Open => "open",
        MoveState::Committed => "committed",
        MoveState::Cancelled => "cancelled",
    }
}

fn load(conn: &Connection, id: &str) -> Result<Option<Stored>> {
    let row: Option<(String, Option<String>, String, i64, String)> = conn
        .query_row(
            "SELECT state, bundle, secrets, begun_at, made FROM moves WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    row.map(|(state, bundle, secrets, begun_at, made)| {
        Ok(Stored {
            state: match state.as_str() {
                "open" => MoveState::Open,
                "committed" => MoveState::Committed,
                _ => MoveState::Cancelled,
            },
            bundle,
            secrets: serde_json::from_str(&secrets)?,
            begun_at,
            made: serde_json::from_str(&made)?,
        })
    })
    .transpose()
}

impl Core {
    /// Answer `POST /v1/move`.
    pub async fn move_begin(&self, begin: MoveBegin) -> Answer {
        if begin.id.is_empty() || begin.id.len() > 64 {
            return Err(refused(ErrorCode::Invalid, "not a move id"));
        }
        self.expire_moves(now_ms() - KEEP_OPEN_MS, Some(&begin.id))
            .await?;
        let id = begin.id.clone();
        self.db
            .write(move |conn| {
                conn.execute(
                    "INSERT OR IGNORE INTO moves (id, computer, begun_at) VALUES (?1, ?2, ?3)",
                    params![begin.id, begin.computer_name, now_ms()],
                )?;
                Ok(())
            })
            .await?;
        self.move_status(&id).await
    }

    /// Answer `GET /v1/move/{id}`.
    pub async fn move_status(&self, id: &str) -> Answer {
        let stored = self.stored_move(id).await?;
        let receipt = match stored.state {
            MoveState::Open => self.receipt(id, &stored).await?,
            _ => MoveReceipt::default(),
        };
        Ok(MoveStatus {
            id: id.to_owned(),
            state: stored.state,
            receipt,
            already_sent: stored.made.already_sent,
        })
    }

    async fn stored_move(&self, id: &str) -> std::result::Result<Stored, MoveError> {
        let key = id.to_owned();
        self.db
            .read(move |c| load(c, &key))
            .await?
            .ok_or_else(|| refused(ErrorCode::NotFound, "no such move"))
    }

    async fn open_only(&self, id: &str) -> std::result::Result<Stored, MoveError> {
        let stored = self.stored_move(id).await?;
        match stored.state {
            MoveState::Open => Ok(stored),
            _ => Err(refused(ErrorCode::WrongState, "the move is over")),
        }
    }

    /// Answer `PUT /v1/move/{id}/bundle`.
    pub async fn move_bundle(&self, id: &str, bundle: MoveBundle) -> Answer {
        self.open_only(id).await?;
        let text = serde_json::to_string(&bundle).map_err(CoreError::from)?;
        let key = id.to_owned();
        self.db
            .write(move |conn| {
                conn.execute(
                    "UPDATE moves SET bundle = ?2 WHERE id = ?1 AND state = 'open'",
                    [key, text],
                )?;
                Ok(())
            })
            .await?;
        self.move_status(id).await
    }

    /// Answer `PUT /v1/move/{id}/secrets`.
    pub async fn move_secrets(&self, id: &str, secrets: MoveSecrets) -> Answer {
        let stored = self.open_only(id).await?;
        self.drop_staged(id, &stored.secrets).await?;
        let mut names: Vec<String> = secrets.values.keys().cloned().collect();
        names.push("nonce".into());
        // Their names first: none is ever left behind unknown.
        let (key, list) = (id.to_owned(), json!(names).to_string());
        self.db
            .write(move |conn| {
                conn.execute(
                    "UPDATE moves SET secrets = ?2 WHERE id = ?1 AND state = 'open'",
                    [key, list],
                )?;
                Ok(())
            })
            .await?;
        let mut values: Vec<(String, Secret)> = secrets
            .values
            .into_iter()
            .map(|(name, value)| (staged(id, &name), value))
            .collect();
        values.push((staged(id, "nonce"), secrets.nonce));
        self.with_credentials(move |credentials| {
            for (key, value) in values {
                credentials.store_key(&key, value.expose())?;
            }
            Ok(())
        })
        .await?;
        self.move_status(id).await
    }

    async fn with_credentials<T: Send + 'static>(
        &self,
        work: impl FnOnce(crate::accounts::credentials::Credentials) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let credentials = self.credentials().clone();
        tokio::task::spawn_blocking(move || work(credentials))
            .await
            .map_err(|e| CoreError::Other(e.to_string()))?
    }

    async fn drop_staged(&self, id: &str, names: &[String]) -> Result<()> {
        let keys: Vec<String> = names.iter().map(|n| staged(id, n)).collect();
        self.with_credentials(move |credentials| {
            for key in keys {
                credentials.delete_key(&key)?;
            }
            Ok(())
        })
        .await
    }

    /// Read the staged secrets back.
    async fn staged_secrets(
        &self,
        id: &str,
        names: &[String],
    ) -> Result<Option<(Secret, BTreeMap<String, Secret>)>> {
        let names: Vec<(String, String)> =
            names.iter().map(|n| (n.clone(), staged(id, n))).collect();
        self.with_credentials(move |credentials| {
            let mut values = BTreeMap::new();
            for (name, key) in names {
                let Some(value) = credentials.load_key(&key)? else {
                    return Ok(None);
                };
                values.insert(name, Secret::new(value));
            }
            Ok(values.remove("nonce").map(|nonce| (nonce, values)))
        })
        .await
    }

    async fn receipt(&self, id: &str, stored: &Stored) -> Result<MoveReceipt> {
        let mut receipt = MoveReceipt::default();
        if let Some((nonce, values)) = self.staged_secrets(id, &stored.secrets).await? {
            receipt.secrets_proof = Some(secrets_proof(&nonce, &values)?);
        }
        let Some(text) = &stored.bundle else {
            return Ok(receipt);
        };
        let bundle: MoveBundle = serde_json::from_str(text)?;
        receipt.bundle_digest = Some(digest(&bundle)?);
        for file in bundle.drafts.iter().flat_map(|d| &d.attachments) {
            let name = file.blob.as_str().to_owned();
            if !receipt.missing_blobs.contains(&name) && !self.has_blob(&file.blob).await {
                receipt.missing_blobs.push(name);
            }
        }
        receipt.needs_sign_in = self.moved_sign_ins(&bundle);
        Ok(receipt)
    }

    /// The computer's sign-ins that don't work here. A server without an app
    /// registration of its own takes over the computer's.
    fn moved_sign_ins(&self, bundle: &MoveBundle) -> Vec<String> {
        needs_sign_in(bundle, |provider| {
            let own = self.tokens.oauth().resolve_credentials(provider);
            own.map(|(id, _)| id).ok().or_else(|| {
                let name = match provider {
                    Provider::Gmail => "googleClientId",
                    Provider::Microsoft => "msClientId",
                    _ => return None,
                };
                let id = bundle.settings.get(name)?.as_str()?.trim();
                (!id.is_empty()).then(|| id.to_owned())
            })
        })
    }

    /// Answer `POST /v1/move/{id}/commit`. Repeating it is harmless.
    pub async fn move_commit(&self, id: &str, commit: MoveCommit) -> Answer {
        let stored = self.stored_move(id).await?;
        match stored.state {
            MoveState::Cancelled => {
                return Err(refused(ErrorCode::WrongState, "the move was cancelled"));
            }
            MoveState::Open => {
                let receipt = self.receipt(id, &stored).await?;
                if receipt.bundle_digest.as_ref() != Some(&commit.bundle_digest)
                    || receipt.secrets_proof.as_ref() != Some(&commit.secrets_proof)
                    || !receipt.missing_blobs.is_empty()
                {
                    return Err(refused(ErrorCode::WrongState, "the upload is incomplete"));
                }
                self.take_over(id, &stored, receipt.needs_sign_in).await?;
            }
            MoveState::Committed => {}
        }
        self.finish_moves(true).await?;
        self.move_status(id).await
    }

    async fn take_over(
        &self,
        id: &str,
        stored: &Stored,
        sign_in: Vec<String>,
    ) -> std::result::Result<(), MoveError> {
        let text = stored.bundle.as_deref().unwrap_or_default();
        let bundle: MoveBundle = serde_json::from_str(text).map_err(CoreError::from)?;
        // Read before the transaction: files are encrypted by name.
        let paths = bundle
            .drafts
            .iter()
            .flat_map(|d| &d.attachments)
            .map(|f| {
                let path = self.blob_path(&f.blob).to_string_lossy().into_owned();
                (f.blob.as_str().to_owned(), path)
            })
            .collect();
        let oauth_secrets = match self.staged_secrets(id, &stored.secrets).await? {
            Some((_, values)) => values
                .into_iter()
                .filter(|(name, _)| name.starts_with("setting:"))
                .collect(),
            None => BTreeMap::new(),
        };
        let taking = Taking {
            id: id.to_owned(),
            bundle,
            sign_in,
            paths,
            setting_secrets: oauth_secrets,
            secrets: stored.secrets.clone(),
        };
        self.db
            .write(move |conn| {
                conn.pragma_update(None, "synchronous", "FULL")?;
                let result = (|| {
                    let tx = conn.transaction()?;
                    take(&tx, taking)?;
                    tx.commit()?;
                    Ok(())
                })();
                conn.pragma_update(None, "synchronous", "NORMAL")?;
                result
            })
            .await?;
        Ok(())
    }

    /// The part of a commit outside the database: put the secrets in their
    /// places and `start` the new accounts. Runs again after a crash, before
    /// all accounts start.
    pub(crate) async fn finish_moves(&self, start: bool) -> Result<()> {
        let unfinished: Vec<String> =
            self.db
                .read(|c| {
                    Ok(c.prepare(
                        "SELECT id FROM moves WHERE state = 'committed' AND secrets <> '[]'",
                    )?
                    .query_map([], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?)
                })
                .await?;
        for id in unfinished {
            let key = id.clone();
            let Some(stored) = self.db.read(move |c| load(c, &key)).await? else {
                continue;
            };
            let places: Vec<(String, String)> = stored
                .made
                .secrets
                .iter()
                .map(|(from, to)| (staged(&id, from), to.clone()))
                .collect();
            self.with_credentials(move |credentials| {
                for (from, to) in places {
                    if let Some(value) = credentials.load_key(&from)? {
                        credentials.store_key(&to, &value)?;
                    }
                }
                Ok(())
            })
            .await?;
            self.drop_staged(&id, &stored.secrets).await?;
            self.db
                .write(move |conn| {
                    conn.execute("UPDATE moves SET secrets = '[]' WHERE id = ?1", [id])?;
                    Ok(())
                })
                .await?;
            let settings = self.get_settings().await?;
            self.apply_oauth_settings(&settings);
            if start {
                self.start_accounts(&stored.made.accounts).await?;
            }
        }
        Ok(())
    }

    /// Answer `POST /v1/move/{id}/cancel`. An unknown id is cancelled too, in
    /// case its `POST /v1/move` is still on the way.
    pub async fn move_cancel(&self, id: &str) -> Answer {
        let key = id.to_owned();
        let stored = self.db.read(move |c| load(c, &key)).await?;
        if stored
            .as_ref()
            .is_some_and(|m| m.state == MoveState::Committed)
        {
            return Err(refused(ErrorCode::WrongState, "the move is committed"));
        }
        self.close_move(id, stored, Vec::new()).await?;
        self.move_status(id).await
    }

    async fn close_move(
        &self,
        id: &str,
        stored: Option<Stored>,
        already_sent: Vec<i64>,
    ) -> Result<()> {
        if let Some(stored) = &stored {
            self.drop_staged(id, &stored.secrets).await?;
        }
        let made = Made {
            already_sent,
            ..stored.map(|s| s.made).unwrap_or_default()
        };
        let (key, made) = (id.to_owned(), serde_json::to_string(&made)?);
        self.db
            .write(move |conn| {
                conn.execute(
                    "INSERT INTO moves (id, computer, begun_at, state, made)
                     VALUES (?1, '', ?2, ?3, ?4)
                     ON CONFLICT DO UPDATE SET state = excluded.state, made = excluded.made,
                                               bundle = NULL, secrets = '[]'",
                    params![key, now_ms(), state_name(MoveState::Cancelled), made],
                )?;
                Ok(())
            })
            .await
    }

    /// Answer `POST /v1/move/{id}/abandon`.
    pub async fn move_abandon(&self, id: &str) -> Answer {
        let key = id.to_owned();
        let stored = self.db.read(move |c| load(c, &key)).await?;
        let Some(stored) = stored.filter(|m| m.state != MoveState::Cancelled) else {
            // Unknown, or done before.
            return match self.move_status(id).await {
                Err(MoveError::Refused(_)) => self.move_cancel(id).await,
                answer => answer,
            };
        };
        let made = stored.made.clone();
        let key = id.to_owned();
        let already_sent: Vec<i64> = self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;
                // What an interrupted attempt found counts: the messages may be
                // gone by now.
                let mut sent = made.already_sent.clone();
                for (local, draft) in made.sends.clone() {
                    let waiting: Option<i64> = tx
                        .query_row(
                            "SELECT id FROM pending_actions WHERE kind = 'send' AND message_id = ?1
                               AND state IN ('pending', 'inflight') AND send_phase IS NULL",
                            [draft],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let begun: bool = tx.query_row(
                        "SELECT EXISTS (SELECT 1 FROM pending_actions WHERE kind = 'send'
                             AND message_id = ?1 AND (state = 'done' OR send_phase IS NOT NULL))
                         OR EXISTS (SELECT 1 FROM messages WHERE id = ?1 AND is_draft = 0)",
                        [draft],
                        |r| r.get(0),
                    )?;
                    let stopped = match waiting {
                        Some(action) => repo::actions::try_cancel(&tx, action)?,
                        None => true,
                    };
                    if (begun || !stopped) && !sent.contains(&local) {
                        sent.push(local);
                    }
                }
                let made = Made {
                    already_sent: sent.clone(),
                    ..made
                };
                tx.execute(
                    "UPDATE moves SET made = ?2 WHERE id = ?1",
                    [key, serde_json::to_string(&made)?],
                )?;
                tx.commit()?;
                Ok(sent)
            })
            .await?;
        let accounts = stored.made.accounts.clone();
        for account in accounts {
            self.remove_account(account).await?;
        }
        self.close_move(id, Some(stored), already_sent).await?;
        self.move_status(id).await
    }

    /// Forget open moves begun before `before`, and every other one when
    /// `keep` begins.
    pub async fn expire_moves(&self, before: i64, keep: Option<&str>) -> Result<()> {
        let keep = keep.map(str::to_owned);
        let old: Vec<String> = self
            .db
            .read(move |c| {
                Ok(c.prepare(
                    "SELECT id FROM moves WHERE state = 'open'
                       AND (begun_at < ?1 OR (?2 IS NOT NULL AND id <> ?2))",
                )?
                .query_map(params![before, keep], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?)
            })
            .await?;
        for id in old {
            let key = id.clone();
            let stored = self.db.read(move |c| load(c, &key)).await?;
            self.close_move(&id, stored, Vec::new()).await?;
        }
        Ok(())
    }
}

struct Taking {
    id: String,
    bundle: MoveBundle,
    sign_in: Vec<String>,
    /// Blob id to path.
    paths: HashMap<String, String>,
    setting_secrets: BTreeMap<String, Secret>,
    secrets: Vec<String>,
}

/// Put a move in place. All or nothing.
fn take(tx: &Transaction<'_>, taking: Taking) -> Result<()> {
    let Taking {
        id,
        bundle,
        sign_in,
        paths,
        setting_secrets,
        secrets,
    } = taking;
    let mut made = Made::default();

    // The computer's account ids, and the ids here.
    let mut accounts: HashMap<i64, i64> = HashMap::new();
    for account in &bundle.accounts {
        let known: Option<i64> = tx
            .query_row(
                "SELECT id FROM accounts WHERE lower(email) = lower(?1)",
                [account.email.trim()],
                |r| r.get(0),
            )
            .optional()?;
        let new = known.is_none();
        let here = match known {
            Some(id) => id,
            None => {
                insert(tx, "accounts", &account.row, &[])?;
                tx.last_insert_rowid()
            }
        };
        accounts.insert(account.id, here);
        if new {
            made.accounts.push(here);
            if account.calendar_off {
                repo::caldav::set_disconnected(tx, here, true)?;
            }
            let has = |slot: Slot| secrets.contains(&slot_key(account.id, &slot));
            let signed_in = !sign_in.contains(&account.email)
                && (has(Slot::Password) || has(Slot::RefreshToken));
            if !signed_in {
                tx.execute(
                    "UPDATE accounts SET sync_state = 'needs_reauth' WHERE id = ?1",
                    [here],
                )?;
            }
            for slot in [Slot::Password, Slot::RefreshToken] {
                let name = slot_key(account.id, &slot);
                if signed_in && secrets.contains(&name) {
                    made.secrets.insert(name, slot_key(here, &slot));
                }
            }
        }
        for (table, row, slot) in [
            ("caldav_config", &account.calendar, Slot::CaldavPassword),
            ("carddav_config", &account.contacts, Slot::CarddavPassword),
        ] {
            let Some(row) = row else { continue };
            let there: bool = tx.query_row(
                &format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE account_id = ?1)"),
                [here],
                |r| r.get(0),
            )?;
            if there {
                continue;
            }
            insert(tx, table, row, &[("account_id", here)])?;
            let name = slot_key(account.id, &slot);
            if secrets.contains(&name) {
                made.secrets.insert(name, slot_key(here, &slot));
            }
            if table == "caldav_config" {
                for calendar in &account.calendars {
                    insert(tx, "calendars", calendar, &[("account_id", here)])?;
                }
            }
        }
    }

    let maps = take_settings(tx, &bundle, &setting_secrets, &secrets, &mut made)?;

    for change in &bundle.zoom_changes {
        insert(tx, "zoom_changes", change, &[])?;
    }
    for draft in &bundle.drafts {
        let mut args = draft.args.clone();
        let account = args.get("accountId").and_then(Value::as_i64);
        let Some(account) = account.and_then(|id| accounts.get(&id)) else {
            return Err(CoreError::Other("a draft without an account".into()));
        };
        args.insert("accountId".into(), json!(account));
        args.insert("draftId".into(), Value::Null);
        args.insert("inReplyToMessageId".into(), Value::Null);
        args.insert("attachments".into(), json!([]));
        let args: SaveDraftArgs = serde_json::from_value(Value::Object(args))?;
        let files: Vec<DraftAttachmentIn> = draft
            .attachments
            .iter()
            .map(|f| DraftAttachmentIn {
                file_path: paths.get(f.blob.as_str()).cloned().unwrap_or_default(),
                filename: f.filename.clone(),
            })
            .collect();
        let (new, _, _) = crate::persist_draft(tx, args, &files)?;
        if let Some(message_id) = &draft.message_id {
            // The copy in the provider's Drafts folder is this draft.
            tx.execute(
                "UPDATE messages SET message_id = ?2 WHERE id = ?1",
                params![new, message_id],
            )?;
        }
        if let Some(parent) = draft.references.last() {
            tx.execute(
                "UPDATE drafts_meta SET reply_refs = ?2 WHERE message_id = ?1",
                params![new, serde_json::to_string(&draft.references)?],
            )?;
            later(
                tx,
                &id,
                *account,
                parent,
                &json!({ "kind": "reply", "draft": new }),
            )?;
        }
        if let Some(send) = &draft.scheduled {
            let (_, _, at) = repo::actions::queue_send(tx, new, send.send_at)?;
            if let Some(remind) = send.follow_up_at {
                repo::follow_ups::set(tx, new, remind.max(at))?;
            }
            made.sends.insert(draft.id, new);
        } else if draft.unconfirmed {
            let (action, _, _) = repo::actions::queue_send(tx, new, now_ms())?;
            tx.execute(
                "UPDATE pending_actions SET state = 'failed', finished_at = ?2,
                        send_phase = 'dispatching', last_error = 'Delivery could not be confirmed.'
                 WHERE id = ?1",
                params![action, now_ms()],
            )?;
        }
    }

    for mark in &bundle.marks {
        let Some(account) = accounts.get(&mark.account) else {
            continue;
        };
        let value = match &mark.mark {
            Mark::Labeled { label } => match maps.labels.get(label) {
                Some(label) => serde_json::to_value(Mark::Labeled { label: *label })?,
                None => continue,
            },
            Mark::InTab { tab } => match maps.tab(tab) {
                Some(tab) => serde_json::to_value(Mark::InTab { tab })?,
                None => continue,
            },
            other => serde_json::to_value(other)?,
        };
        later(tx, &id, *account, &mark.message_id, &value)?;
    }

    tx.execute(
        "UPDATE moves SET state = 'committed', bundle = NULL, made = ?2 WHERE id = ?1",
        params![id, serde_json::to_string(&made)?],
    )?;
    Ok(())
}

struct Maps {
    labels: HashMap<i64, i64>,
    splits: HashMap<i64, i64>,
}

impl Maps {
    fn tab(&self, key: &str) -> Option<String> {
        let map = |prefix: &str, ids: &HashMap<i64, i64>| {
            let id: i64 = key.strip_prefix(prefix)?.parse().ok()?;
            Some(format!("{prefix}{}", ids.get(&id)?))
        };
        match key {
            "important" | "other" => Some(key.to_owned()),
            _ => map("label:", &self.labels).or_else(|| map("split:", &self.splits)),
        }
    }
}

/// Settings nobody changed here take the computer's value; what was set here
/// stays. Labels, tabs and snippets are added by name.
fn take_settings(
    tx: &Transaction<'_>,
    bundle: &MoveBundle,
    setting_secrets: &BTreeMap<String, Secret>,
    secrets: &[String],
    made: &mut Made,
) -> Result<Maps> {
    let current = repo::settings::get(tx)?;
    let mut merged = serde_json::to_value(&current)?;
    let default = serde_json::to_value(Settings::default())?;
    let untouched = |name: &str| merged_is_default(&merged, &default, name);
    let ai_is_new = default
        .as_object()
        .into_iter()
        .flat_map(|map| map.keys())
        .filter(|name| crate::settings_transfer::in_ai_section(name))
        .all(|name| untouched(name));
    let rules_are_new = untouched("aiAutomationRules");
    let tabs_are_new = untouched("notificationTabs");
    let taken: Vec<(String, Value)> = bundle
        .settings
        .iter()
        .filter(|(name, _)| merged.get(name.as_str()).is_some() && untouched(name))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    // An app registration is its id and secret together.
    let registration: Vec<(String, Value)> = [
        ("googleClientId", "googleClientSecret"),
        ("msClientId", "msClientSecret"),
    ]
    .into_iter()
    .filter(|(id, _)| untouched(id))
    .filter_map(|(_, name)| {
        let secret = setting_secrets.get(&format!("setting:{name}"))?;
        Some((name.to_owned(), json!(secret.expose())))
    })
    .collect();
    for (name, value) in taken.into_iter().chain(registration) {
        merged[name] = value;
    }
    let mut merged: Settings = serde_json::from_value(merged)
        .map_err(|_| CoreError::Other("settings of another version".into()))?;

    let list = |rows: &[Row]| Value::Array(rows.iter().cloned().map(Value::Object).collect());
    let mut prefs = BTreeMap::new();
    for account in &bundle.accounts {
        let value: AccountPrefs = serde_json::from_value(Value::Object(account.prefs.clone()))?;
        let here = made.accounts.iter().any(|id| {
            tx.query_row(
                "SELECT lower(email) = lower(?2) FROM accounts WHERE id = ?1",
                params![id, account.email.trim()],
                |r| r.get(0),
            )
            .unwrap_or(false)
        });
        if here {
            prefs.insert(account.email.trim().to_lowercase(), value);
        }
    }
    let extras = Extras {
        snippets: serde_json::from_value(list(&bundle.snippets))?,
        labels: serde_json::from_value(list(&bundle.labels))?,
        splits: serde_json::from_value(list(&bundle.tabs))?,
        accounts: prefs,
        ..Extras::default()
    };
    let rules: Vec<String> = match rules_are_new {
        true => merged
            .ai_automation_rules
            .iter()
            .map(|r| r.id.clone())
            .collect(),
        false => Vec::new(),
    };
    let applied = apply_extras(tx, &extras, &mut merged, &rules, tabs_are_new)?;
    repo::settings::set(tx, &merged)?;

    // Zoom's sign-in belongs to the app it was made with.
    let zoom = slot_key(0, &Slot::ZoomRefreshToken);
    let same_app = bundle.settings.get("zoomClientId") == Some(&json!(merged.zoom_client_id));
    if let Some(app) = bundle.zoom_app.as_deref()
        && same_app
        && secrets.contains(&zoom)
        && crate::zoom::signed_in_app(tx)?.is_none()
    {
        crate::zoom::set_signed_in_app(tx, Some(app))?;
        made.secrets.insert(zoom.clone(), zoom.clone());
    }
    // A key belongs to the address it was entered for, so keys come only with
    // the settings that go with them.
    for name in secrets {
        let app = name.starts_with("0:") && *name != zoom;
        let wanted = match name.starts_with("0:webhook_token:") {
            true => rules_are_new,
            false => ai_is_new,
        };
        if app && wanted {
            made.secrets.insert(name.clone(), name.clone());
        }
    }
    Ok(Maps {
        labels: applied.label_map,
        splits: applied.split_map,
    })
}

fn merged_is_default(merged: &Value, default: &Value, name: &str) -> bool {
    merged.get(name) == default.get(name)
}

/// Insert a row made elsewhere: only columns this version has.
fn insert(tx: &Transaction<'_>, table: &str, row: &Row, own: &[(&str, i64)]) -> Result<()> {
    let known: Vec<String> = tx
        .prepare("SELECT name FROM pragma_table_info(?1)")?
        .query_map([table], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut names = Vec::new();
    let mut values: Vec<rusqlite::types::Value> = Vec::new();
    for (name, value) in row {
        let reserved = name == "id" || name == "sync_state" || own.iter().any(|(n, _)| n == name);
        if reserved || !known.contains(name) {
            continue;
        }
        names.push(name.as_str());
        values.push(match value {
            Value::Null => rusqlite::types::Value::Null,
            Value::Bool(b) => i64::from(*b).into(),
            Value::Number(n) => match n.as_i64() {
                Some(n) => n.into(),
                None => n.as_f64().unwrap_or_default().into(),
            },
            Value::String(s) => s.clone().into(),
            other => other.to_string().into(),
        });
    }
    for (name, value) in own {
        names.push(name);
        values.push((*value).into());
    }
    let marks = vec!["?"; names.len()].join(", ");
    tx.execute(
        &format!(
            "INSERT INTO {table} ({}) VALUES ({marks})",
            names.join(", ")
        ),
        params_from_iter(values),
    )?;
    Ok(())
}

/// Remember something for when the message `message_id` arrives.
fn later(
    tx: &Transaction<'_>,
    id: &str,
    account: i64,
    message_id: &str,
    mark: &Value,
) -> Result<()> {
    tx.execute(
        "INSERT INTO moved_marks (move, account_id, message_id, mark) VALUES (?1, ?2, ?3, ?4)",
        params![id, account, message_id, mark.to_string()],
    )?;
    Ok(())
}

/// Apply what waited for messages that have arrived by now. Returns the
/// conversations it changed.
pub fn apply_marks(conn: &mut Connection, now: i64) -> Result<Vec<i64>> {
    let tx = conn.transaction()?;
    let found: Vec<(i64, i64, i64, i64, String)> = tx
        .prepare_cached(
            "SELECT k.id, m.id, m.thread_id, m.account_id, k.mark
             FROM moved_marks k JOIN messages m
               ON m.account_id = k.account_id AND m.message_id = k.message_id
             WHERE m.is_draft = 0 AND m.thread_id IS NOT NULL
             GROUP BY k.id LIMIT 500",
        )?
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut threads = Vec::new();
    for (id, message, thread, account, text) in found {
        let value: Value = serde_json::from_str(&text)?;
        if value["kind"] == "reply" {
            if let Some(draft) = value["draft"].as_i64() {
                join_conversation(&tx, draft, message, thread)?;
            }
        } else {
            match serde_json::from_value::<Mark>(value)? {
                // One that is already over leaves the conversation in the inbox.
                Mark::Snoozed { wake_at } if wake_at > now => {
                    repo::snoozes::set(&tx, thread, account, wake_at, None)?;
                }
                Mark::Snoozed { .. } => {}
                Mark::FollowUp { remind_at } => {
                    repo::follow_ups::set(&tx, message, remind_at)?;
                }
                Mark::Labeled { label } => {
                    tx.execute(
                        "INSERT OR IGNORE INTO message_labels (message_id, label_id)
                         SELECT ?1, id FROM labels WHERE id = ?2",
                        [message, label],
                    )?;
                }
                Mark::InTab { tab } => {
                    if route::is_movable_tab(&tx, &tab)? {
                        route::move_to_tab(&tx, thread, &tab)?;
                    }
                }
            }
        }
        tx.execute("DELETE FROM moved_marks WHERE id = ?1", [id])?;
        threads.push(thread);
    }
    tx.commit()?;
    threads.sort_unstable();
    threads.dedup();
    Ok(threads)
}

/// A moved reply finds the message it answers.
fn join_conversation(tx: &Transaction<'_>, draft: i64, parent: i64, thread: i64) -> Result<()> {
    let old: Option<Option<i64>> = tx
        .query_row(
            "SELECT m.thread_id FROM messages m JOIN drafts_meta d ON d.message_id = m.id
             WHERE m.id = ?1 AND d.in_reply_to_message_id IS NULL",
            [draft],
            |r| r.get(0),
        )
        .optional()?;
    let Some(old) = old else {
        return Ok(());
    };
    tx.execute(
        "UPDATE drafts_meta SET in_reply_to_message_id = ?2 WHERE message_id = ?1",
        [draft, parent],
    )?;
    tx.execute(
        "UPDATE messages SET thread_id = ?2 WHERE id = ?1",
        [draft, thread],
    )?;
    repo::threads::recompute(tx, thread)?;
    if let Some(old) = old.filter(|old| *old != thread) {
        tx.execute(
            "DELETE FROM threads WHERE id = ?1
               AND NOT EXISTS (SELECT 1 FROM messages WHERE thread_id = ?1)",
            [old],
        )?;
        if tx.changes() == 0 {
            repo::threads::recompute(tx, old)?;
        }
    }
    Ok(())
}
