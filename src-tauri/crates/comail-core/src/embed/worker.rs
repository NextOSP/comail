//! Background embedding worker.
//!
//! A single long-lived task that keeps the semantic index in sync with the
//! mailbox: it loads the configured local model, (re)builds the in-memory
//! index, and batch-embeds any messages flagged `embedding_state='pending'`.
//! Inference runs under `spawn_blocking` so it never touches the DB writer
//! thread; only the short vector write does.

use super::{
    EmbedState, Embedder, LocalCandle, model_dir, model_present, prepare_chunks, spec_or_default,
};
use crate::config::Paths;
use crate::db::{Db, repo};
use crate::embed::store::VectorIndex;
use crate::error::{CoreError, Result};
use std::sync::Arc;
use std::time::Duration;

/// Messages embedded per batch before yielding.
const BATCH: i64 = 4;
/// Cooperative yield between CPU-heavy batches while history is being built.
const WORK_YIELD: Duration = Duration::from_millis(500);
/// Poll interval when there is nothing to embed.
const IDLE: Duration = Duration::from_secs(3);
/// Backoff after a load/inference error.
const ERR_BACKOFF: Duration = Duration::from_secs(30);

/// Spawn the worker. Returns immediately; the task runs until the Core stops.
pub(crate) fn spawn(
    tasks: &crate::tasks::Tasks,
    db: Db,
    state: Arc<EmbedState>,
    paths: Arc<Paths>,
) {
    tasks.spawn(async move {
        run(db, state, paths).await;
    });
}

async fn run(db: Db, state: Arc<EmbedState>, paths: Arc<Paths>) {
    loop {
        match tick(&db, &state, &paths).await {
            Ok(true) => {
                tokio::time::sleep(WORK_YIELD).await;
            }
            Ok(false) => tokio::time::sleep(IDLE).await,
            Err(e) => {
                tracing::warn!("embed worker: {e}");
                tokio::time::sleep(ERR_BACKOFF).await;
            }
        }
    }
}

/// One cycle. Returns Ok(true) if it embedded at least one message.
async fn tick(db: &Db, state: &Arc<EmbedState>, paths: &Arc<Paths>) -> Result<bool> {
    let settings = db.read(|conn| repo::settings::get(conn)).await?;
    if settings.embedding_backend != "local" {
        // Disabled: drop any loaded model so we don't pin memory.
        if state.embedder().await.is_some() {
            *state.local.write().await = None;
            *state.active_model.write().await = String::new();
            *state.index.write().await = VectorIndex::new(0, "");
            state.clear_query_cache().await;
        }
        return Ok(false);
    }

    if db
        .read(|conn| foreground_busy(conn, crate::models::now_ms()))
        .await?
    {
        return Ok(false);
    }

    ensure_ready(db, state, paths, &settings.embedding_model).await?;

    let embedder = match state.embedder().await {
        Some(e) => e,
        None => return Ok(false),
    };
    let model_id = embedder.model_id().to_string();
    let dim = embedder.dim();

    let batch = db
        .read(|conn| repo::embeddings::pending(conn, BATCH))
        .await?;
    if batch.is_empty() {
        return Ok(false);
    }

    for mid in batch {
        let src = db
            .read(move |conn| repo::embeddings::source_text(conn, mid))
            .await?;
        let Some((subject, body)) = src else {
            // No text to embed; flip the flag so we don't rescan it.
            let m = model_id.clone();
            db.write(move |conn| repo::embeddings::store_vectors(conn, mid, &m, dim, &[]))
                .await?;
            continue;
        };

        let spec = spec_or_default(&model_id);
        let chunks = prepare_chunks(&subject, &body, spec.max_tokens);
        let vectors = if chunks.is_empty() {
            Vec::new()
        } else {
            let e = embedder.clone();
            tokio::task::spawn_blocking(move || e.embed(&chunks))
                .await
                .map_err(|e| CoreError::Other(format!("embed join: {e}")))??
        };

        let m = model_id.clone();
        let vecs = vectors.clone();
        db.write(move |conn| repo::embeddings::store_vectors(conn, mid, &m, dim, &vecs))
            .await?;

        // Reflect into the live index so new mail is searchable immediately.
        let mut idx = state.index.write().await;
        for (i, v) in vectors.iter().enumerate() {
            idx.push(mid, i as i32, v);
        }
    }
    Ok(true)
}

/// Live mail, user actions, and an opened message always outrank semantic
/// indexing. Candle can otherwise consume several CPU cores while the IMAP
/// actor is trying to make the Inbox usable.
///
/// Only actions that can run now count. An action waiting for its retry time
/// (a move waiting for the server, which can retry for hours) or a scheduled
/// send uses no CPU until then, and must not pause indexing for every account.
fn foreground_busy(conn: &rusqlite::Connection, now: i64) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM accounts WHERE sync_state = 'syncing'
            UNION ALL
            SELECT 1 FROM pending_actions
             WHERE (
                   state = 'inflight'
                   OR (state = 'pending' AND (not_before IS NULL OR not_before <= ?1))
                 )
               AND kind NOT LIKE 'cal!_%' ESCAPE '!'
            UNION ALL
            SELECT 1
              FROM messages m
              JOIN accounts a ON a.id = m.account_id
              JOIN folders f ON f.id = m.folder_id
             WHERE m.uid IS NOT NULL
               AND (a.provider = 'gmail' OR COALESCE(f.role, '') <> 'all')
               AND (
                 m.body_state = 'fetching'
                 OR (
                   m.body_state = 'none'
                   AND NOT EXISTS (
                     SELECT 1 FROM sync_failures sf
                      WHERE sf.stage = 'content' AND sf.message_id = m.id
                   )
                 )
               )
         )",
        [now],
        |row| row.get::<_, i64>(0),
    )? != 0)
}

/// Load the model + build the index if not already scoped to `model_key`.
/// On a genuine model switch, requeue every cached message for re-embedding.
async fn ensure_ready(
    db: &Db,
    state: &Arc<EmbedState>,
    paths: &Arc<Paths>,
    model_key: &str,
) -> Result<()> {
    {
        let active = state.active_model.read().await;
        if *active == model_key && state.embedder().await.is_some() {
            return Ok(());
        }
    }

    let spec = spec_or_default(model_key);
    let models_dir = paths.models_dir();
    if !model_present(&models_dir, spec.key) {
        // Not bundled/copied yet - fetch on demand (network, first use only).
        super::ensure_model_with_progress(&models_dir, spec, Some(&state.download)).await?;
    }
    let dir = model_dir(&models_dir, spec.key);
    let embedder = tokio::task::spawn_blocking(move || LocalCandle::load(&dir, spec))
        .await
        .map_err(|e| CoreError::Other(format!("embed load join: {e}")))??;
    let embedder = Arc::new(embedder);

    // Rebuild the index from whatever is already stored for this model.
    let model_id = spec.key.to_string();
    let rows = {
        let m = model_id.clone();
        db.read(move |conn| repo::embeddings::load_all(conn, &m))
            .await?
    };
    let mut idx = VectorIndex::new(spec.dim, spec.key);
    for (mid, ci, v) in rows {
        idx.push(mid, ci, &v);
    }

    let prev = state.active_model.read().await.clone();
    let is_switch = !prev.is_empty() && prev != model_id;

    *state.index.write().await = idx;
    *state.local.write().await = Some(embedder);
    *state.active_model.write().await = model_id.clone();
    state.clear_query_cache().await;

    if is_switch {
        tracing::info!("embed model switched {prev} -> {model_id}; requeuing corpus");
        db.write(|conn| repo::embeddings::mark_all_pending(conn).map(|_| ()))
            .await?;
        let m = model_id.clone();
        db.write(move |conn| repo::embeddings::prune_other_models(conn, &m))
            .await?;
    }
    tracing::info!("embed ready: model={model_id}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::foreground_busy;
    use crate::db::{repo, testutil};
    use serde_json::json;

    const NOW: i64 = 1_000_000;

    /// One account with one cached message: nothing for the foreground to do.
    fn idle_mailbox() -> (rusqlite::Connection, i64) {
        let conn = testutil::conn();
        testutil::seed_account(&conn);
        let (_, message) = testutil::seed_message(&conn, "a@example.test", "hello", false);
        conn.execute(
            "UPDATE messages SET body_state = 'cached' WHERE id = ?1",
            [message],
        )
        .unwrap();
        assert!(!foreground_busy(&conn, NOW).unwrap());
        (conn, message)
    }

    #[test]
    fn a_due_action_pauses_indexing() {
        let (conn, message) = idle_mailbox();
        repo::actions::enqueue(&conn, 1, "trash", Some(message), None, &json!({}), None).unwrap();
        assert!(foreground_busy(&conn, NOW).unwrap());
    }

    #[test]
    fn an_action_waiting_to_retry_does_not_pause_indexing_until_due() {
        let (conn, message) = idle_mailbox();
        let retry_at = NOW + 15 * 60 * 1000;
        repo::actions::enqueue(
            &conn,
            1,
            "trash",
            Some(message),
            None,
            &json!({ "deferrals": 9 }),
            Some(retry_at),
        )
        .unwrap();
        assert!(!foreground_busy(&conn, NOW).unwrap());
        assert!(foreground_busy(&conn, retry_at).unwrap());
    }

    #[test]
    fn a_scheduled_send_does_not_pause_indexing() {
        let (conn, message) = idle_mailbox();
        let tomorrow = NOW + 24 * 60 * 60 * 1000;
        repo::actions::enqueue(
            &conn,
            1,
            "send",
            Some(message),
            None,
            &json!({}),
            Some(tomorrow),
        )
        .unwrap();
        assert!(!foreground_busy(&conn, NOW).unwrap());
    }

    #[test]
    fn a_claimed_action_pauses_indexing_whatever_its_retry_time() {
        let (conn, message) = idle_mailbox();
        let id = repo::actions::enqueue(
            &conn,
            1,
            "trash",
            Some(message),
            None,
            &json!({}),
            Some(NOW + 60_000),
        )
        .unwrap();
        conn.execute(
            "UPDATE pending_actions SET state = 'inflight' WHERE id = ?1",
            [id],
        )
        .unwrap();
        assert!(foreground_busy(&conn, NOW).unwrap());
    }

    #[test]
    fn calendar_and_finished_actions_do_not_pause_indexing() {
        let (conn, message) = idle_mailbox();
        repo::actions::enqueue(&conn, 1, "cal_update", None, None, &json!({}), None).unwrap();
        let done = repo::actions::enqueue(&conn, 1, "trash", Some(message), None, &json!({}), None)
            .unwrap();
        conn.execute(
            "UPDATE pending_actions SET state = 'failed' WHERE id = ?1",
            [done],
        )
        .unwrap();
        assert!(!foreground_busy(&conn, NOW).unwrap());
    }

    #[test]
    fn foreground_sync_and_uncached_bodies_still_pause_indexing() {
        let (conn, message) = idle_mailbox();
        conn.execute("UPDATE accounts SET sync_state = 'syncing'", [])
            .unwrap();
        assert!(foreground_busy(&conn, NOW).unwrap());
        conn.execute("UPDATE accounts SET sync_state = 'idle'", [])
            .unwrap();
        conn.execute(
            "UPDATE messages SET body_state = 'none' WHERE id = ?1",
            [message],
        )
        .unwrap();
        assert!(foreground_busy(&conn, NOW).unwrap());
    }
}
