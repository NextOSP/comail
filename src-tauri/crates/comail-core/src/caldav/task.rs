//! Per-account CalDAV task: an HTTP-only loop separate from the IMAP actor
//! (a slow calendar server must never stall mail sync). Wakes every POLL_SECS
//! or when nudged (local mutation queued, "sync now", scheduler due-check).

use std::time::Duration;

use rusqlite::OptionalExtension;

use tokio::sync::{mpsc, oneshot};

use crate::accounts::credentials::Slot;
use crate::db::Db;
use crate::db::repo;
use crate::error::{CoreError, Result};
use crate::events::EventBus;
use crate::models::{Provider, now_ms};
use crate::oauth::tokens::TokenProvider;

use super::http::{DavAuth, HttpTransport};
use super::sync::sync_account;

const POLL_SECS: u64 = 300;
const MAX_ATTEMPTS: i64 = 8;

#[derive(Clone)]
pub struct CalTaskHandle {
    pub account_id: i64,
    tx: mpsc::UnboundedSender<Option<oneshot::Sender<std::result::Result<(), String>>>>,
}

impl CalTaskHandle {
    pub fn nudge(&self) {
        let _ = self.tx.send(None);
    }

    pub fn sync_now(&self) -> oneshot::Receiver<std::result::Result<(), String>> {
        let (tx, rx) = oneshot::channel();
        let _ = self.tx.send(Some(tx));
        rx
    }
}

pub(crate) fn spawn(
    tasks: &crate::tasks::Tasks,
    db: Db,
    bus: EventBus,
    tokens: TokenProvider,
    account_id: i64,
    staging: crate::files::Staging,
    guard: Option<crate::calendar::outside::Guard>,
) -> CalTaskHandle {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let handle = CalTaskHandle { account_id, tx };
    tasks.spawn_finishing(async move {
        loop {
            let first = tokio::select! {
                request = rx.recv() => match request {
                    Some(request) => request,
                    None => break,
                },
                _ = tokio::time::sleep(Duration::from_secs(POLL_SECS)) => None,
            };
            let mut waiters: Vec<_> = first.into_iter().collect();
            while let Ok(request) = rx.try_recv() {
                waiters.extend(request);
            }
            let cycle = run_cycle(&db, &bus, &tokens, account_id, &staging);
            let outcome = crate::calendar::outside::guarded(guard.clone(), cycle).await;
            if let Err(error) = &outcome {
                tracing::warn!("calendar sync for account {account_id} failed: {error}");
                let detail = match error {
                    CoreError::NeedsReauth => "needs_reauth".into(),
                    e => e.to_string(),
                };
                let _ = db
                    .write(move |conn| {
                        repo::caldav::set_config_error(conn, account_id, Some(&detail))
                    })
                    .await;
            }
            let result = outcome.map_err(|e| e.to_string());
            for waiter in waiters {
                let _ = waiter.send(result.clone());
            }
        }
        tracing::debug!("caldav task for account {account_id} stopped");
    });
    handle
}

/// Resolve the account's transport from its config (Bearer for Google via the
/// OAuth token cache, Basic for generic servers via the keyring).
pub async fn transport_for(
    db: &Db,
    tokens: &TokenProvider,
    account_id: i64,
) -> Result<Option<HttpTransport>> {
    let cfg = db
        .read(move |conn| repo::caldav::get_config(conn, account_id))
        .await?;
    let Some(cfg) = cfg.filter(|c| c.enabled) else {
        return Ok(None);
    };
    let auth = match cfg.kind.as_str() {
        "google" => {
            let token = tokens.access_token(account_id, Provider::Gmail).await?;
            DavAuth::Bearer(token)
        }
        _ => {
            let user = cfg.username.clone().unwrap_or_default();
            let pass = tokens
                .credentials()
                .load_async(account_id, Slot::CaldavPassword)
                .await?;
            DavAuth::Basic(user, pass)
        }
    };
    Ok(Some(HttpTransport::new(auth, &cfg.base_url)?))
}

async fn run_cycle(
    db: &Db,
    bus: &EventBus,
    tokens: &TokenProvider,
    account_id: i64,
    staging: &crate::files::Staging,
) -> Result<()> {
    let cfg = db
        .read(move |conn| repo::caldav::get_config(conn, account_id))
        .await?;
    let Some(cfg) = cfg.filter(|c| c.enabled) else {
        return Ok(());
    };

    // Claim due cal_% actions up front; sync_account's push-dirty pass is
    // what actually performs them (actions are nudges carrying intent).
    let now = now_ms();
    let claimed = db
        .write(move |conn| {
            let tx = conn.transaction()?;
            let due = repo::actions::due_calendar(&tx, account_id, now, 50)?;
            let mut claimed = Vec::new();
            for action in due {
                if repo::actions::try_claim(&tx, action.id)? {
                    claimed.push(action);
                }
            }
            tx.commit()?;
            Ok(claimed)
        })
        .await?;

    let result = if cfg.kind == "microsoft" {
        crate::graphcal::sync_account(db, bus, tokens, account_id).await
    } else {
        match transport_for(db, tokens, account_id).await {
            Ok(Some(transport)) => sync_account(db, bus, &transport, account_id, staging).await,
            Ok(None) => Ok(false),
            Err(error) => Err(error),
        }
    };

    let error = result.as_ref().err().map(ToString::to_string);
    db.write(move |conn| {
        let tx = conn.transaction()?;
        finish_actions(&tx, &claimed, error.as_deref(), now_ms())?;
        if error.is_none() {
            repo::caldav::set_config_error(&tx, account_id, None)?;
        }
        tx.commit()?;
        Ok(())
    })
    .await?;
    result.map(|_| ())
}

fn finish_actions(
    conn: &rusqlite::Connection,
    claimed: &[repo::actions::PendingAction],
    error: Option<&str>,
    now: i64,
) -> Result<()> {
    for action in claimed {
        let event_id = action.payload.get("eventId").and_then(|id| id.as_i64());
        let state = conn
            .query_row(
                "SELECT (dirty = 1 OR deleted = 1)
                    AND NOT (deleted = 1 AND calendar_id IS NULL AND message_id IS NOT NULL),
                    deleted = 0
             FROM calendar_events WHERE id = ?1 AND account_id = ?2",
                rusqlite::params![event_id, action.account_id],
                |r| Ok((r.get::<_, bool>(0)?, r.get::<_, bool>(1)?)),
            )
            .optional()?;
        let (pending, visible) = state.unwrap_or((false, false));
        if !pending {
            if action.kind == "cal_delete" && visible {
                repo::actions::set_state(
                    conn,
                    action.id,
                    "failed",
                    Some("The event was kept on the server."),
                )?;
            } else {
                repo::actions::set_state(conn, action.id, "done", None)?;
            }
        } else if let Some(error) = error {
            if action.attempts + 1 >= MAX_ATTEMPTS {
                repo::actions::set_state(conn, action.id, "failed", Some(error))?;
            } else {
                let backoff = 60_000 * (1 << action.attempts.min(6));
                repo::actions::bump_attempt(conn, action.id, now + backoff, error)?;
            }
        } else {
            // Another edit arrived during a successful upload. The next push
            // owns the newer snapshot, without counting this as a failure.
            repo::actions::set_state(conn, action.id, "pending", None)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testutil;

    #[tokio::test]
    async fn manual_sync_reports_transport_setup_errors_and_releases_the_claim() {
        let (db, dir) = crate::caldav::sync::tests::seed_db().await;
        let action = db.write(|conn| {
            conn.execute("UPDATE caldav_config SET kind = 'google', base_url = 'invalid' WHERE account_id = 1", [])?;
            let id = repo::calendar::insert_local(conn, 1, Some(10), "pending-create", "Meeting",
                None, None, None, "me@test.dev", &[], 1000, 2000, false)?;
            repo::calendar::mark_dirty(conn, id)?;
            repo::actions::enqueue(conn, 1, "cal_put", None, None, &serde_json::json!({"eventId": id}), None)
        }).await.unwrap();
        let tokens = TokenProvider::new();
        tokens
            .store_initial(1, "fixture-token".into(), None, None)
            .await
            .unwrap();
        let handle = spawn(
            &crate::tasks::Tasks::default(),
            db.clone(),
            EventBus::new(),
            tokens,
            1,
            crate::files::Staging::plain(dir.path()),
            None,
        );
        let outcome = handle.sync_now().await.unwrap().unwrap_err();
        assert!(outcome.contains("invalid DAV server URL"));
        db.read(move |conn| {
            let action = repo::actions::get(conn, action)?.unwrap();
            assert_eq!(action.state, "pending");
            assert_eq!(action.attempts, 1);
            assert!(
                repo::caldav::get_config(conn, 1)?
                    .unwrap()
                    .last_error
                    .unwrap()
                    .contains("invalid DAV server URL")
            );
            Ok(())
        })
        .await
        .unwrap();
    }

    #[test]
    fn one_failed_write_does_not_complete_or_retry_its_successful_neighbor() {
        let conn = testutil::conn();
        testutil::seed_account(&conn);
        let event = |uid| {
            repo::calendar::insert_local(
                &conn,
                1,
                None,
                uid,
                "Meeting",
                None,
                None,
                None,
                "me@test.dev",
                &[],
                1_000,
                2_000,
                false,
            )
            .unwrap()
        };
        let pending = event("pending");
        let completed = event("completed");
        repo::calendar::mark_dirty(&conn, pending).unwrap();
        let queue = |id| {
            repo::actions::enqueue(
                &conn,
                1,
                "cal_put",
                None,
                None,
                &serde_json::json!({"eventId": id}),
                None,
            )
            .unwrap()
        };
        let pending_action = queue(pending);
        let done_action = queue(completed);
        let refused_delete = repo::actions::enqueue(
            &conn,
            1,
            "cal_delete",
            None,
            None,
            &serde_json::json!({"eventId": completed}),
            None,
        )
        .unwrap();
        let due = repo::actions::due_calendar(&conn, 1, now_ms(), 50).unwrap();
        for a in &due {
            assert!(repo::actions::try_claim(&conn, a.id).unwrap());
        }
        finish_actions(&conn, &due, Some("HTTP 415"), 1000).unwrap();
        let failed = repo::actions::get(&conn, pending_action).unwrap().unwrap();
        assert_eq!(failed.state, "pending");
        assert_eq!(failed.attempts, 1);
        assert_eq!(failed.not_before, Some(61_000));
        assert_eq!(
            repo::actions::get(&conn, refused_delete)
                .unwrap()
                .unwrap()
                .state,
            "failed"
        );
        assert_eq!(
            repo::actions::get(&conn, done_action)
                .unwrap()
                .unwrap()
                .state,
            "done"
        );
    }
}
