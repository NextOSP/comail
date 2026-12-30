//! comail-core: all email logic, no Tauri dependency. The host embeds `Core`,
//! calls its async methods, and forwards `CoreEvent`s to the UI.

pub mod accounts;
pub mod addr;
pub mod ai;
pub mod announce;
pub mod assistant;
pub mod autolabel;
pub mod avatars;
pub mod caldav;
pub mod calendar;
pub mod carddav;
pub mod config;
pub mod data_location;
pub mod db;
pub mod embed;
pub mod error;
pub mod events;
pub mod files;
pub mod graph;
pub mod graphcal;
pub mod imap;
mod mail_tls;
pub mod mcp;
#[cfg(test)]
mod meeting_tests;
pub mod mime;
pub mod models;
pub mod moving;
pub mod notice;
pub mod oauth;
pub mod open_tracking;
pub mod otp;
pub mod preview;
pub mod provider;
pub mod quarantine;
pub mod queue;
pub use queue::SendFence;
pub mod replication;
pub mod route;
pub mod scheduler;
pub mod search;
pub mod settings_transfer;
pub mod smtp;
pub mod sync;
mod tasks;
pub mod trash;
pub mod unsubscribe;
pub mod webhook;
pub mod zoom;
mod zoom_changes;

use crate::accounts::credentials::{Credentials, Slot};
use crate::calendar::scheduling::NoticeKind;
use crate::config::Paths;
use crate::db::repo;
use crate::db::{Db, DbOptions};
use crate::embed::Embedder;
use crate::error::{CoreError, Result};
use crate::events::{CoreEvent, EventBus};
use crate::models::*;
use crate::oauth::providers::OAuthClient;
use crate::oauth::tokens::TokenProvider;
use crate::sync::engine::{AccountHandle, SyncCmd, SyncCtx, spawn_account};
use comail_protocol::blob::BlobId;
use rusqlite::OptionalExtension;
use std::collections::{HashMap, HashSet};

/// How long new mail waits for its body before an AI check that reads the
/// whole email uses the preview instead.
const CHECK_BODY_WAIT: std::time::Duration = std::time::Duration::from_secs(60);
use std::sync::Arc;
use tokio::sync::RwLock;

pub use crate::announce::{Announced, Announcement, Mail};
pub use crate::db::repo::notifications::{
    BodyExcerpt, Decision, NotificationOutboxItem, ROUTING_RECHECK_MS,
};

/// The AI that answers typed questions for one feature, best first. See
/// [`Core::deciders`].
struct Deciders {
    decision: Vec<ai::decisions::DecisionConfig>,
    chat: Option<ai::AiConfig>,
    min_confidence: f64,
}

impl Deciders {
    fn any(&self) -> bool {
        !self.decision.is_empty() || self.chat.is_some()
    }

    /// Yes/no checks `(id, instruction, min confidence)`; returns the ids that
    /// held. Each decision endpoint is tried in order, then the chat model. An
    /// error means every configured answerer failed (retry later); with none
    /// configured, nothing holds. With `body`, every check reads the email's
    /// text instead of its preview ([`route::check_state`]).
    async fn checks(
        &self,
        facts: &route::ThreadFacts,
        body: Option<&str>,
        checks: &[(String, String, f64)],
    ) -> Result<HashSet<String>> {
        if checks.is_empty() || !self.any() {
            return Ok(HashSet::new());
        }
        let state = route::check_state(facts, body);
        let questions: Vec<(String, ai::decisions::Question)> = checks
            .iter()
            .map(|(id, instr, _)| (id.clone(), route::check_question(instr)))
            .collect();
        let mut last_err = None;
        for cfg in &self.decision {
            match ai::decisions::decide(cfg, &state, &questions).await {
                Ok(answers) => {
                    return Ok(checks
                        .iter()
                        .filter(|(id, _, min)| answers.get(id).is_some_and(|a| a.yes(*min)))
                        .map(|(id, _, _)| id.clone())
                        .collect());
                }
                Err(e) => {
                    tracing::warn!("decision provider {} failed: {e}", cfg.provider);
                    last_err = Some(e);
                }
            }
        }
        if let Some(cfg) = &self.chat {
            let pairs: Vec<(String, String)> = checks
                .iter()
                .map(|(id, instr, _)| (id.clone(), instr.clone()))
                .collect();
            let (msgs, schema) = route::predicate_prompt(&pairs, &state);
            match ai::chat_structured(cfg, msgs, "checks", schema).await {
                Ok(out) => match route::parse_predicates(&out) {
                    Some(yes) => return Ok(yes),
                    None => last_err = Some(CoreError::Other("ai checks: unreadable reply".into())),
                },
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or_else(|| CoreError::Other("ai checks: no answer".into())))
    }

    /// Rule checks `(id, instruction, min confidence, reads the body)`: each
    /// is asked about what its own rule chose to show the model. With a
    /// `body`, the checks that read it go in one call and the others in
    /// another, on the preview; without one, all go in one call on the
    /// preview.
    async fn rule_checks(
        &self,
        facts: &route::ThreadFacts,
        body: Option<&str>,
        checks: &[(String, String, f64, bool)],
    ) -> Result<HashSet<String>> {
        let plain = |checks: Vec<&(String, String, f64, bool)>| -> Vec<(String, String, f64)> {
            checks
                .into_iter()
                .map(|(id, instruction, min, _)| (id.clone(), instruction.clone(), *min))
                .collect()
        };
        let Some(body) = body else {
            return self
                .checks(facts, None, &plain(checks.iter().collect()))
                .await;
        };
        let (full, preview): (Vec<_>, Vec<_>) = checks.iter().partition(|check| check.3);
        let mut yes = self.checks(facts, None, &plain(preview)).await?;
        yes.extend(self.checks(facts, Some(body), &plain(full)).await?);
        Ok(yes)
    }

    /// The category keyword for an email (`None` = no category).
    async fn category(
        &self,
        facts: &route::ThreadFacts,
        prompt: &str,
        catalog: &[route::CategoryDef],
    ) -> Result<Option<String>> {
        let state = route::decision_state(&facts.from_addr, &facts.subject, &facts.snippet);
        let question = route::category_question(prompt, catalog);
        let mut last_err = None;
        for cfg in &self.decision {
            match ai::decisions::decide(cfg, &state, &[("category".into(), question.clone())]).await
            {
                Ok(answers) => {
                    return Ok(answers.get("category").and_then(|a| {
                        route::category_from_answer(a, self.min_confidence, catalog)
                    }));
                }
                Err(e) => {
                    tracing::warn!("decision provider {} failed: {e}", cfg.provider);
                    last_err = Some(e);
                }
            }
        }
        if let Some(cfg) = &self.chat {
            let msgs = route::category_prompt_for(
                prompt,
                catalog,
                &facts.from_addr,
                &facts.subject,
                &facts.snippet,
            );
            match ai::chat(cfg, msgs).await {
                Ok(out) => return Ok(route::parse_category_for(&out, catalog)),
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or_else(|| CoreError::Other("ai category: no answer".into())))
    }
}

/// An AI feature, each routed to a configurable model tier.
#[derive(Clone, Copy)]
enum Scenario {
    /// Ask-your-inbox agentic Q&A.
    Ask,
    /// Drafting / rewriting replies.
    Draft,
    /// Thread summaries.
    Summarize,
    /// Learning the user's writing voice.
    Voice,
    /// Palette natural-language commands (tiny prompt, latency-sensitive).
    Command,
    /// One-tap quick-reply chips (tiny output, latency-sensitive).
    QuickReply,
    /// Sorting incoming mail into categories at sync (short prompt, per-email).
    Categorize,
    /// Translating an email body.
    Translate,
}

impl Scenario {
    fn as_str(self) -> &'static str {
        match self {
            Scenario::Ask => "ask",
            Scenario::Draft => "draft",
            Scenario::Summarize => "summarize",
            Scenario::Voice => "voice",
            Scenario::Command => "command",
            Scenario::QuickReply => "quick_reply",
            Scenario::Categorize => "automation",
            Scenario::Translate => "translate",
        }
    }
}

/// Resolve the model id a scenario should use: its configured tier's model, or
/// the legacy single `ai_model` when that tier is left blank.
fn resolve_ai_model(settings: &Settings, scenario: Scenario) -> String {
    let tier = match scenario {
        Scenario::Ask => settings.ai_tier_ask.as_str(),
        Scenario::Draft => settings.ai_tier_draft.as_str(),
        Scenario::Summarize => settings.ai_tier_summarize.as_str(),
        Scenario::Voice => settings.ai_tier_voice.as_str(),
        Scenario::Categorize => settings.ai_tier_categorize.as_str(),
        Scenario::Translate => settings.ai_tier_translate.as_str(),
        // Palette parsing and reply chips want the fastest model available.
        Scenario::Command | Scenario::QuickReply => "instant",
    };
    let picked = match tier {
        "instant" => &settings.ai_model_instant,
        "cheap" => &settings.ai_model_cheap,
        "intelligent" => &settings.ai_model_intelligent,
        _ => &settings.ai_model,
    };
    if picked.trim().is_empty() {
        settings.ai_model.clone()
    } else {
        picked.clone()
    }
}

/// What a host decides about a [`Core`]. The default is the desktop app.
///
/// A process running several Cores (one per user) must give each its own
/// `credentials`: account ids repeat across databases.
pub struct CoreOptions {
    pub credentials: Credentials,
    pub oauth: OAuthClient,
    pub db: DbOptions,
    /// Run the local embedding model. Off: no model is copied, downloaded or
    /// loaded, whatever the settings say, and search is by keyword.
    pub local_embeddings: bool,
    /// Let the settings turn on the MCP server, which listens on localhost.
    pub mcp_server: bool,
    /// The database comes from a backup and starts for the first time since.
    /// Every message it lists as unsent is held for review, because it may have
    /// gone out after the backup was made. Set it until a start succeeds;
    /// repeating it is harmless as long as nothing new was queued.
    pub restored: bool,
    /// A server's database that isn't in its very last state, such as a backup
    /// taken before the final changes: its devices pull everything once and
    /// hand over again what it may have lost. `restored` implies this.
    pub new_epoch: bool,
    pub role: SyncRole,
    pub send_fence: Option<Arc<dyn SendFence>>,
    pub missing_file: Option<Arc<dyn files::MissingFile>>,
    /// The public https address where the host serves the images of
    /// [`open_tracking`], and tells [`Core::record_open`]. `None`: no message
    /// is tracked. Only a server's is used.
    pub opens_base: Option<url::Url>,
    /// Announce new mail to the host, see [`Core::announcements`]. Only a server
    /// does.
    pub announce: bool,
}

/// Whose mailbox a database holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SyncRole {
    /// This device's own; nothing is shared.
    #[default]
    Standalone,
    /// A server's, copied by the person's devices.
    Server,
    /// A copy of a server's. The server does all mail, calendar and AI work, so
    /// this Core connects to no one and never sends.
    Replica,
}

impl Default for CoreOptions {
    fn default() -> Self {
        CoreOptions {
            credentials: Credentials::default(),
            oauth: OAuthClient::default(),
            db: DbOptions::default(),
            local_embeddings: cfg!(feature = "local-embeddings"),
            mcp_server: true,
            restored: false,
            new_epoch: false,
            role: SyncRole::Standalone,
            send_fence: None,
            missing_file: None,
            opens_base: None,
            announce: false,
        }
    }
}

/// What the AI is asked about a thread's tab, apart from the thread.
struct RoutingInputs {
    settings: Settings,
    splits: Vec<SplitRule>,
    catalog: Vec<route::CategoryDef>,
}

impl RoutingInputs {
    fn load(conn: &rusqlite::Connection) -> Result<Self> {
        let settings = repo::settings::get(conn)?;
        Ok(RoutingInputs {
            splits: repo::splits::list(conn)?,
            catalog: route::category_catalog(conn, &settings.ai_category_descriptions)?,
            settings,
        })
    }

    /// Whether answers to these hold for `now` too.
    fn same_questions(&self, now: &Self) -> bool {
        let about = |s: &Settings| {
            (
                s.auto_labels_enabled,
                s.ai_categorize,
                s.ai_category_prompt.clone(),
            )
        };
        self.splits == now.splits
            && self.catalog == now.catalog
            && about(&self.settings) == about(&now.settings)
    }
}

/// Gets an attachment from the server this device is a copy of.
pub type RemoteFiles = Arc<
    dyn Fn(i64) -> std::pin::Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send>> + Send + Sync,
>;

#[derive(Clone)]
pub struct Core {
    pub db: Db,
    pub bus: EventBus,
    paths: Arc<Paths>,
    /// Also holds this Core's credentials and OAuth app registrations.
    tokens: TokenProvider,
    local_embeddings: bool,
    mcp_server: bool,
    role: SyncRole,
    send_fence: Option<Arc<dyn SendFence>>,
    handles: Arc<RwLock<HashMap<i64, AccountHandle>>>,
    cal_handles: Arc<RwLock<HashMap<i64, caldav::task::CalTaskHandle>>>,
    /// Read-only CardDAV contact sync tasks, one per connected account.
    contacts_handles: Arc<RwLock<HashMap<i64, carddav::task::ContactsTaskHandle>>>,
    /// Per-attachment single-flight locks. Concurrent preview/open/save calls
    /// share one remote fetch and cache update.
    attachment_locks:
        Arc<tokio::sync::Mutex<HashMap<i64, std::sync::Weak<tokio::sync::Mutex<()>>>>>,
    /// A copy has no mail connection of its own: its files come from here.
    remote_files: Arc<RwLock<Option<RemoteFiles>>>,
    /// How the MCP tools of a copy make changes, see [`Core::lend_commands`].
    commands: Arc<RwLock<Option<mcp::via::Commands>>>,
    embed: Arc<embed::EmbedState>,
    /// Fired by `cancel_oauth` to abort a pending browser sign-in (the
    /// loopback wait otherwise blocks the UI until its 5-minute timeout).
    oauth_cancel: Arc<tokio::sync::Notify>,
    /// Fired by `notify_ui_ready` once the frontend has finished its startup
    /// show (the first-run intro). Account actors wait for this before
    /// touching OAuth tokens, so the OS keyring prompt never lands on top of
    /// the intro. A timeout fallback keeps tray-only/headless syncing alive.
    ui_ready: Arc<tokio::sync::Notify>,
    /// Held while uploaded files are added or cleared away.
    blobs: Arc<tokio::sync::Mutex<()>>,
    /// Serializes AI routing passes so the background router and an inline
    /// re-sort never classify the same 'pending' threads twice.
    ai_router_lock: Arc<tokio::sync::Mutex<()>>,
    /// When new mail first waited for its body before an AI check that reads
    /// the whole email (message id -> first deferral). Those threads skip
    /// automation passes until the body lands or [`CHECK_BODY_WAIT`] runs out,
    /// so the router never sleeps under `ai_router_lock`.
    check_body_waits: Arc<std::sync::Mutex<HashMap<i64, std::time::Instant>>>,
    /// Microsoft accounts whose colleagues' photos can't be read right now:
    /// `None` until the user allows it, `Some(when)` after a failed attempt
    /// (tried again after [`ORG_PHOTO_RETRY`]).
    org_photo_blocked: Arc<std::sync::Mutex<HashMap<i64, Option<std::time::Instant>>>>,
    /// Local MCP server for AI clients (see `mcp`).
    mcp: Arc<mcp::McpManager>,
    /// The built-in assistant's running turns and pending approvals.
    assistant: Arc<assistant::AssistantState>,
    tasks: tasks::Tasks,
    zoom: zoom::Zoom,
    /// Tells the host about new [`Core::announcements`].
    announced: Arc<tokio::sync::watch::Sender<()>>,
    /// Only on a server that announces mail.
    last_checked: Option<Arc<announce::LastChecked>>,
}

impl Core {
    pub async fn start(paths: Paths) -> Result<Core> {
        Self::start_with(paths, CoreOptions::default()).await
    }

    pub async fn start_with(paths: Paths, options: CoreOptions) -> Result<Core> {
        paths.ensure()?;
        // Interrupted while a copy of a server took this data's place.
        data_location::finish_swap(&paths.data_dir)?;
        let mut db = Db::open_with(&paths.db_file(), options.db)?;
        db.set_missing_file(options.missing_file);
        // Cached-file paths in the DB are absolute: point them at this folder
        // if the data was moved since they were written.
        let data_dir = paths.data_dir.clone();
        let rebased = db
            .write(move |conn| data_location::rebase_stored_paths(conn, &data_dir))
            .await?;
        if rebased > 0 {
            tracing::info!(
                rows = rebased,
                "pointed cached file paths at the moved data folder"
            );
        }
        let (role, restored) = (options.role, options.restored || options.new_epoch);
        let announce = options.announce && role == SyncRole::Server;
        let from_backup = options.restored;
        let blobs = paths
            .draft_attachments_dir()
            .join("blobs")
            .to_string_lossy()
            .into_owned();
        let opens_base = options
            .opens_base
            .as_ref()
            .map(open_tracking::checked)
            .transpose()?;
        let last_checked = db
            .write(move |conn| {
                use replication::schema;
                let mut last_checked = None;
                let found = schema::role(conn)?;
                let tx = conn.transaction()?;
                match (role, found) {
                    (SyncRole::Server, _) => {
                        schema::install_server(&tx, restored)?;
                        open_tracking::set_address(&tx, opens_base.as_deref())?;
                        last_checked = announce::prepare(&tx, announce, from_backup)?.map(Arc::new);
                        if restored {
                            calendar::outside::doubt_all(&tx)?;
                        }
                    }
                    (SyncRole::Replica, _) => {
                        schema::install_replica(&tx)?;
                        tx.execute(
                            "INSERT INTO app_settings (key, value) VALUES ('sync_blob_dir', ?1)
                         ON CONFLICT DO UPDATE SET value = excluded.value",
                            [&blobs],
                        )?;
                    }
                    (SyncRole::Standalone, None) => {}
                    // Its mail would go out here and at the server.
                    (SyncRole::Standalone, Some(_)) => {
                        return Err(CoreError::Other(
                            "this database belongs to a server or is a copy of one".into(),
                        )
                        .localized("database_role"));
                    }
                }
                tx.commit()?;
                Ok(last_checked)
            })
            .await?;
        let replica = role == SyncRole::Replica;
        if options.restored && !replica {
            let held = db.write(|conn| repo::actions::hold_unsent(conn)).await?;
            tracing::warn!(held, "restored from a backup: held its unsent messages");
            // An upload in the backup may have been taken over since, and its
            // messages sent. Not knowing it keeps the computer from sending
            // them, and a commit from sending them here.
            db.write(|conn| Ok(conn.execute("DELETE FROM moves WHERE state = 'open'", [])?))
                .await?;
        }
        // Consume migration/discovery repair evidence before actors can GC action history.
        let repaired = match replica {
            true => 0,
            false => db.write(trash::repair_legacy_trash_intent).await?,
        };
        if repaired > 0 {
            tracing::info!(
                messages = repaired,
                "restored legacy Trash intent into canonical Trash"
            );
        }
        let bus = EventBus::new();
        let core = Core {
            zoom: zoom::Zoom::new(
                db.clone(),
                options.credentials.clone(),
                options.oauth.redirects.clone(),
            ),
            db,
            bus,
            paths: Arc::new(paths),
            tokens: TokenProvider::with(options.credentials, options.oauth),
            local_embeddings: options.local_embeddings
                && !replica
                && cfg!(feature = "local-embeddings"),
            mcp_server: options.mcp_server,
            role,
            send_fence: options.send_fence,
            handles: Arc::new(RwLock::new(HashMap::new())),
            cal_handles: Arc::new(RwLock::new(HashMap::new())),
            contacts_handles: Arc::new(RwLock::new(HashMap::new())),
            attachment_locks: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            embed: Arc::new(embed::EmbedState::new()),
            oauth_cancel: Arc::new(tokio::sync::Notify::new()),
            ui_ready: Arc::new(tokio::sync::Notify::new()),
            blobs: Arc::new(tokio::sync::Mutex::new(())),
            ai_router_lock: Arc::new(tokio::sync::Mutex::new(())),
            check_body_waits: Arc::new(std::sync::Mutex::new(HashMap::new())),
            org_photo_blocked: Arc::new(std::sync::Mutex::new(HashMap::new())),
            remote_files: Default::default(),
            commands: Default::default(),
            mcp: Arc::new(mcp::McpManager::default()),
            assistant: Arc::new(assistant::AssistantState::default()),
            tasks: tasks::Tasks::default(),
            announced: Arc::new(tokio::sync::watch::Sender::new(())),
            last_checked,
        };

        // Make saved OAuth app registrations available before any actor
        // needs a token refresh.
        let settings = core.db.read(|conn| repo::settings::get(conn)).await?;
        core.apply_oauth_settings(&settings);

        // Everything below repairs or moves mail, which is the server's work.
        if replica {
            core.db.write(replication::copy::recover).await?;
            return Ok(core);
        }

        // Before an account starts: its password may still have to be put in place.
        core.finish_moves(false).await?;

        // Recover any actions orphaned mid-flight by a previous crash/kill, so a
        // send that was executing when the app died retries instead of sticking
        // on "Sending…" forever.
        match core
            .db
            .write(|conn| repo::actions::recover_inflight(conn))
            .await
        {
            Ok(n) if n > 0 => tracing::info!("recovered {n} orphaned in-flight action(s)"),
            _ => {}
        }
        match core
            .db
            .write(|conn| {
                Ok(conn.execute(
                    "UPDATE messages SET body_state = 'none' WHERE body_state = 'fetching'",
                    [],
                )?)
            })
            .await
        {
            Ok(n) if n > 0 => tracing::info!("recovered {n} orphaned content fetch(es)"),
            _ => {}
        }
        match core
            .db
            .write(repo::messages::requeue_misdecoded_bodies)
            .await
        {
            Ok(ids) if !ids.is_empty() => tracing::info!(
                count = ids.len(),
                "requeued cached bodies with undecoded MIME transfer encoding"
            ),
            Err(error) => tracing::warn!(
                %error,
                "could not scan cached bodies for MIME transfer-encoding recovery"
            ),
            _ => {}
        }
        match core
            .db
            .write(repo::messages::repair_escaped_html_snippets)
            .await
        {
            Ok(ids) if !ids.is_empty() => {
                tracing::info!(count = ids.len(), "repaired cached HTML message previews")
            }
            Err(error) => tracing::warn!(
                %error,
                "could not repair cached HTML message previews"
            ),
            _ => {}
        }

        // Spawn actors for existing accounts - but only after the frontend
        // reports ready (notify_ui_ready). Actors immediately load OAuth
        // tokens from the OS keyring, and on a launch that plays the intro
        // that prompt must land after the show, not on top of it. The timeout
        // fallback keeps sync alive if no frontend ever reports in (tray-only
        // or a hung webview).
        {
            let tasks = core.tasks.clone();
            let core = core.clone();
            tasks.spawn(async move {
                tokio::select! {
                    _ = core.ui_ready.notified() => {}
                    _ = tokio::time::sleep(std::time::Duration::from_secs(60)) => {}
                }
                let configs = match core
                    .db
                    .read(|conn| repo::accounts::list_configs(conn))
                    .await
                {
                    Ok(c) => c,
                    Err(e) => {
                        tracing::error!("listing accounts for startup sync: {e}");
                        return;
                    }
                };
                for cfg in configs {
                    core.spawn_actor(cfg).await;
                }
                // Calendar sync tasks for accounts with a connected CalDAV server.
                if let Ok(cal_accounts) = core.db.read(|conn| repo::caldav::all_configs(conn)).await
                {
                    for cfg in cal_accounts {
                        core.spawn_cal_task(cfg.account_id).await;
                    }
                }
                // Contact sync tasks for accounts with a connected CardDAV server.
                if let Ok(card_accounts) =
                    core.db.read(|conn| repo::carddav::all_configs(conn)).await
                {
                    for cfg in card_accounts {
                        core.spawn_contacts_task(cfg.account_id).await;
                    }
                }
            });
        }

        scheduler::spawn(
            &core.tasks,
            core.db.clone(),
            core.bus.clone(),
            core.handles.clone(),
            core.cal_handles.clone(),
        );

        // Make the bundled default model available for offline first run, then
        // start the background embedding worker.
        if core.local_embeddings {
            core.provision_bundled_model().await;
            embed::worker::spawn(
                &core.tasks,
                core.db.clone(),
                core.embed.clone(),
                core.paths.clone(),
            );
        }

        // One-shot routing backfill: on a fresh 007 install or an upgrade to the
        // 014 routing column, resolve every existing thread's tab once. Guarded
        // by a marker row so it never repeats (preserved across reroute_all).
        {
            let c = core.clone();
            core.tasks.spawn(async move {
                let (marker, threads, auto) =
                    c.db.read(|conn| {
                        let s = repo::settings::get(conn)?;
                        let marker: i64 = conn.query_row(
                            "SELECT COUNT(*) FROM route_cache
                             WHERE sender_domain = '__routing_backfill__'",
                            [],
                            |r| r.get(0),
                        )?;
                        let threads: i64 =
                            conn.query_row("SELECT COUNT(*) FROM threads", [], |r| r.get(0))?;
                        Ok((marker, threads, s.auto_labels_enabled))
                    })
                    .await
                    .unwrap_or((1, 0, false));
                if marker == 0 {
                    if auto && threads > 0 {
                        match c.resort(false).await {
                            Ok(n) => tracing::info!("routing backfill resolved {n} threads"),
                            Err(e) => tracing::warn!("routing backfill failed: {e}"),
                        }
                    }
                    let _ =
                        c.db.write(|conn| {
                            conn.execute(
                                "INSERT OR REPLACE INTO route_cache (sender_domain, route_key)
                                 VALUES ('__routing_backfill__', '1')",
                                [],
                            )?;
                            Ok(())
                        })
                        .await;
                }
            });
        }

        // Background AI router: drains threads marked 'pending' into a category
        // whenever mail changes. Decoupled from sync so LLM latency never blocks
        // the sync loop.
        {
            let c = core.clone();
            core.tasks.spawn(async move { c.ai_router_loop().await });
        }
        if core.role != SyncRole::Replica {
            let c = core.clone();
            core.tasks.spawn(async move { c.zoom_change_loop().await });
        }
        if announce {
            let c = core.clone();
            core.tasks.spawn(async move { c.announce_loop().await });
        }

        // MCP server for AI clients, when the user turned it on.
        if let Err(e) = core.mcp_apply_settings().await {
            tracing::warn!("mcp: start failed: {e}");
        }

        Ok(core)
    }

    /// Stop every background task: mail, calendar and contact sync, timers, the
    /// MCP server. A message being handed to a mail server gets up to `grace`
    /// to finish; if that runs out, it is held for review at the next start
    /// like after a crash, not sent twice. Returns whether everything ended in
    /// time.
    ///
    /// The Core can't be started again. Its database closes when the last
    /// clone is dropped, and only then may another Core open the same folder.
    pub async fn shutdown(&self, grace: std::time::Duration) -> bool {
        self.oauth_cancel.notify_waiters();
        for (_, handle) in self.handles.write().await.drain() {
            handle.send(SyncCmd::Shutdown);
        }
        // These tasks end when their handle is gone.
        self.cal_handles.write().await.clear();
        self.contacts_handles.write().await.clear();
        self.mcp.stop().await;
        self.tasks.stop(grace).await
    }

    /// Long-lived loop: on every mail change, drain the AI routing queue in
    /// bounded batches. Serial (one broadcast receiver), so batches never
    /// overlap; the self-emitted refresh settles after one empty pass.
    async fn ai_router_loop(&self) {
        use tokio::sync::broadcast::error::RecvError;
        let mut rx = self.bus.subscribe();
        // Consecutive failed passes; drives an exponential pause (5s doubling,
        // capped at 10 min) so an unreachable model or exhausted quota isn't
        // hammered on every mail change.
        let mut failures: u32 = 0;
        loop {
            match rx.recv().await {
                Ok(CoreEvent::MailUpdated { .. }) => loop {
                    // Automations first: a matching rule's route_to then wins
                    // over the category the classifier would pick.
                    let automated = self.run_automations(50).await;
                    let classified = self.classify_pending(50).await;
                    let progressed =
                        matches!(automated, Ok(n) if n > 0) || matches!(classified, Ok(n) if n > 0);
                    if progressed {
                        failures = 0;
                        continue;
                    }
                    let Some(e) = automated.err().or(classified.err()) else {
                        break;
                    };
                    failures = failures.saturating_add(1);
                    let wait = std::time::Duration::from_secs((5u64 << failures.min(7)).min(600));
                    tracing::warn!("ai routing pass failed, pausing {wait:?}: {e}");
                    tokio::time::sleep(wait).await;
                    // Events that piled up while paused are stale.
                    rx = rx.resubscribe();
                    break;
                },
                Ok(_) => {}
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            }
        }
    }

    /// Copy the installer-bundled default model into the data dir if it isn't
    /// there yet, so semantic search works with no network on first launch.
    /// Best-effort: if the resource is missing (e.g. dev builds), the worker
    /// falls back to downloading on demand.
    async fn provision_bundled_model(&self) {
        let models_dir = self.paths.models_dir();
        let spec = embed::spec_or_default(embed::DEFAULT_MODEL);
        if let Some(src) = bundled_model_dir(spec.key) {
            let dst = embed::model_dir(&models_dir, spec.key);
            if let Err(e) = copy_model_files(&src, &dst).await {
                tracing::warn!("bundled model copy failed: {e}");
            }
        }
    }

    fn credentials(&self) -> &Credentials {
        self.tokens.credentials()
    }

    /// Push user-entered OAuth app registrations into the resolver.
    fn apply_oauth_settings(&self, settings: &Settings) {
        let oauth = self.tokens.oauth();
        oauth.set_configured(
            Provider::Gmail,
            &settings.google_client_id,
            &settings.google_client_secret,
        );
        oauth.set_configured(
            Provider::Microsoft,
            &settings.ms_client_id,
            &settings.ms_client_secret,
        );
    }

    fn sync_ctx(&self) -> SyncCtx {
        SyncCtx {
            db: self.db.clone(),
            send_fence: self.send_fence.clone(),
            last_checked: self.last_checked.clone(),
            bus: self.bus.clone(),
            paths: self.paths.clone(),
            tokens: self.tokens.clone(),
        }
    }

    async fn spawn_actor(&self, cfg: AccountConfig) {
        let handle = spawn_account(&self.tasks, self.sync_ctx(), cfg);
        self.handles.write().await.insert(handle.account_id, handle);
    }

    /// Start the work of accounts that were added all at once.
    pub(crate) async fn start_accounts(&self, ids: &[i64]) -> Result<()> {
        let (configs, calendars, contacts) = self
            .db
            .read(|conn| {
                Ok((
                    repo::accounts::list_configs(conn)?,
                    repo::caldav::all_configs(conn)?,
                    repo::carddav::all_configs(conn)?,
                ))
            })
            .await?;
        for config in configs.into_iter().filter(|c| ids.contains(&c.id)) {
            self.spawn_actor(config).await;
        }
        for config in calendars.iter().filter(|c| ids.contains(&c.account_id)) {
            self.spawn_cal_task(config.account_id).await;
        }
        for config in contacts.iter().filter(|c| ids.contains(&c.account_id)) {
            self.spawn_contacts_task(config.account_id).await;
        }
        Ok(())
    }

    async fn spawn_cal_task(&self, account_id: i64) {
        self.cal_handles
            .write()
            .await
            .entry(account_id)
            .or_insert_with(|| {
                caldav::task::spawn(
                    &self.tasks,
                    self.db.clone(),
                    self.bus.clone(),
                    self.tokens.clone(),
                    account_id,
                    self.staging(),
                    self.outside_guard(),
                )
            });
    }

    fn outside_guard(&self) -> Option<calendar::outside::Guard> {
        (self.role == SyncRole::Server).then(|| calendar::outside::Guard {
            fence: self.send_fence.clone(),
        })
    }

    async fn spawn_contacts_task(&self, account_id: i64) {
        let handle = carddav::task::spawn(
            &self.tasks,
            self.db.clone(),
            self.bus.clone(),
            self.credentials().clone(),
            account_id,
        );
        self.contacts_handles
            .write()
            .await
            .insert(account_id, handle);
    }

    async fn nudge_contacts(&self, account_id: Option<i64>) {
        let handles = self.contacts_handles.read().await;
        match account_id {
            Some(id) => {
                if let Some(h) = handles.get(&id) {
                    h.nudge();
                }
            }
            None => {
                for h in handles.values() {
                    h.nudge();
                }
            }
        }
    }

    async fn nudge_cal(&self, account_id: Option<i64>) {
        let handles = self.cal_handles.read().await;
        match account_id {
            Some(id) => {
                if let Some(h) = handles.get(&id) {
                    h.nudge();
                }
            }
            None => {
                for h in handles.values() {
                    h.nudge();
                }
            }
        }
    }

    async fn nudge(&self, account_id: Option<i64>, cmd_for: impl Fn() -> SyncCmd) {
        let handles = self.handles.read().await;
        match account_id {
            Some(id) => {
                if let Some(h) = handles.get(&id) {
                    h.send(cmd_for());
                }
            }
            None => {
                for h in handles.values() {
                    h.send(cmd_for());
                }
            }
        }
    }

    // ---------- accounts ----------

    pub async fn list_accounts(&self) -> Result<Vec<Account>> {
        self.db.read(|conn| repo::accounts::list(conn)).await
    }

    pub async fn test_connection(&self, args: &AddPasswordAccountArgs) -> ConnectionTestResult {
        let creds = imap::ImapCredentials::Password {
            user: args.username.clone(),
            password: args.password.clone(),
        };
        match imap::connect_with_security(
            &args.imap_host,
            args.imap_port,
            creds,
            args.imap_security,
            args.trusted_certificate.as_deref(),
        )
        .await
        {
            Ok(session) => {
                imap::logout(session).await;
                ConnectionTestResult {
                    ok: true,
                    error: None,
                }
            }
            Err(e) => ConnectionTestResult {
                ok: false,
                error: Some(e.to_ipc_json()),
            },
        }
    }

    pub async fn add_account_password(&self, args: AddPasswordAccountArgs) -> Result<Account> {
        // Verify credentials before storing anything.
        let probe = self.test_connection(&args).await;
        if !probe.ok {
            return Err(CoreError::Auth(
                probe.error.unwrap_or_else(|| "connection failed".into()),
            ));
        }

        let a = args.clone();
        let id = self
            .db
            .write(move |conn| {
                repo::accounts::insert(
                    conn,
                    &repo::accounts::NewAccount {
                        email: &a.email,
                        display_name: a.display_name.as_deref(),
                        provider: Provider::Imap,
                        auth_kind: AuthKind::Password,
                        username: &a.username,
                        imap_host: &a.imap_host,
                        imap_port: a.imap_port,
                        smtp_host: &a.smtp_host,
                        smtp_port: a.smtp_port,
                        imap_security: a.imap_security,
                        trusted_certificate: a.trusted_certificate.as_deref(),
                    },
                )
            })
            .await?;

        self.credentials()
            .store_async(id, Slot::Password, args.password.clone())
            .await?;

        let cfg = self
            .db
            .read(move |conn| repo::accounts::get_config(conn, id))
            .await?
            .ok_or_else(|| CoreError::NotFound("account".into()))?;
        self.spawn_actor(cfg).await;

        self.db
            .read(move |conn| repo::accounts::get(conn, id))
            .await?
            .ok_or_else(|| CoreError::NotFound("account".into()))
    }

    /// Abort any sign-in currently waiting on the browser redirect.
    pub fn cancel_oauth(&self) {
        tracing::info!("oauth: sign-in cancelled by user");
        self.oauth_cancel.notify_waiters();
    }

    /// The frontend calls this once its startup show (the first-run intro) is
    /// out of the way - or immediately when there is no show. Releases the
    /// deferred account-actor spawn in [`Core::start`], which is what first
    /// touches the OS keyring. `notify_one` stores a permit, so the order of
    /// caller vs. waiter never matters.
    pub fn notify_ui_ready(&self) {
        self.ui_ready.notify_one();
    }

    pub async fn start_oauth(
        &self,
        provider: Provider,
        signup: bool,
        open_url: impl FnOnce(String) + Send,
    ) -> Result<Account> {
        // Microsoft: fold the calendar (Graph) scope into the sign-in consent
        // so no second browser prompt is needed for the calendar and its Teams
        // meetings. The code is still redeemed for the mail resource only (see
        // `flow::authorize_with`); the multi-resource refresh token covers
        // Graph, redeemed on demand by `access_token_for_scope`.
        let consent_extra: &[&str] = match provider {
            Provider::Microsoft => &[oauth::providers::MS_CALENDARS_SCOPE],
            _ => &[],
        };
        let outcome = tokio::select! {
            r = oauth::flow::authorize_full(self.tokens.oauth(), provider, consent_extra, None, signup, open_url) => r?,
            _ = self.oauth_cancel.notified() => {
                return Err(CoreError::Auth("sign-in cancelled".into()));
            }
        };
        let servers = match provider {
            Provider::Gmail => &accounts::providers::GMAIL,
            Provider::Microsoft => &accounts::providers::MICROSOFT,
            Provider::Emayler => &accounts::providers::EMAYLER,
            Provider::Imap => return Err(CoreError::Auth("not an oauth provider".into())),
        };

        // Signing in once more with an account that is already here renews it.
        let email = outcome.email.clone();
        let known = self
            .db
            .read(move |conn| repo::accounts::by_email(conn, &email))
            .await?;
        if let Some(known) = known {
            if known.provider != provider || known.auth_kind != AuthKind::Oauth2 {
                tracing::warn!(
                    ?provider,
                    "oauth: this address is already added another way"
                );
                return Err(CoreError::Auth(format!(
                    "{} is already added to Slim Email",
                    known.email
                ))
                .localized("account_exists"));
            }
            self.tokens
                .store_initial(
                    known.id,
                    outcome.access_token,
                    outcome.expires_in,
                    outcome.refresh_token,
                )
                .await?;
            return self.resume_account(known.id).await;
        }

        let email = outcome.email.clone();
        let name = outcome.name.clone();
        let id = self
            .db
            .write(move |conn| {
                repo::accounts::insert(
                    conn,
                    &repo::accounts::NewAccount {
                        email: &email,
                        display_name: name.as_deref(),
                        provider,
                        auth_kind: AuthKind::Oauth2,
                        username: &email,
                        imap_host: servers.imap_host,
                        imap_port: servers.imap_port,
                        smtp_host: servers.smtp_host,
                        smtp_port: servers.smtp_port,
                        imap_security: ImapSecurity::Tls,
                        trusted_certificate: None,
                    },
                )
            })
            .await?;

        self.tokens
            .store_initial(
                id,
                outcome.access_token,
                outcome.expires_in,
                outcome.refresh_token,
            )
            .await?;

        let cfg = self
            .db
            .read(move |conn| repo::accounts::get_config(conn, id))
            .await?
            .ok_or_else(|| CoreError::NotFound("account".into()))?;
        self.spawn_actor(cfg).await;
        if provider == Provider::Microsoft {
            self.connect_microsoft_calendar_quietly(id);
        }

        self.db
            .read(move |conn| repo::accounts::get(conn, id))
            .await?
            .ok_or_else(|| CoreError::NotFound("account".into()))
    }

    /// Re-run the OAuth consent for an existing account whose refresh token was
    /// revoked/expired (state `needs_reauth`) and swap in fresh tokens in place.
    /// Unlike `start_oauth` this never inserts a row: it updates the existing
    /// account's credentials and nudges its (paused) actor to reconnect.
    pub async fn reauth_account(
        &self,
        account_id: i64,
        open_url: impl FnOnce(String) + Send,
    ) -> Result<Account> {
        let account = self
            .db
            .read(move |conn| repo::accounts::get(conn, account_id))
            .await?
            .ok_or_else(|| CoreError::NotFound("account".into()))?;
        // Only OAuth mailboxes reauth through the browser; password/IMAP
        // accounts recover by re-entering credentials in the account editor.
        let consent_extra: &[&str] = match account.provider {
            Provider::Microsoft => &[oauth::providers::MS_CALENDARS_SCOPE],
            // The new tokens replace the old ones, so a connected calendar
            // loses access unless its scope is requested again.
            Provider::Gmail
                if self
                    .db
                    .read(move |conn| repo::caldav::uses_google_calendar(conn, account_id))
                    .await? =>
            {
                &[oauth::providers::GOOGLE_CALENDAR_SCOPE]
            }
            Provider::Gmail | Provider::Emayler => &[],
            Provider::Imap => return Err(CoreError::Auth("not an oauth provider".into())),
        };
        let outcome = tokio::select! {
            // Hint the provider at the account being repaired so the browser
            // preselects it instead of silently reusing whatever session is
            // active (which then fails the email match below).
            r = oauth::flow::authorize_with(self.tokens.oauth(), account.provider, consent_extra, Some(&account.email), open_url) => r?,
            _ = self.oauth_cancel.notified() => {
                return Err(CoreError::Auth("sign-in cancelled".into()));
            }
        };
        // Refuse to graft another mailbox's tokens onto this account. Signing in
        // as a different address is "add account", not "reauth".
        if !outcome.email.eq_ignore_ascii_case(&account.email) {
            return Err(CoreError::Auth(format!(
                "signed in as {} but this account is {}",
                outcome.email, account.email
            )));
        }

        self.tokens
            .store_initial(
                account_id,
                outcome.access_token,
                outcome.expires_in,
                outcome.refresh_token,
            )
            .await?;

        // Accounts added before sign-in asked for the profile name have no
        // sender name; fill it in, but never overwrite one the user set.
        if account.display_name.is_none()
            && let Some(name) = outcome.name
        {
            self.db
                .write(move |conn| repo::accounts::set_display_name(conn, account_id, Some(&name)))
                .await?;
        }

        self.resume_account(account_id).await
    }

    /// Change the password of a password account, for when it was changed at
    /// the mail provider. The new one is tried first and only stored when the
    /// server takes it. Mail, drafts and everything queued stay.
    pub async fn set_account_password(&self, account_id: i64, password: String) -> Result<Account> {
        let config = self
            .db
            .read(move |conn| repo::accounts::get_config(conn, account_id))
            .await?
            .ok_or_else(|| CoreError::NotFound("account".into()))?;
        if config.auth_kind != AuthKind::Password {
            return Err(CoreError::Auth("this account has no password".into()));
        }
        let session = imap::connect_with_security(
            &config.imap_host,
            config.imap_port,
            imap::ImapCredentials::Password {
                user: config.username.clone(),
                password: password.clone(),
            },
            config.imap_security,
            config.trusted_certificate.as_deref(),
        )
        .await?;
        imap::logout(session).await;
        self.credentials()
            .store_async(account_id, Slot::Password, password)
            .await?;
        self.resume_account(account_id).await
    }

    /// After an account's credentials changed: clear needs_reauth and wake its
    /// actor.
    async fn resume_account(&self, account_id: i64) -> Result<Account> {
        // Clear needs_reauth and wake the actor. The reauth pause loop retries
        // its connect on the next SyncNow; if no actor is live (e.g. reauth
        // right after launch), spawn one so the fresh tokens take effect.
        self.db
            .write(move |conn| repo::accounts::set_sync_state(conn, account_id, "idle"))
            .await?;
        let has_handle = self.handles.read().await.contains_key(&account_id);
        if has_handle {
            if let Some(handle) = self.handles.read().await.get(&account_id) {
                handle.send(SyncCmd::SyncNow { complete: None });
            }
        } else {
            let cfg = self
                .db
                .read(move |conn| repo::accounts::get_config(conn, account_id))
                .await?
                .ok_or_else(|| CoreError::NotFound("account".into()))?;
            self.spawn_actor(cfg).await;
        }
        self.nudge_cal(Some(account_id)).await;

        self.db
            .read(move |conn| repo::accounts::get(conn, account_id))
            .await?
            .ok_or_else(|| CoreError::NotFound("account".into()))
    }

    /// Set the sender name used in the From: header (blank clears it, so mail
    /// goes out as the bare address). Sends read it fresh, so it applies to
    /// the next message without restarting the account's actor.
    pub async fn set_account_display_name(&self, account_id: i64, name: &str) -> Result<Account> {
        let name = name.trim();
        if name.chars().count() > repo::accounts::DISPLAY_NAME_MAX_CHARS {
            return Err(CoreError::Other(format!(
                "sender name is longer than {} characters",
                repo::accounts::DISPLAY_NAME_MAX_CHARS
            )));
        }
        if name.chars().any(char::is_control) {
            return Err(CoreError::Other(
                "sender name has a line break or control character".into(),
            ));
        }
        let name = (!name.is_empty()).then(|| name.to_string());
        self.db
            .write(move |conn| {
                repo::accounts::set_display_name(conn, account_id, name.as_deref())?;
                repo::accounts::get(conn, account_id)
            })
            .await?
            .ok_or_else(|| CoreError::NotFound("account".into()))
    }

    pub async fn remove_account(&self, account_id: i64) -> Result<()> {
        if let Some(h) = self.handles.write().await.remove(&account_id) {
            h.send(SyncCmd::Shutdown);
        }
        self.cal_handles.write().await.remove(&account_id);
        self.contacts_handles.write().await.remove(&account_id);
        self.credentials().delete_all(account_id);
        self.db
            .write(move |conn| {
                // Unwind address-book names before the cascade drops the cards.
                repo::carddav::delete_config(conn, account_id)?;
                repo::accounts::delete(conn, account_id)
            })
            .await?;
        let files = self.db.files();
        files.remove(self.paths.mail_dir(account_id)).await;
        files.remove(self.paths.attachments_dir(account_id)).await;
        Ok(())
    }

    pub async fn sync_now(&self, account_id: Option<i64>) -> Result<()> {
        let receivers = {
            let handles = self.handles.read().await;
            match account_id {
                Some(id) => handles
                    .get(&id)
                    .map(|handle| vec![handle.sync_now()])
                    .ok_or_else(|| CoreError::NotFound(format!("account {id}")))?,
                None => handles.values().map(AccountHandle::sync_now).collect(),
            }
        };
        await_sync_passes(receivers, SYNC_NOW_TIMEOUT, "Inbox sync timed out").await
    }

    /// The earliest moment something timed has to happen: a message or retry, a
    /// snoozed conversation, a follow-up, a meeting reminder. It may have
    /// passed. For hosts that stop in between.
    pub async fn next_due(&self) -> Result<Option<i64>> {
        self.db
            .read(|conn| {
                let mut due: Vec<i64> = repo::actions::next_due_at(conn)?.into_iter().collect();
                let timed: Option<i64> = conn.query_row(
                    "SELECT MIN(at) FROM (
                         SELECT MIN(wake_at) AS at FROM snoozes
                         UNION ALL SELECT MIN(remind_at) FROM follow_ups WHERE fired_at IS NULL)",
                    [],
                    |r| r.get(0),
                )?;
                due.extend(timed);
                due.extend(scheduler::next_reminder(conn, now_ms())?);
                Ok(due.into_iter().min())
            })
            .await
    }

    /// Check every account once and do all that is due, for hosts that run only
    /// now and then. True: every account finished its pass and nothing is left
    /// to do now. False: the time ran out first.
    pub async fn check_now(&self, timeout: std::time::Duration) -> Result<bool> {
        let work = async {
            self.notify_ui_ready();
            let accounts = self
                .db
                .read(|c| repo::accounts::list_configs(c))
                .await?
                .len();
            let pause = std::time::Duration::from_millis(200);
            // The accounts' tasks start in the background.
            while self.handles.read().await.len() < accounts {
                tokio::time::sleep(pause).await;
            }
            scheduler::tick(
                &self.db,
                &self.bus,
                &self.handles,
                &self.cal_handles,
                &mut 0,
            )
            .await;
            // One unreachable mail server must not keep the others waiting.
            let (mail, calendars) = tokio::join!(self.sync_now(None), self.calendar_sync_now(None));
            for error in [mail.err(), calendars.err()].into_iter().flatten() {
                tracing::warn!("a check was incomplete: {error}");
            }
            loop {
                let busy: bool = self
                    .db
                    .read(|conn| {
                        Ok(conn.query_row(
                            "SELECT EXISTS (SELECT 1 FROM pending_actions
                             WHERE state = 'inflight'
                                OR (state = 'pending' AND COALESCE(not_before, 0) <= ?1))",
                            [now_ms()],
                            |r| r.get(0),
                        )?)
                    })
                    .await?;
                if !busy {
                    return Ok(());
                }
                tokio::time::sleep(pause).await;
            }
        };
        match tokio::time::timeout(timeout, work).await {
            Ok(result) => result.map(|()| true),
            Err(_) => Ok(false),
        }
    }

    pub async fn get_sync_status(&self) -> Result<Vec<SyncStatus>> {
        let accounts = self.db.read(|conn| repo::accounts::list(conn)).await?;
        let mut statuses = Vec::with_capacity(accounts.len());
        for account in accounts {
            statuses.push(sync::engine::status_for_account(&self.db, account.id).await?);
        }
        Ok(statuses)
    }

    // ---------- reading ----------

    pub async fn list_threads(
        &self,
        view: View,
        split_id: Option<i64>,
        account_id: Option<i64>,
        label_id: Option<i64>,
        folder_id: Option<i64>,
        cursor: Option<i64>,
        limit: i64,
    ) -> Result<ThreadPage> {
        use repo::threads::TabFilter;
        // A category label filters to its single resolved tab; a manual label is
        // a cross-cutting filter. Split conventions: -1 = Important, -2 = Other,
        // positive ids = custom split tabs.
        let tab = if let Some(lid) = label_id {
            let is_auto = self
                .db
                .read(move |conn| Ok(repo::labels::get(conn, lid)?.map(|l| l.is_auto)))
                .await?
                .unwrap_or(false);
            Some(if is_auto {
                TabFilter::AutoLabel(lid)
            } else {
                TabFilter::ManualLabel(lid)
            })
        } else {
            match split_id {
                Some(-1) => Some(TabFilter::Important),
                Some(-2) => Some(TabFilter::Other),
                Some(id) if id > 0 => Some(TabFilter::Split(id)),
                _ => None,
            }
        };
        self.db
            .read(move |conn| {
                repo::threads::list(
                    conn,
                    &repo::threads::ListArgs {
                        view,
                        tab,
                        account_id,
                        folder_id,
                        cursor,
                        limit: limit.clamp(1, 200),
                    },
                )
            })
            .await
    }

    pub async fn get_thread(&self, thread_id: i64) -> Result<ThreadDetail> {
        let t0 = std::time::Instant::now();
        let mut detail = self
            .db
            .read(move |conn| {
                let thread = repo::threads::get_summary(conn, thread_id)?
                    .ok_or_else(|| CoreError::NotFound(format!("thread {thread_id}")))?;
                let messages = repo::messages::list_for_thread(conn, thread_id)?;
                Ok(ThreadDetail { thread, messages })
            })
            .await?;
        let t_db = t0.elapsed();
        // Resolve embedded cid: images to data: URIs so they render in the
        // sandboxed iframe (which can't fetch cid: URLs). Batched: one DB
        // read and one encode pass for the whole thread.
        let pairs: Vec<(i64, String)> = detail
            .messages
            .iter_mut()
            .filter_map(|m| m.html_body.take().map(|h| (m.id, h)))
            .collect();
        let mut resolved = self.inline_cid_images_batch(thread_id, pairs).await;
        for m in &mut detail.messages {
            if let Some(html) = resolved.remove(&m.id) {
                m.html_body = Some(html);
            }
        }
        let t_cid = t0.elapsed() - t_db;
        // Kick off priority fetches for any unfetched bodies. "fetching" is
        // re-nudged too: a fetch command can be dropped (offline, reconnect),
        // and the fetch itself is idempotent once the body is cached. Request
        // newest-first: the last message is the one expanded on open, so it
        // leads the batch and its body fills in first.
        for m in detail.messages.iter().rev() {
            if m.body_state == "none" || m.body_state == "fetching" {
                self.request_body(m.account_id, m.id).await;
            }
        }
        let html_bytes: usize = detail
            .messages
            .iter()
            .filter_map(|m| m.html_body.as_ref().map(String::len))
            .sum();
        tracing::debug!(
            "get_thread {thread_id}: {} msgs, {html_bytes}B html, db {t_db:?}, cid {t_cid:?}, total {:?}",
            detail.messages.len(),
            t0.elapsed()
        );
        Ok(detail)
    }

    async fn request_body(&self, account_id: i64, message_id: i64) {
        let _ = self
            .db
            .write(move |conn| repo::messages::set_body_state(conn, message_id, "fetching"))
            .await;
        self.nudge(Some(account_id), || SyncCmd::FetchBody { message_id })
            .await;
    }

    /// Recover the original addressing or complete forward before a draft is opened.
    pub async fn prepare_compose_source(
        &self,
        message_id: i64,
        forward: bool,
    ) -> Result<MessageDetail> {
        let mut detail = self
            .db
            .read(move |conn| repo::messages::detail(conn, message_id))
            .await?;
        let needs_reply_to = !forward && !detail.is_outgoing && detail.reply_to.is_none();
        if needs_reply_to {
            let row = self
                .db
                .read(move |conn| repo::messages::get_row(conn, message_id))
                .await?;
            if let Some(path) = row.and_then(|r| r.raw_path)
                && let Ok(raw) = self.db.files().read(&path).await
                && let Ok(headers) = crate::mime::parse_header_block(&raw)
            {
                self.db
                    .write(move |conn| {
                        conn.execute(
                            "UPDATE messages SET reply_to_json=?2 WHERE id=?1 AND raw_path=?3",
                            rusqlite::params![
                                message_id,
                                serde_json::to_string(&headers.reply_to)?,
                                path
                            ],
                        )?;
                        Ok(())
                    })
                    .await?;
                detail = self
                    .db
                    .read(move |conn| repo::messages::detail(conn, message_id))
                    .await?;
            }
        }
        if (needs_reply_to && detail.reply_to.is_none())
            || (forward && detail.body_state != "cached")
        {
            let handle = self
                .handles
                .read()
                .await
                .get(&detail.account_id)
                .cloned()
                .ok_or_else(|| {
                    CoreError::NotFound("original message is unavailable offline".into())
                })?;
            handle.prepare_compose_source(message_id, forward).await?;
            detail = self
                .db
                .read(move |conn| repo::messages::detail(conn, message_id))
                .await?;
        }
        if forward {
            if detail.body_state != "cached" {
                return Err(CoreError::NotFound("original body".into()));
            }
            if let Some(html) = detail.html_body.take() {
                let html = self.inline_cid_images(message_id, html).await;
                if crate::mime::has_cid_src(&html) {
                    return Err(CoreError::NotFound(
                        "an embedded image in the original message is unavailable".into(),
                    ));
                }
                detail.html_body = Some(html);
            }
        } else if !detail.is_outgoing && detail.reply_to.is_none() {
            return Err(CoreError::NotFound("original reply headers".into()));
        }
        Ok(detail)
    }

    pub async fn get_body(&self, message_id: i64) -> Result<MessageDetail> {
        let mut detail = self
            .db
            .read(move |conn| repo::messages::detail(conn, message_id))
            .await?;
        if detail.body_state == "none" || detail.body_state == "fetching" {
            self.request_body(detail.account_id, message_id).await;
        }
        if let Some(html) = detail.html_body.take() {
            detail.html_body = Some(self.inline_cid_images(message_id, html).await);
        }
        Ok(detail)
    }

    /// Newest message of `thread_id` that can be unsubscribed from, or None
    /// when the thread genuinely offers no list unsubscribe.
    ///
    /// The stored column alone is not enough to answer this: mail synced before
    /// List-Unsubscribe joined the IMAP header fetch has NULL there even when
    /// the cached raw message carries the header. So on a miss, re-read the
    /// raws we already have on disk (newest first) and persist the first header
    /// found, rather than telling the user there is no unsubscribe link.
    pub async fn thread_unsubscribe_message(&self, thread_id: i64) -> Result<Option<i64>> {
        if let Some(id) = self
            .db
            .read(move |conn| repo::messages::thread_unsubscribe_message(conn, thread_id))
            .await?
        {
            return Ok(Some(id));
        }
        let candidates = self
            .db
            .read(move |conn| repo::messages::thread_unsubscribe_candidates(conn, thread_id))
            .await?;
        for (id, raw_path) in candidates {
            let Ok(raw) = self.db.files().read(&raw_path).await else {
                continue;
            };
            let Ok(headers) = crate::mime::parse_header_block(&raw) else {
                continue;
            };
            let Some(list_unsubscribe) = headers.list_unsubscribe else {
                continue;
            };
            let post = headers.list_unsubscribe_post;
            self.db
                .write(move |conn| {
                    repo::messages::set_list_unsubscribe(
                        conn,
                        id,
                        &list_unsubscribe,
                        post.as_deref(),
                    )
                })
                .await?;
            tracing::info!(
                message_id = id,
                thread_id,
                "recovered List-Unsubscribe from raw"
            );
            return Ok(Some(id));
        }
        Ok(None)
    }

    /// Unstarred inbox threads in this message's account that hold mail from
    /// its sender: what "archive their old emails" offers after unsubscribing.
    pub async fn sender_inbox_threads(&self, message_id: i64) -> Result<Vec<i64>> {
        self.db
            .read(move |conn| repo::threads::sender_inbox_threads(conn, message_id))
            .await
    }

    /// Unsubscribe from the list a message came from, preferring the RFC 8058
    /// one-click HTTPS POST, then the RFC 2369 mailto: (sent immediately over
    /// SMTP), and finally handing the URL back for the browser. The returned
    /// outcome states what actually happened so the UI can toast honestly.
    pub async fn unsubscribe_message(&self, message_id: i64) -> Result<UnsubscribeOutcome> {
        let detail = self
            .db
            .read(move |conn| repo::messages::detail(conn, message_id))
            .await?;
        let raw = detail
            .list_unsubscribe
            .ok_or_else(|| CoreError::NotFound("message has no List-Unsubscribe header".into()))?;
        let plan = unsubscribe::plan(&raw, detail.list_unsubscribe_post.as_deref())
            .ok_or_else(|| CoreError::Other("List-Unsubscribe header has no usable URI".into()))?;
        let outcome = match plan {
            unsubscribe::UnsubscribePlan::OneClick { url } => {
                match unsubscribe::post_one_click(&url).await {
                    // The URL and recipient identify the user to the list (and
                    // often carry a token), so only the message id is logged.
                    Ok(()) => {
                        tracing::info!(message_id, "one-click unsubscribe accepted");
                        UnsubscribeOutcome::OneClick
                    }
                    // The endpoint exists but didn't take the POST (blocked
                    // bots, expired token, outage): let the user finish there.
                    Err(e) => {
                        tracing::warn!(message_id, error = %e, "one-click unsubscribe failed; deferring to browser");
                        UnsubscribeOutcome::NeedsBrowser { url }
                    }
                }
            }
            unsubscribe::UnsubscribePlan::Mailto { to, subject, body } => {
                self.send_unsubscribe_mail(detail.account_id, &to, &subject, &body)
                    .await?;
                tracing::info!(message_id, "mailto unsubscribe sent");
                UnsubscribeOutcome::MailtoSent
            }
            unsubscribe::UnsubscribePlan::Browser { url } => {
                UnsubscribeOutcome::NeedsBrowser { url }
            }
        };
        let method = match outcome {
            UnsubscribeOutcome::OneClick => UnsubscribeMethod::OneClick,
            UnsubscribeOutcome::MailtoSent => UnsubscribeMethod::Mailto,
            UnsubscribeOutcome::NeedsBrowser { .. } => UnsubscribeMethod::Browser,
        };
        let (account_id, sender) = (detail.account_id, detail.from.email);
        let at = chrono::Utc::now().timestamp_millis();
        // The unsubscribe already happened; losing the record only costs the
        // Subscriptions page its "Unsubscribed" row.
        if let Err(e) = self
            .db
            .write(move |conn| {
                repo::subscriptions::record_unsubscribe(conn, account_id, &sender, method, at)
            })
            .await
        {
            tracing::warn!(message_id, error = %e, "couldn't record the unsubscribe");
        }
        Ok(outcome)
    }

    /// Bulk senders for the Subscriptions page; `account_id` None = all accounts.
    pub async fn list_subscriptions(
        &self,
        account_id: Option<i64>,
    ) -> Result<Vec<SubscriptionSender>> {
        let now = chrono::Utc::now().timestamp_millis();
        self.db
            .read(move |conn| repo::subscriptions::list(conn, account_id, now))
            .await
    }

    /// Build and send the tiny unsubscribe-request message a mailto: List-
    /// Unsubscribe asks for. Sent directly (not through the pending-action
    /// queue): the user expects an immediate, definite answer, and there is no
    /// draft to reconcile.
    async fn send_unsubscribe_mail(
        &self,
        account_id: i64,
        to: &str,
        subject: &str,
        body: &str,
    ) -> Result<()> {
        let cfg = self
            .db
            .read(move |conn| repo::accounts::get_config(conn, account_id))
            .await?
            .ok_or_else(|| CoreError::NotFound(format!("account {account_id}")))?;
        let from = Address {
            name: cfg.display_name.clone(),
            email: cfg.email.clone(),
        };
        let domain = cfg
            .email
            .split('@')
            .nth(1)
            .unwrap_or("localhost")
            .to_string();
        let recipients = [Address {
            name: None,
            email: to.to_string(),
        }];
        let out = crate::mime::OutgoingMessage {
            from,
            to: &recipients,
            cc: &[],
            bcc: &[],
            subject,
            body_text: body,
            body_html: None,
            in_reply_to: None,
            references: &[],
            message_id_domain: &domain,
            attachments: Vec::new(),
        };
        let (_msg_id, raw) = crate::mime::build_message(&out)?;
        let auth = match cfg.auth_kind {
            AuthKind::Password => crate::smtp::SmtpAuth::Password(
                self.credentials()
                    .load_async(cfg.id, Slot::Password)
                    .await?,
            ),
            AuthKind::Oauth2 => crate::smtp::SmtpAuth::XOAuth2(
                self.tokens.access_token(cfg.id, cfg.provider).await?,
            ),
        };
        crate::smtp::send_raw(&cfg, &auth, &cfg.email, &[to.to_string()], &raw).await
    }

    /// Rewrite `src="cid:…"` references in a message body to `data:` URIs built
    /// from its inline attachments, so embedded images render in the sandboxed
    /// iframe. No-op when the body has no cid: references. On any failure the
    /// original HTML is returned unchanged.
    async fn inline_cid_images(&self, message_id: i64, html: String) -> String {
        if !crate::mime::has_cid_src(&html) {
            return html;
        }
        let atts = self
            .db
            .read(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, content_id, mime_type FROM attachments
                     WHERE message_id = ?1 AND content_id IS NOT NULL
                       AND (part_id IS NOT NULL OR imap_section IS NOT NULL)",
                )?;
                let rows = stmt
                    .query_map(rusqlite::params![message_id], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, Option<String>>(2)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(rows)
            })
            .await;
        let atts = match atts {
            Ok(a) if !a.is_empty() => a,
            _ => return html,
        };
        let mut fetched = Vec::new();
        for (attachment_id, content_id, mime) in atts {
            if let Ok(path) = self.get_attachment(attachment_id).await
                && let Ok(bytes) = self.db.files().read(path).await
            {
                fetched.push((content_id, mime, bytes));
            }
        }
        if fetched.is_empty() {
            return html;
        }
        // Extraction + base64 of (possibly large) image parts is CPU-bound.
        let fallback = html.clone();
        tokio::task::spawn_blocking(move || {
            use base64::Engine;
            let mut map = std::collections::HashMap::new();
            for (content_id, mime, bytes) in fetched {
                let mime = mime.unwrap_or_else(|| "application/octet-stream".to_string());
                let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                map.insert(
                    crate::mime::normalize_cid(&content_id),
                    format!("data:{mime};base64,{b64}"),
                );
            }
            crate::mime::rewrite_cid_src(&html, &map)
        })
        .await
        .unwrap_or(fallback)
    }

    /// Batch variant of `inline_cid_images` for the thread-open path: one DB
    /// read and one encode pass for the whole thread. Only attachments already
    /// on disk are inlined; missing ones are downloaded in the background (a
    /// `MailUpdated` event refreshes the thread when they land) so opening a
    /// thread never waits on the network. Returns every input id mapped to its
    /// (possibly rewritten) HTML.
    async fn inline_cid_images_batch(
        &self,
        thread_id: i64,
        pairs: Vec<(i64, String)>,
    ) -> std::collections::HashMap<i64, String> {
        use std::collections::HashMap;
        let mut out: HashMap<i64, String> = HashMap::new();
        let mut need: Vec<(i64, String)> = Vec::new();
        for (id, html) in pairs {
            if crate::mime::has_cid_src(&html) {
                need.push((id, html));
            } else {
                out.insert(id, html);
            }
        }
        if need.is_empty() {
            return out;
        }

        let ids: Vec<i64> = need.iter().map(|(id, _)| *id).collect();
        let atts = self
            .db
            .read(move |conn| {
                let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                let sql = format!(
                    "SELECT a.message_id, a.id, a.content_id, a.mime_type, a.file_path,
                            a.imap_section, m.mime_plan_json FROM attachments a
                     JOIN messages m ON m.id = a.message_id
                     WHERE a.message_id IN ({placeholders}) AND content_id IS NOT NULL
                       AND (part_id IS NOT NULL OR imap_section IS NOT NULL)"
                );
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt
                    .query_map(rusqlite::params_from_iter(ids.iter()), |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, Option<String>>(3)?,
                            r.get::<_, Option<String>>(4)?,
                            r.get::<_, Option<String>>(5)?,
                            r.get::<_, Option<String>>(6)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(rows)
            })
            .await
            .unwrap_or_default();
        if atts.is_empty() {
            out.extend(need);
            return out;
        }

        let mut fetched: Vec<(i64, String, Option<String>, Vec<u8>)> = Vec::new();
        let mut missing: Vec<i64> = Vec::new();
        for (message_id, attachment_id, content_id, mime, file_path, section, plan) in atts {
            let bytes = match file_path {
                Some(path) => {
                    let bytes = self.db.files().read(&path).await.ok();
                    bytes.and_then(|bytes| {
                        let Some(part) =
                            legacy_attachment_plan(&path, section.as_deref(), plan.as_deref())
                        else {
                            return Some(bytes);
                        };
                        Some(part.recover_cached_bytes(&bytes).ok()?.unwrap_or(bytes))
                    })
                }
                None => None,
            };
            match bytes {
                Some(bytes) => fetched.push((message_id, content_id, mime, bytes)),
                None => missing.push(attachment_id),
            }
        }
        if !missing.is_empty() {
            let core = self.clone();
            self.tasks.spawn(async move {
                let mut any = false;
                for id in missing {
                    any |= core.get_attachment(id).await.is_ok();
                }
                if any {
                    core.bus.emit(CoreEvent::MailUpdated {
                        thread_ids: vec![thread_id],
                    });
                }
            });
        }
        if fetched.is_empty() {
            out.extend(need);
            return out;
        }

        // Extraction + base64 of (possibly large) image parts is CPU-bound.
        let fallback = need.clone();
        let rewritten = tokio::task::spawn_blocking(move || {
            use base64::Engine;
            let mut maps: HashMap<i64, HashMap<String, String>> = HashMap::new();
            for (message_id, content_id, mime, bytes) in fetched {
                let mime = mime.unwrap_or_else(|| "application/octet-stream".to_string());
                let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                maps.entry(message_id).or_default().insert(
                    crate::mime::normalize_cid(&content_id),
                    format!("data:{mime};base64,{b64}"),
                );
            }
            need.into_iter()
                .map(|(id, html)| match maps.get(&id) {
                    Some(map) => {
                        let html = crate::mime::rewrite_cid_src(&html, map);
                        (id, html)
                    }
                    None => (id, html),
                })
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or(fallback);
        out.extend(rewritten);
        out
    }

    pub async fn list_folders(&self, account_id: Option<i64>) -> Result<Vec<FolderInfo>> {
        self.db
            .read(move |conn| repo::folders::list_info(conn, account_id))
            .await
    }

    /// Create an Archive folder on the server for an account with nowhere to
    /// archive to (no Archive and no All Mail), named in the UI `language`.
    /// Does nothing when the account already has one.
    pub async fn create_archive_folder(&self, account_id: i64, language: String) -> Result<()> {
        let has_target = self
            .db
            .read(move |conn| {
                Ok(
                    repo::folders::by_role(conn, account_id, roles::ARCHIVE)?.is_some()
                        || repo::folders::by_role(conn, account_id, roles::ALL)?.is_some(),
                )
            })
            .await?;
        if has_target {
            return Ok(());
        }
        let handle = self
            .handles
            .read()
            .await
            .get(&account_id)
            .cloned()
            .ok_or_else(|| CoreError::NotFound("account is not connected".into()))?;
        let name = crate::sync::folder_map::archive_folder_name(&language);
        handle.create_archive_folder(name.to_string()).await
    }

    // ---------- actions ----------

    pub async fn perform_action(&self, args: PerformActionArgs) -> Result<ActionResult> {
        if args.kind == ActionKind::DeletePermanently {
            return self.delete_trash_threads(args.thread_ids).await;
        }
        let mut action_ids: Vec<i64> = Vec::new();
        let mut touched_accounts: Vec<i64> = Vec::new();

        let request = args.clone();
        let queued = self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;
                let moves = if request.kind == ActionKind::Move {
                    Some(resolve_move_targets(&tx, &request)?)
                } else {
                    None
                };
                let mut queued = Vec::new();
                for thread_id in request.thread_ids {
                    let mut params = request.params.clone();
                    if let (Some(targets), Some(params)) = (&moves, params.as_mut()) {
                        params.target_folder_id = Some(targets[&thread_id]);
                    }
                    queued.extend(apply_thread_action_tx(
                        &tx,
                        thread_id,
                        request.kind,
                        params.as_ref(),
                    )?);
                }
                // undo_last reverts one gesture by created_at proximity, and a
                // large batch takes longer than that window to apply.
                let stamp = now_ms();
                let mut stmt =
                    tx.prepare_cached("UPDATE pending_actions SET created_at = ?1 WHERE id = ?2")?;
                for (aid, _) in &queued {
                    stmt.execute(rusqlite::params![stamp, aid])?;
                }
                drop(stmt);
                tx.commit()?;
                Ok(queued)
            })
            .await?;
        for (aid, account_id) in queued {
            action_ids.push(aid);
            if !touched_accounts.contains(&account_id) {
                touched_accounts.push(account_id);
            }
        }

        self.bus.emit(CoreEvent::MailUpdated {
            thread_ids: args.thread_ids.clone(),
        });
        for acc in touched_accounts {
            self.nudge(Some(acc), || SyncCmd::RunActions).await;
        }
        Ok(ActionResult { action_ids })
    }

    pub async fn undo_last(&self) -> Result<bool> {
        let cutoff = now_ms() - 30_000;
        let last = self
            .db
            .read(move |conn| repo::actions::last_undoable(conn, cutoff))
            .await?;
        let Some(last) = last else { return Ok(false) };
        let ids = self
            .db
            .read(move |conn| repo::actions::gesture_ids(conn, &last))
            .await?;
        self.undo_actions(ids).await?;
        Ok(true)
    }

    /// What [`Core::undo_last`] would undo now, newest first.
    pub async fn undoable(&self) -> Result<Vec<i64>> {
        self.db
            .read(
                |conn| match repo::actions::last_undoable(conn, now_ms() - 30_000)? {
                    Some(last) => repo::actions::gesture_ids(conn, &last),
                    None => Ok(Vec::new()),
                },
            )
            .await
    }

    /// Undo these actions in the order given, newest first. False: there was
    /// nothing to undo.
    pub async fn undo_actions(&self, ids: Vec<i64>) -> Result<bool> {
        if ids.is_empty() {
            return Ok(false);
        }
        let undone_threads = self
            .db
            .write(move |conn| {
                let mut threads = Vec::new();
                for id in ids {
                    if let Some(action) = repo::actions::get(conn, id)?
                        && let Some(tid) = revert_action(conn, &action)?
                        && !threads.contains(&tid)
                    {
                        threads.push(tid);
                    }
                }
                Ok(threads)
            })
            .await?;

        if !undone_threads.is_empty() {
            self.bus.emit(CoreEvent::MailUpdated {
                thread_ids: undone_threads,
            });
        }
        self.nudge(None, || SyncCmd::RunActions).await;
        Ok(true)
    }

    pub async fn cancel_send(&self, action_id: i64) -> Result<bool> {
        self.db
            .write(move |conn| repo::actions::try_cancel(conn, action_id))
            .await
    }

    /// "Send now": make a queued send due immediately (skip the remaining undo
    /// window) and nudge its actor. Returns false if it was already sent or
    /// cancelled.
    pub async fn send_now(&self, action_id: i64) -> Result<bool> {
        let account_id = self
            .db
            .write(move |conn| repo::actions::expedite(conn, action_id))
            .await?;
        match account_id {
            Some(account_id) => {
                self.nudge(Some(account_id), || SyncCmd::RunActions).await;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    // ---------- compose ----------

    fn staging(&self) -> files::Staging {
        files::Staging {
            dir: self.paths.draft_attachments_dir(),
            files: self.db.files().clone(),
        }
    }

    pub fn role(&self) -> SyncRole {
        self.role
    }

    /// Where an uploaded file is kept, under its content's name. Drafts refer
    /// to it by this path.
    pub fn blob_path(&self, id: &BlobId) -> std::path::PathBuf {
        self.paths
            .draft_attachments_dir()
            .join("blobs")
            .join(self.db.files().blob_name(id))
    }

    /// How many bytes a kept file has. `None`: it isn't here.
    pub async fn blob_size(&self, id: &BlobId) -> Option<u64> {
        let path = self.blob_path(id);
        if !self.db.files().is_here(&path).await {
            return None;
        }
        let stored = tokio::fs::metadata(&path).await.ok()?;
        Some(self.db.files().plain_len(stored.len()))
    }

    pub async fn has_blob(&self, id: &BlobId) -> bool {
        self.db.files().is_here(self.blob_path(id)).await
    }

    /// Files of drafts that this copy doesn't have yet.
    pub async fn missing_draft_files(&self) -> Result<Vec<BlobId>> {
        let paths: Vec<String> = self
            .db
            .read(|c| {
                let mut stmt = c.prepare("SELECT DISTINCT file_path FROM draft_attachments")?;
                let rows = stmt.query_map([], |r| r.get::<_, Option<String>>(0))?;
                Ok(rows.flatten().flatten().collect())
            })
            .await?;
        let mut missing = Vec::new();
        for path in paths {
            let path = std::path::PathBuf::from(path);
            if tokio::fs::try_exists(&path).await.unwrap_or(false) {
                continue;
            }
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            missing.extend(self.db.files().blob_named(&name));
        }
        Ok(missing)
    }

    pub async fn blob_bytes(&self, id: &BlobId) -> Result<Vec<u8>> {
        Ok(self.db.files().read(self.blob_path(id)).await?)
    }

    /// Keep a file picked for a draft by its content, and return its name. A
    /// kept file, downloaded or not, is recognised by its path.
    pub async fn keep_as_blob(&self, path: &str) -> Result<BlobId> {
        use sha2::Digest;
        if let Some(id) = blob_at(&self.staging(), path) {
            return Ok(id);
        }
        let staged = stage_draft_attachment(&self.staging(), path, "attachment").await?;
        let bytes = self.db.files().read(&staged).await?;
        let id = BlobId::from_digest(&sha2::Sha256::digest(&bytes).into());
        self.store_blob(&id, &bytes).await?;
        Ok(id)
    }

    /// Whether an attachment can be opened without asking the server.
    pub async fn attachment_is_here(&self, attachment_id: i64) -> Result<bool> {
        let path: Option<String> = self
            .db
            .read(move |conn| {
                Ok(conn
                    .query_row(
                        "SELECT file_path FROM attachments WHERE id = ?1",
                        [attachment_id],
                        |r| r.get(0),
                    )
                    .optional()?
                    .flatten())
            })
            .await?;
        Ok(match path {
            Some(path) => self.db.files().is_here(path).await,
            None => false,
        })
    }

    /// Keep an attachment downloaded from the server.
    pub async fn store_attachment(&self, attachment_id: i64, bytes: &[u8]) -> Result<()> {
        self.keep_attachment(attachment_id, bytes).await.map(|_| ())
    }

    /// Where a copy gets attachments that aren't on this device yet, also the
    /// pictures inside a message.
    pub async fn set_remote_files(&self, remote: RemoteFiles) {
        *self.remote_files.write().await = Some(remote);
    }

    async fn keep_attachment(&self, attachment_id: i64, bytes: &[u8]) -> Result<String> {
        let (account_id, filename): (i64, Option<String>) = self
            .db
            .read(move |conn| {
                Ok(conn.query_row(
                    "SELECT m.account_id, a.filename FROM attachments a
                     JOIN messages m ON m.id = a.message_id WHERE a.id = ?1",
                    [attachment_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .await?;
        let dir = self
            .paths
            .attachments_dir(account_id)
            .join(attachment_id.to_string());
        tokio::fs::create_dir_all(&dir).await?;
        let path = dir.join(safe_filename(filename.as_deref().unwrap_or("attachment")));
        self.db.files().write(&path, bytes).await?;
        let path = path.to_string_lossy().into_owned();
        let kept = path.clone();
        self.db
            .write(move |conn| {
                conn.execute(
                    "UPDATE attachments SET file_path = ?2 WHERE id = ?1",
                    rusqlite::params![attachment_id, path],
                )?;
                Ok(())
            })
            .await?;
        Ok(kept)
    }

    /// Keep an uploaded file. False: `bytes` are not what `id` names.
    pub async fn store_blob(&self, id: &BlobId, bytes: &[u8]) -> Result<bool> {
        use sha2::Digest;
        if BlobId::from_digest(&sha2::Sha256::digest(bytes).into()) != *id {
            return Ok(false);
        }
        let _guard = self.blobs.lock().await;
        let path = self.blob_path(id);
        // Noted before the file is written, so that none is ever forgotten.
        let (key, name) = (path.to_string_lossy().into_owned(), id.clone());
        self.db
            .write(move |conn| {
                conn.execute(
                    "INSERT INTO sync_blobs (path, blob, kept_at) VALUES (?1, ?2, ?3)
                     ON CONFLICT DO UPDATE SET kept_at = excluded.kept_at",
                    rusqlite::params![key, name.as_str(), now_ms()],
                )?;
                Ok(())
            })
            .await?;
        if self.has_blob(id).await {
            return Ok(true);
        }
        let dir = self.paths.draft_attachments_dir().join("blobs");
        tokio::fs::create_dir_all(&dir).await?;
        // Whole or not at all: a half-written file would count as uploaded.
        let part = dir.join(format!("{}.part", crate::mime::rand_token()));
        self.db.files().write(&part, bytes).await?;
        tokio::fs::rename(&part, &path).await?;
        Ok(true)
    }

    /// [`Core::store_blob`] for a host that received the bytes into a file. The
    /// caller removes that file.
    pub async fn store_blob_file(&self, id: &BlobId, from: &std::path::Path) -> Result<bool> {
        self.store_blob(id, &tokio::fs::read(from).await?).await
    }

    /// Remove uploaded files that no draft has used since `before` (ms). A
    /// file may be uploaded a while before the change that uses it, so leave a
    /// day or more. Returns how many.
    pub async fn prune_blobs(&self, before: i64) -> Result<usize> {
        let _guard = self.blobs.lock().await;
        let unused: Vec<String> = self
            .db
            .write(move |conn| {
                Ok(conn
                    .prepare(
                        "DELETE FROM sync_blobs WHERE kept_at < ?1
                           AND NOT EXISTS (SELECT 1 FROM draft_attachments d
                                           WHERE d.file_path = sync_blobs.path)
                         RETURNING path",
                    )?
                    .query_map([before], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?)
            })
            .await?;
        for path in &unused {
            self.db.files().remove(path).await;
        }
        Ok(unused.len())
    }

    /// Keep a file for a draft and return the entry [`Core::save_draft`]
    /// takes. For hosts that receive files as bytes.
    pub async fn stage_file(&self, filename: &str, bytes: &[u8]) -> Result<DraftAttachmentIn> {
        let staging = self.staging();
        tokio::fs::create_dir_all(&staging.dir).await?;
        let root = tokio::fs::canonicalize(&staging.dir).await?;
        let path = new_staged_path(&root, filename).await?;
        staging.files.write(&path, bytes).await?;
        Ok(DraftAttachmentIn {
            file_path: path.to_string_lossy().into_owned(),
            filename: filename.to_owned(),
        })
    }

    pub async fn save_draft(&self, args: SaveDraftArgs) -> Result<i64> {
        // Stage every attachment into an app-managed dir up front, so the paths
        // persisted to `draft_attachments` (and later read at dispatch) are
        // always files the app itself copied - never an arbitrary path handed
        // in by the frontend. Snapshotting here also fixes the sent bytes at
        // compose time rather than whatever the source file becomes later.
        let staging = self.staging();
        let mut staged: Vec<crate::models::DraftAttachmentIn> =
            Vec::with_capacity(args.attachments.len());
        for att in &args.attachments {
            let file_path = stage_draft_attachment(&staging, &att.file_path, &att.filename).await?;
            staged.push(crate::models::DraftAttachmentIn {
                file_path,
                filename: att.filename.clone(),
            });
        }
        let (draft_id, thread_ids, moved_account) = self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;

                let result = persist_draft(&tx, args, &staged)?;
                tx.commit()?;
                Ok(result)
            })
            .await?;
        self.bus.emit(CoreEvent::MailUpdated { thread_ids });
        if let Some(account_id) = moved_account {
            self.nudge(Some(account_id), || SyncCmd::RunActions).await;
        }
        Ok(draft_id)
    }

    /// Load the complete editable state for a saved draft. Message detail omits
    /// Bcc and app-managed attachment paths, so reopening from the rendered
    /// message alone would silently lose both on the next save.
    pub async fn get_draft(&self, draft_id: i64) -> Result<SaveDraftArgs> {
        self.db.read(move |conn| load_draft(conn, draft_id)).await
    }

    /// Opening for editing explicitly withdraws a scheduled send while SMTP can still be cancelled.
    pub async fn reopen_draft(&self, draft_id: i64) -> Result<SaveDraftArgs> {
        let (draft, cancelled_action, cancelled_thread) = self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;
                let mut draft = load_draft(&tx, draft_id)?;
                let pending = tx
                    .query_row(
                        "SELECT id, not_before FROM pending_actions WHERE kind = 'send' AND message_id = ?1
                 AND state IN ('pending', 'inflight') AND send_phase IS NULL",
                        [draft_id],
                        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
                    )
                    .optional()?;
                if let Some((action_id, _)) = pending
                    && !repo::actions::try_cancel(&tx, action_id)?
                {
                    return Err(CoreError::ActionDeferred("delivery in progress".into())
                        .localized("draft_delivery_in_progress"));
                }
                // Editing a scheduled email keeps its time (#218): Send
                // schedules it again for then. A send still in its undo
                // window was meant to go now, so it keeps none.
                if let Some((_, not_before)) = pending
                    && not_before > now_ms() + 60_000
                {
                    tx.execute(
                        "UPDATE drafts_meta SET planned_send_at = ?2 WHERE message_id = ?1",
                        rusqlite::params![draft_id, not_before],
                    )?;
                    draft.planned_send_at = Some(not_before);
                }
                let pending = pending.map(|(id, _)| id);
                // An in-flight or unresolved delivery must not be edited in place.
                let row = editable_draft(&tx, draft_id)?;
                tx.commit()?;
                Ok((draft, pending, pending.and(row.thread_id)))
            })
            .await?;
        if let Some(action_id) = cancelled_action {
            self.bus.emit(CoreEvent::ActionState {
                action_id,
                kind: "send".into(),
                state: "cancelled".into(),
                error: None,
                message_key: None,
            });
        }
        if let Some(thread_id) = cancelled_thread {
            self.bus.emit(CoreEvent::MailUpdated {
                thread_ids: vec![thread_id],
            });
        }
        Ok(draft)
    }

    pub async fn delete_draft(&self, draft_id: i64) -> Result<()> {
        let (thread_id, nudge_account, cancelled_action) = self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;
                let row = tx
                    .query_row(
                        "SELECT m.account_id, m.thread_id, m.folder_id, m.uid, m.is_draft,
                                COALESCE(f.role, '')
                         FROM messages m LEFT JOIN folders f ON f.id = m.folder_id
                         WHERE m.id = ?1",
                        rusqlite::params![draft_id],
                        |row| {
                            Ok((
                                row.get::<_, i64>(0)?,
                                row.get::<_, Option<i64>>(1)?,
                                row.get::<_, Option<i64>>(2)?,
                                row.get::<_, Option<i64>>(3)?,
                                row.get::<_, i64>(4)? != 0,
                                row.get::<_, String>(5)?,
                            ))
                        },
                    )
                    .optional()?
                    .ok_or_else(|| CoreError::NotFound("draft".into()))?;
                if !row.4 {
                    return Err(CoreError::NotFound("draft".into()));
                }

                // A discard may withdraw a queued send, but must not erase the
                // draft while the server is receiving or acknowledging its bytes.
                let sending = tx
                    .query_row(
                        "SELECT id, send_phase FROM pending_actions WHERE message_id = ?1
                     AND kind = 'send' AND state IN ('pending', 'inflight')",
                        [draft_id],
                        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?)),
                    )
                    .optional()?;
                let cancelled_action = if let Some((action, phase)) = sending {
                    if phase.is_some() || !repo::actions::try_cancel(&tx, action)? {
                        return Err(CoreError::ActionDeferred("delivery in progress".into())
                            .localized("draft_delivery_in_progress"));
                    }
                    Some(action)
                } else {
                    None
                };
                let mut nudge_account = None;
                if row.3.is_some() && row.5 != roles::TRASH {
                    // This draft exists on IMAP. Move it optimistically and
                    // queue the matching remote move so the next sync cannot
                    // resurrect the local row in Drafts.
                    let trash = repo::folders::by_role(&tx, row.0, roles::TRASH)?
                        .ok_or_else(|| CoreError::NotFound("no trash folder".into()))?;
                    let payload = move_identity_payload(&tx, draft_id, row.2, row.3, trash.id)?;
                    repo::messages::set_uid_and_folder(&tx, draft_id, trash.id, None)?;
                    repo::actions::enqueue(
                        &tx,
                        row.0,
                        "trash",
                        Some(draft_id),
                        row.1,
                        &payload,
                        None,
                    )?;
                    nudge_account = Some(row.0);
                } else {
                    // Purely local drafts have no remote copy to preserve.
                    repo::messages::delete(&tx, draft_id)?;
                }
                if let Some(tid) = row.1 {
                    repo::threads::recompute(&tx, tid)?;
                }
                tx.commit()?;
                Ok((row.1, nudge_account, cancelled_action))
            })
            .await?;
        if let Some(action_id) = cancelled_action {
            self.bus.emit(CoreEvent::ActionState {
                action_id,
                kind: "send".into(),
                state: "cancelled".into(),
                error: None,
                message_key: None,
            });
        }
        if let Some(thread_id) = thread_id {
            self.bus.emit(CoreEvent::MailUpdated {
                thread_ids: vec![thread_id],
            });
        }
        if let Some(account_id) = nudge_account {
            self.nudge(Some(account_id), || SyncCmd::RunActions).await;
        }
        Ok(())
    }

    pub async fn queue_send(&self, args: QueueSendArgs) -> Result<QueueSendResult> {
        let settings = self.db.read(|conn| repo::settings::get(conn)).await?;
        let dispatch_at = args
            .send_at
            .unwrap_or_else(|| now_ms() + settings.undo_send_seconds * 1000);

        let draft_id = args.draft_id;
        let follow_up_at = args.follow_up_at;
        let (action_id, account_id, dispatch_at) = self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;
                ensure_draft_content_available(&tx, draft_id)?;
                let result = repo::actions::queue_send(&tx, draft_id, dispatch_at)?;
                if let Some(at) = follow_up_at {
                    repo::follow_ups::set(&tx, draft_id, at.max(result.2))?;
                }
                tx.commit()?;
                Ok(result)
            })
            .await?;

        self.wake_queued_send(account_id, dispatch_at);
        Ok(QueueSendResult {
            action_id,
            dispatch_at,
            send_from: match self.role {
                SyncRole::Replica => SendFrom::Waiting,
                _ => SendFrom::Device,
            },
        })
    }

    fn wake_queued_send(&self, account_id: i64, dispatch_at: i64) {
        // Fire exactly when the send comes due instead of waiting for the
        // scheduler's next tick (up to TICK_SECS of extra slop, which made even
        // an immediate send feel sluggish). The scheduler still covers restarts
        // and any timer this task misses. Only armed for near-term sends; far
        // future "send later" relies on the scheduler so we don't hold a task
        // sleeping for hours.
        let delay_ms = (dispatch_at - now_ms()).max(0);
        if delay_ms <= 15 * 60 * 1000 {
            let core = self.clone();
            self.tasks.spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(delay_ms as u64)).await;
                core.nudge(Some(account_id), || SyncCmd::RunActions).await;
            });
        }
    }

    /// Return a stable cached attachment path; what is there is encrypted when
    /// the database is ([`Core::attachment_bytes`] reads it). Legacy messages extract from
    /// their raw MIME; selectively-cached messages download only the requested
    /// IMAP section through the priority reader.
    pub async fn get_attachment(&self, attachment_id: i64) -> Result<String> {
        let fetch_lock = {
            let mut locks = self.attachment_locks.lock().await;
            match locks.get(&attachment_id).and_then(std::sync::Weak::upgrade) {
                Some(lock) => lock,
                None => {
                    let lock = Arc::new(tokio::sync::Mutex::new(()));
                    locks.insert(attachment_id, Arc::downgrade(&lock));
                    lock
                }
            }
        };
        let _fetch_guard = fetch_lock.lock().await;

        // This check deliberately happens after acquiring the single-flight
        // lock: a concurrent caller may just have populated `file_path`.
        let (source, filename, mime_type, file_path, plan, staged_path) = self
            .db
            .read(move |conn| {
                conn.query_row(
                    "SELECT a.message_id, a.part_id, a.imap_section, a.filename, a.mime_type,
                            a.file_path, m.mime_plan_json, d.file_path, m.account_id, m.folder_id, m.uid, f.uidvalidity, a.staged_id FROM attachments a
                     JOIN messages m ON m.id = a.message_id
                     LEFT JOIN folders f ON f.id = m.folder_id
                     LEFT JOIN draft_attachments d ON d.id = a.staged_id AND d.draft_id = m.id
                       AND m.is_outgoing = 1 AND m.is_draft = 0
                     WHERE a.id = ?1",
                    rusqlite::params![attachment_id],
                    |r| {
                        Ok((
                            AttachmentSource {
                                attachment_id, message_id: r.get(0)?, part: r.get(1)?, section: r.get(2)?,
                                account_id: r.get(8)?, folder_id: r.get(9)?, uid: r.get(10)?, validity: r.get(11)?, staged_id: r.get(12)?,
                            },
                            r.get::<_, Option<String>>(3)?,
                            r.get::<_, Option<String>>(4)?,
                            r.get::<_, Option<String>>(5)?,
                            r.get::<_, Option<String>>(6)?,
                            r.get::<_, Option<String>>(7)?,
                        ))
                    },
                )
                .map_err(Into::into)
            })
            .await?;

        if let Some(path) = file_path
            && self.db.files().is_here(&path).await
            && let Ok(meta) = tokio::fs::metadata(&path).await
        {
            let old_part =
                legacy_attachment_plan(&path, source.section.as_deref(), plan.as_deref())
                    .filter(|part| part.may_have_wire_bytes(self.db.files().plain_len(meta.len())));
            let repaired = match old_part {
                Some(part) => part.recover_cached_bytes(&self.db.files().read(&path).await?),
                None => Ok(None),
            };
            match repaired {
                Ok(Some(bytes)) => {
                    source
                        .publish(&self.db, std::path::PathBuf::from(&path), &bytes)
                        .await?;
                    return Ok(path);
                }
                Ok(None) => {
                    quarantine::mark(std::path::Path::new(&path))?;
                    return Ok(path);
                }
                // Try the raw message or fetch the part again. Keep the old
                // file until a complete replacement has been obtained.
                Err(_) => {}
            }
        }

        let remote = self.remote_files.read().await.clone();
        if let Some(remote) = remote {
            let bytes = remote(attachment_id).await?;
            let path = self.keep_attachment(attachment_id, &bytes).await?;
            quarantine::mark(std::path::Path::new(&path))?;
            return Ok(path);
        }

        let message_id = source.message_id;
        let row = self
            .db
            .read(move |conn| repo::messages::get_row(conn, message_id))
            .await?
            .ok_or_else(|| CoreError::NotFound("message".into()))?;

        // Prefer the legacy raw cache when it is healthy. If its file was
        // removed/corrupted but this row also has an IMAP section, safely fall
        // through to the remote section instead of making the attachment
        // permanently inaccessible because of a stale `raw_path`.
        // Materialize a separate, normal attachment cache file. Opening it in
        // an editor must never hand out the original snapshot used by drafts.
        let staged = if let Some(path) = staged_path
            && self.db.files().is_here(&path).await
            && let (Ok(path), Ok(root)) = (
                tokio::fs::canonicalize(path).await,
                tokio::fs::canonicalize(self.paths.draft_attachments_dir()).await,
            )
            && path.starts_with(root)
        {
            self.db.files().read(path).await.ok()
        } else {
            None
        };
        let local = match (staged, row.raw_path.as_ref(), source.part.as_deref()) {
            (Some(bytes), _, _) => Some((bytes, None)),
            (None, Some(raw_path), Some(part_id)) => match self.db.files().read(raw_path).await {
                Ok(raw) => match crate::mime::extract_attachment(&raw, part_id) {
                    Ok(value) => Some(value),
                    Err(error) if source.section.is_none() => return Err(error),
                    Err(_) => None,
                },
                Err(error) if source.section.is_none() => return Err(error.into()),
                Err(_) => None,
            },
            (None, Some(_), None) if source.section.is_none() => {
                return Err(CoreError::NotFound("attachment part".into()));
            }
            _ => None,
        };
        let (bytes, parsed_name) = if let Some(value) = local {
            value
        } else {
            let handle = self
                .handles
                .read()
                .await
                .get(&row.account_id)
                .cloned()
                .ok_or_else(|| CoreError::NotFound(format!("account {}", row.account_id)))?;
            (handle.fetch_attachment(attachment_id).await?, None)
        };

        let mut safe_name = safe_filename(
            &filename
                .map(|name| crate::mime::decode_encoded_words(&name))
                .or(parsed_name)
                .unwrap_or_else(|| format!("attachment-{attachment_id}")),
        );
        // Invites and other body parts often carry no filename; give the temp
        // file an extension from its MIME type so opening it hands off to the
        // right app (a `text/calendar` part becomes `*.ics`, not a bare name
        // the OS opens in a text editor or refuses to open at all).
        if std::path::Path::new(&safe_name).extension().is_none()
            && let Some(ext) = mime_type.as_deref().and_then(ext_for_mime)
        {
            safe_name.push('.');
            safe_name.push_str(ext);
        }
        let dir = self
            .paths
            .attachments_dir(row.account_id)
            .join("decoded")
            .join(attachment_id.to_string());
        tokio::fs::create_dir_all(&dir).await?;
        let path = dir.join(&safe_name);
        // Defense in depth: the cached file must be a direct child of `dir`
        // whatever the platform's path rules make of the name.
        if path.parent() != Some(dir.as_path()) {
            return Err(CoreError::Other("unsafe attachment filename".into()));
        }
        let path_str = path.to_string_lossy().into_owned();
        source.publish(&self.db, path, &bytes).await?;
        Ok(path_str)
    }

    /// Extract an attachment and write it to a caller-chosen destination (the
    /// "download" / save-as path). Reuses `get_attachment` so extraction and
    /// filename handling stay in one place.
    pub async fn save_attachment(&self, attachment_id: i64, dest: String) -> Result<()> {
        let src = self.get_attachment(attachment_id).await?;
        self.db.files().export(&src, &dest).await?;
        quarantine::mark(std::path::Path::new(&dest))?;
        Ok(())
    }

    /// An attachment's contents, for hosts whose stored files are encrypted or
    /// out of the interface's reach.
    pub async fn attachment_bytes(&self, attachment_id: i64) -> Result<Vec<u8>> {
        let path = self.get_attachment(attachment_id).await?;
        Ok(self.db.files().read(path).await?)
    }

    /// Extract an attachment in memory and convert it to a safe, inert
    /// preview payload (sanitized HTML / text / cell grid / base64 media).
    pub async fn preview_attachment(
        &self,
        attachment_id: i64,
    ) -> Result<preview::AttachmentPreview> {
        let (filename, mime_type, size) = self
            .db
            .read(move |conn| {
                conn.query_row(
                    "SELECT filename, mime_type, size FROM attachments WHERE id = ?1",
                    rusqlite::params![attachment_id],
                    |r| {
                        Ok((
                            r.get::<_, Option<String>>(0)?,
                            r.get::<_, Option<String>>(1)?,
                            r.get::<_, Option<i64>>(2)?,
                        ))
                    },
                )
                .map_err(Into::into)
            })
            .await?;
        if size.is_some_and(|value| value > preview::MAX_PREVIEW_BYTES as i64) {
            return Ok(preview::AttachmentPreview::Unsupported {
                reason: "too_large".into(),
            });
        }
        let bytes = self.attachment_bytes(attachment_id).await?;
        // Parsing untrusted office/spreadsheet formats is CPU-bound; keep it
        // off the async runtime threads.
        let preview = tokio::task::spawn_blocking(move || {
            preview::build_preview(&bytes, filename.as_deref(), mime_type.as_deref())
        })
        .await
        .map_err(|e| CoreError::Other(e.to_string()))?;
        Ok(preview)
    }

    /// Compose "To" autocomplete. `account_id` Some scopes suggestions to the
    /// sending account's own contacts; None returns contacts across all accounts
    /// (the "show contacts from all accounts" setting).
    pub async fn list_contacts(
        &self,
        prefix: String,
        account_id: Option<i64>,
        limit: i64,
    ) -> Result<Vec<Address>> {
        self.db
            .read(move |conn| {
                repo::contacts::autocomplete(conn, &prefix, account_id, limit.clamp(1, 50))
            })
            .await
    }

    /// Contact suggestions for the search screen: every query token must match
    /// (accent-insensitive), ranked by how much the user emails that contact.
    /// Search operators are stripped first so "from:x be" still suggests on "be".
    pub async fn suggest_contacts(
        &self,
        query: String,
        account_id: Option<i64>,
        limit: i64,
    ) -> Result<Vec<ContactSuggestion>> {
        let text = search::parse(&query).text;
        self.db
            .read(move |conn| repo::contacts::suggest(conn, &text, account_id, limit.clamp(1, 20)))
            .await
    }

    /// Cancel "remind me if no reply" on a thread (#188).
    pub async fn cancel_follow_up(&self, thread_id: i64) -> Result<()> {
        self.db
            .write(move |conn| repo::follow_ups::clear_thread(conn, thread_id).map(|_| ()))
            .await?;
        self.bus.emit(CoreEvent::MailUpdated {
            thread_ids: vec![thread_id],
        });
        Ok(())
    }

    /// The account the user last wrote to `email` from (#184), so a new
    /// message to them starts from that account. `None` when no account has
    /// sent to them yet.
    pub async fn last_sending_account(&self, email: String) -> Result<Option<i64>> {
        let email = email.trim().to_lowercase();
        if email.is_empty() {
            return Ok(None);
        }
        self.db
            .read(move |conn| repo::contacts::last_sending_account(conn, &email))
            .await
    }

    // ---------- calendar ----------

    pub async fn list_events(&self, start_ms: i64, end_ms: i64) -> Result<Vec<CalendarEvent>> {
        let (mut events, masters) = self
            .db
            .read(move |conn| {
                Ok((
                    repo::calendar::list_range(conn, start_ms, end_ms)?,
                    repo::calendar::recurring_masters(conn, end_ms)?,
                ))
            })
            .await?;

        // Expand recurring series into concrete occurrences. Occurrences keep
        // the master's row id (edits/deletes address the whole series in v1);
        // unsupported rules fall back to the master row alone.
        let mut expanded = Vec::new();
        let mut expanded_masters = HashSet::new();
        for m in masters {
            let Some(occs) = caldav::rrule::expand(&m, start_ms, end_ms) else {
                continue; // unsupported rule: the master entry stands alone
            };
            expanded_masters.insert(m.event.id);
            for occ in occs {
                let mut e = m.event.clone();
                e.series_starts_at = Some(m.event.starts_at);
                e.series_ends_at = m.event.ends_at;
                e.starts_at = occ.start;
                e.ends_at = Some(occ.end);
                expanded.push(e);
            }
        }
        events.retain(|e| !expanded_masters.contains(&e.id));
        events.extend(expanded);
        events.sort_by_key(|e| e.starts_at);
        Ok(events)
    }

    /// Invite events carried by one message (the thread invite card).
    pub async fn events_for_message(&self, message_id: i64) -> Result<Vec<CalendarEvent>> {
        self.db
            .read(move |conn| repo::calendar::for_message(conn, message_id))
            .await
    }

    /// Create a meeting. The event lands on the local calendar immediately;
    /// if it has attendees, an invite email with an ICS (METHOD:REQUEST) is
    /// drafted and queued through the normal send pipeline (undo window,
    /// offline queueing, sent-folder append all apply).
    pub async fn create_event(&self, args: CreateEventArgs) -> Result<CalendarEvent> {
        self.create_event_with(args, None).await
    }

    /// `create_event` for callers that can show a browser page: the first
    /// Teams meeting may need the Outlook calendar connected.
    pub async fn create_event_with(
        &self,
        mut args: CreateEventArgs,
        open_url: Option<OpenUrl>,
    ) -> Result<CalendarEvent> {
        if args.summary.trim().is_empty() {
            return Err(CoreError::Other("event needs a title".into()));
        }
        if args.ends_at <= args.starts_at {
            return Err(CoreError::Other("event must end after it starts".into()));
        }
        let account_id = args.account_id;
        let account = self
            .db
            .read(move |conn| repo::accounts::get(conn, account_id))
            .await?
            .ok_or_else(|| CoreError::NotFound("account".into()))?;

        if let Some(calendar_id) = args.calendar_id {
            let cal = self
                .db
                .read(move |conn| repo::caldav::get_calendar(conn, calendar_id))
                .await?
                .ok_or_else(|| CoreError::NotFound("calendar".into()))?;
            if cal.account_id != account_id {
                return Err(CoreError::Other(
                    "calendar belongs to another account".into(),
                ));
            }
            if cal.read_only {
                return Err(CoreError::Other("calendar is read-only".into()));
            }
            if !cal.enabled {
                return Err(CoreError::Other("calendar is disabled".into()));
            }
        }

        let meeting = MeetingKind::parse(args.online_meeting.as_deref())?;
        if meeting == Some(MeetingKind::Teams) {
            args.join_url = None;
            self.prepare_teams(&account, args.calendar_id, open_url)
                .await?;
        }

        let uid = calendar::outside::new_uid();
        let made_uid = uid.clone();
        let made_title = args.summary.trim().to_owned();
        let attendees: Vec<EventAttendee> = args
            .attendees
            .iter()
            .map(|a| EventAttendee {
                email: a.email.clone(),
                name: a.name.clone(),
                partstat: Some("NEEDS-ACTION".into()),
            })
            .collect();

        let send_notice = !args.attendees.is_empty()
            && calendar::scheduling::client_notifies(
                self,
                account_id,
                args.calendar_id,
                None,
                true,
                true,
            )
            .await?
            .sends();
        // The invitation carries the link, so the Zoom meeting comes first.
        let mut zoom_id = None;
        if meeting == Some(MeetingKind::Zoom) && self.role == SyncRole::Replica {
            // The server makes the meeting when the change arrives.
            args.join_url = None;
        } else if meeting == Some(MeetingKind::Zoom) {
            let made = self
                .make_zoom_meeting(&zoom::MeetingDetails {
                    topic: args.summary.trim(),
                    agenda: args.description.as_deref(),
                    start_ms: args.starts_at,
                    end_ms: args.ends_at,
                })
                .await?;
            args.join_url = Some(made.join_url);
            zoom_id = Some(made.id);
        }
        let ev = args.clone();
        let staging = self.staging();
        let organizer = account.email;
        let meeting_ref = zoom_id.clone();
        let written = self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;
                let id = repo::calendar::insert_local(
                    &tx,
                    account_id,
                    ev.calendar_id,
                    &uid,
                    ev.summary.trim(),
                    ev.location.as_deref(),
                    ev.description.as_deref(),
                    ev.join_url.as_deref(),
                    &organizer,
                    &attendees,
                    ev.starts_at,
                    ev.ends_at,
                    ev.all_day,
                )?;
                if let Some(kind) = meeting {
                    repo::calendar::set_meeting(
                        &tx,
                        id,
                        Some(kind.name()),
                        ev.join_url.as_deref(),
                    )?;
                    repo::calendar::set_meeting_ref(&tx, id, meeting_ref.as_deref())?;
                }
                let saved = repo::calendar::sync_row_for(&tx, id)?
                    .ok_or(CoreError::CalendarEventChanged)?;
                let notice = if send_notice {
                    Some(calendar::scheduling::queue_notice(
                        &tx,
                        &staging,
                        &saved,
                        NoticeKind::Create,
                    )?)
                } else {
                    None
                };
                let managed = calendar::scheduling::queue_put(&tx, id, account_id)?.is_some();
                let notice = calendar::scheduling::commit(tx, notice)?;
                Ok((saved.event, managed, notice))
            })
            .await;
        let (mut saved, managed, notice) = match written {
            Ok(done) => done,
            Err(e) => {
                if let Some(id) = &zoom_id {
                    self.discard_zoom_meeting(id, &made_title).await;
                }
                return Err(e);
            }
        };
        if meeting == Some(MeetingKind::Teams) && !self.link_comes_later() {
            return self.await_teams_link(account_id, saved.id).await;
        }
        self.wake_calendar_change(account_id, notice).await;
        // An unconnected Outlook calendar has no remote identity recorded for
        // later changes. Posting an emailed guest meeting would invite everyone twice.
        if self.role != SyncRole::Replica
            && account.provider == Provider::Microsoft
            && !managed
            && args.attendees.is_empty()
            && !self
                .db
                .read(move |conn| repo::caldav::was_disconnected(conn, account_id))
                .await?
            && let Err(e) = self.push_event_to_graph(account_id, &args, &made_uid).await
        {
            tracing::warn!(error = %e,"graph: could not sync event to Outlook calendar");
            saved.sync_error = Some(match e {
                CoreError::NeedsReauth => {
                    "Connect the Outlook calendar in Settings to add events there.".into()
                }
                e => e.to_string(),
            });
        }
        Ok(saved)
    }

    /// Make sure a Teams meeting can be created before anything is saved:
    /// a Microsoft account, a connected Outlook calendar, and a calendar that
    /// offers Teams. Offline this can't be asked, so the push asks later.
    async fn prepare_teams(
        &self,
        account: &Account,
        calendar_id: Option<i64>,
        open_url: Option<OpenUrl>,
    ) -> Result<()> {
        if account.provider != Provider::Microsoft {
            return Err(CoreError::Other(
                "Teams meetings need a Microsoft account.".into(),
            ));
        }
        let account_id = account.id;
        let cfg = self
            .db
            .read(move |conn| repo::caldav::get_config(conn, account_id))
            .await?;
        let replica = self.role == SyncRole::Replica;
        if cfg.as_ref().map_or(replica, |c| c.kind != "microsoft") {
            return Err(CoreError::Other(
                "Teams meetings need this account's Outlook calendar. Connect it in Settings."
                    .into(),
            ));
        }
        if replica {
            // The server asks Outlook when the change arrives.
            return Ok(());
        }
        let scope = oauth::providers::MS_CALENDARS_SCOPE;
        // Nobody sits at the browser while a device's change is carried out.
        let open_url = open_url.filter(|_| replication::current_op().is_none());
        let token = match open_url {
            Some(open) => self.graph_token_with_consent(account_id, scope, open).await,
            None => {
                self.tokens
                    .access_token_for_scope(account_id, Provider::Microsoft, scope)
                    .await
            }
        };
        let token = match token {
            Ok(token) => token,
            Err(e) if cfg.is_some() && is_offline(&e) => return Ok(()),
            Err(e) => return Err(e),
        };
        if cfg.is_none() {
            self.adopt_microsoft_calendars(account_id, &token).await?;
        }
        let calendar = self
            .db
            .read(move |conn| match calendar_id {
                Some(id) => repo::caldav::get_calendar(conn, id),
                None => repo::caldav::default_calendar(conn, account_id),
            })
            .await?;
        match graph::allows_teams(&token, calendar.as_ref().map(|c| c.url.as_str())).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(CoreError::Other(graphcal::NO_TEAMS.into())),
            Err(e) if is_offline(&e) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Push the event now and return it with its Teams link. Offline or slow,
    /// it comes back with the link still pending and stays queued.
    async fn await_teams_link(&self, account_id: i64, event_id: i64) -> Result<CalendarEvent> {
        let mut pass = self
            .cal_handles
            .read()
            .await
            .get(&account_id)
            .map(caldav::task::CalTaskHandle::sync_now);
        let deadline = tokio::time::Instant::now() + TEAMS_LINK_TIMEOUT;
        loop {
            let finished = match &mut pass {
                None => Some(Ok(())),
                Some(rx) => tokio::select! {
                    done = rx => Some(done.unwrap_or(Ok(()))),
                    _ = tokio::time::sleep(std::time::Duration::from_millis(250)) => None,
                },
            };
            let mut event = self
                .db
                .read(move |conn| repo::calendar::get(conn, event_id))
                .await?
                .ok_or_else(|| CoreError::NotFound("event".into()))?;
            if event.meeting_provider.is_none() {
                event.sync_error = Some("Outlook saved the event without a Teams meeting.".into());
                return Ok(event);
            }
            if !event.meeting_pending {
                return Ok(event);
            }
            match finished {
                Some(outcome) => {
                    event.sync_error = outcome.err().filter(|e| {
                        !["network error", "io error", "tls error", "offline"]
                            .iter()
                            .any(|kind| e.starts_with(kind))
                    });
                    return Ok(event);
                }
                None if tokio::time::Instant::now() >= deadline => return Ok(event),
                None => {}
            }
        }
    }

    /// The link reaches the devices as a change of its own.
    fn link_comes_later(&self) -> bool {
        self.role == SyncRole::Replica || self.device_op().is_some()
    }

    /// The device's change a server is carrying out.
    fn device_op(&self) -> Option<String> {
        replication::current_op().filter(|_| self.role == SyncRole::Server)
    }

    /// Make a Zoom meeting; for a device's change only once, however often it
    /// is carried out. Zoom can't recognise a repeated request, so one without
    /// an answer is for the person to look into, before anything is saved or
    /// guests hear of it.
    async fn make_zoom_meeting(&self, details: &zoom::MeetingDetails<'_>) -> Result<zoom::Meeting> {
        use replication::feed::{self, ZoomAsked};
        let Some(op) = self.device_op() else {
            return self.zoom.create_meeting(details).await;
        };
        let unsure = || {
            CoreError::Other(
                "Zoom didn't confirm the meeting. Look for it in Zoom before you try again. Nothing was saved or sent to guests."
                    .into(),
            )
            .localized("zoom_unsure")
        };
        let id = op.clone();
        match self.db.write(move |c| feed::ask_zoom(c, &id)).await? {
            ZoomAsked::First => {}
            ZoomAsked::Unanswered => return Err(unsure()),
            ZoomAsked::Made { id, join_url } => return Ok(zoom::Meeting { id, join_url }),
        }
        let fenced = match &self.send_fence {
            Some(fence) => fence.before_outside_change().await,
            None => Ok(()),
        };
        let made = match fenced {
            Ok(()) => self.zoom.create_meeting_once(details).await,
            Err(e) => Err(zoom::NoMeeting::NotMade(e)),
        };
        match made {
            Ok(made) => {
                let meeting = made.clone();
                self.db
                    .write(move |c| feed::set_zoom(c, &op, Some((&made.id, &made.join_url))))
                    .await?;
                Ok(meeting)
            }
            Err(zoom::NoMeeting::NotMade(e)) => {
                self.db.write(move |c| feed::set_zoom(c, &op, None)).await?;
                Err(e)
            }
            Err(zoom::NoMeeting::Unknown(e)) => {
                tracing::warn!("zoom: no answer to a new meeting: {e}");
                Err(unsure())
            }
        }
    }

    /// Undo a Zoom meeting whose event couldn't be saved.
    async fn discard_zoom_meeting(&self, id: &str, title: &str) {
        let (op, meeting, title) = (self.device_op(), id.to_owned(), title.to_owned());
        let noted = self
            .db
            .write(move |c| {
                let tx = c.transaction()?;
                zoom_changes::note(&tx, &meeting, Some(&title), None)?;
                if let Some(op) = op {
                    replication::feed::set_zoom(&tx, &op, None)?;
                }
                Ok(tx.commit()?)
            })
            .await;
        match noted {
            Ok(()) => drop(self.zoom_change_noted(id).await),
            Err(e) => tracing::warn!("zoom: a meeting without an event was left behind: {e}"),
        }
    }

    pub async fn zoom_status(&self) -> Result<ZoomStatus> {
        self.zoom.status().await
    }

    pub async fn connect_zoom(&self, open_url: impl FnOnce(String) + Send) -> Result<ZoomStatus> {
        tokio::select! {
            r = self.zoom.connect(open_url) => r?,
            _ = self.oauth_cancel.notified() => {
                return Err(CoreError::Auth("sign-in cancelled".into()));
            }
        }
        self.db.write(|c| zoom_changes::hurry(c)).await?;
        self.zoom.wake.notify_one();
        self.zoom.status().await
    }

    pub async fn disconnect_zoom(&self) -> Result<ZoomStatus> {
        self.zoom.disconnect().await?;
        self.zoom.status().await
    }

    /// Write a just-created event into the Microsoft 365 calendar via Graph.
    async fn push_event_to_graph(
        &self,
        account_id: i64,
        args: &CreateEventArgs,
        uid: &str,
    ) -> Result<()> {
        let token = self
            .tokens
            .access_token_for_scope(
                account_id,
                Provider::Microsoft,
                oauth::providers::MS_CALENDARS_SCOPE,
            )
            .await?;
        if let Some(fence) = &self.send_fence {
            fence.before_outside_change().await?;
        }
        // Fold the join link into the body so it rides along in Outlook/Teams.
        let body_html =
            graph::event_body_html(args.description.as_deref(), args.join_url.as_deref());
        let attendees = args
            .attendees
            .iter()
            .map(|a| graph::GraphAttendee {
                email: a.email.clone(),
                name: a.name.clone(),
            })
            .collect();
        graph::create_calendar_event(
            &token,
            None,
            &graph::GraphEvent {
                subject: args.summary.trim(),
                body_html,
                location: args.location.as_deref(),
                start_ms: args.starts_at,
                end_ms: args.ends_at,
                all_day: args.all_day,
                attendees,
                teams: false,
            },
            // Outlook ignores a repeat.
            Some(uid),
        )
        .await
        .map(|_| ())
    }

    /// Answer an invite: store our response and email an ICS METHOD:REPLY to
    /// the organizer (the standard-compliant path every calendar understands).
    pub async fn rsvp_event(&self, args: RsvpEventArgs) -> Result<CalendarEvent> {
        let partstat = match args.response.as_str() {
            "accepted" => "ACCEPTED",
            "tentative" => "TENTATIVE",
            "declined" => "DECLINED",
            _ => return Err(CoreError::Other("invalid RSVP response".into())),
        };
        let event_id = args.event_id;
        let (ev, uid_seq) = self
            .db
            .read(move |conn| {
                Ok((
                    repo::calendar::get(conn, event_id)?,
                    repo::calendar::uid_and_sequence(conn, event_id)?,
                ))
            })
            .await?;
        let ev = ev.ok_or_else(|| CoreError::NotFound("event".into()))?;
        let (uid, sequence) = uid_seq.ok_or_else(|| CoreError::NotFound("event".into()))?;

        let account_id = ev.account_id;
        let account = self
            .db
            .read(move |conn| repo::accounts::get(conn, account_id))
            .await?
            .ok_or_else(|| CoreError::NotFound("account".into()))?;

        // Reply goes to the organizer; without one there is nobody to notify,
        // but we still record the response locally.
        if let Some(organizer) = ev.organizer.clone().filter(|o| !o.is_empty()) {
            let me = Address {
                name: account.display_name.clone(),
                email: account.email.clone(),
            };
            let ics = calendar::build_reply_ics(&calendar::ReplySpec {
                uid: &uid,
                sequence,
                summary: ev.summary.as_deref(),
                partstat,
                organizer_email: &organizer,
                attendee: &me,
                starts_at_ms: ev.starts_at,
                ends_at_ms: ev.ends_at,
                all_day: ev.all_day,
                dtstamp_ms: now_ms(),
            });
            let verb = match partstat {
                "ACCEPTED" => "Accepted",
                "TENTATIVE" => "Tentative",
                _ => "Declined",
            };
            let title = ev.summary.clone().unwrap_or_else(|| "(no title)".into());
            self.send_calendar_mail(
                account_id,
                vec![Address {
                    name: None,
                    email: organizer,
                }],
                format!("{verb}: {title}"),
                format!(
                    "{} has responded {} to: {title}",
                    account.email,
                    verb.to_lowercase()
                ),
                &ics,
            )
            .await?;
        }

        self.db
            .write(move |conn| repo::calendar::set_rsvp(conn, event_id, partstat))
            .await?;
        // CalDAV-backed invites also sync the PARTSTAT change to the server.
        self.enqueue_cal_put(event_id, ev.account_id).await?;
        self.db
            .read(move |conn| repo::calendar::get(conn, event_id))
            .await?
            .ok_or_else(|| CoreError::NotFound("event".into()))
    }

    /// Edit an event we organize. The change is applied locally at once,
    /// attendees get an updated REQUEST ICS (bumped SEQUENCE) when `notify`,
    /// and CalDAV-backed events are flagged for the next push.
    pub async fn update_event(&self, args: UpdateEventArgs) -> Result<CalendarEvent> {
        self.update_event_with(args, None).await
    }

    /// `update_event` for callers that can show a browser page (see
    /// `create_event_with`).
    pub async fn update_event_with(
        &self,
        mut args: UpdateEventArgs,
        open_url: Option<OpenUrl>,
    ) -> Result<CalendarEvent> {
        use calendar::scheduling::ClientNotices;

        if args.summary.trim().is_empty() {
            return Err(CoreError::Other("event needs a title".into()));
        }
        let event_id = args.event_id;
        let (stored, has_held_notices) = self
            .db
            .read(move |conn| {
                let row = repo::calendar::sync_row_for(conn, event_id)?;
                let has_held = match &row {
                    Some(row) if row.event.attendees.is_empty() => {
                        calendar::scheduling::has_held_guest_notices(conn, row)?
                    }
                    _ => false,
                };
                Ok(row.map(|row| (row, has_held)))
            })
            .await?
            .ok_or_else(|| {
                if args.expected.is_some() {
                    CoreError::CalendarEventChanged
                } else {
                    CoreError::NotFound("event".into())
                }
            })?;
        if args.expected.is_some()
            && (stored.deleted || stored.event.status.as_deref() == Some("CANCELLED"))
        {
            return Err(CoreError::CalendarEventChanged);
        }
        if stored.deleted || !stored.event.is_local {
            return Err(CoreError::Other(
                "only events you organize can be edited".into(),
            ));
        }

        // Old IPC clients still get protection against changes between this
        // read and the write, while current editors pass their opening snapshot.
        args.expected
            .get_or_insert_with(|| CalendarEditSnapshot::from(&stored.event));
        caldav::ical_edit::preserve_untouched_fields(&mut args, &stored);
        if args.ends_at <= args.starts_at {
            return Err(CoreError::Other("event must end after it starts".into()));
        }
        let existing = &stored.event;

        let account_id = existing.account_id;
        let has_guests =
            has_held_notices || !args.attendees.is_empty() || !existing.attendees.is_empty();
        let adding = args.attendees.iter().any(|new| {
            !existing
                .attendees
                .iter()
                .any(|old| old.email.eq_ignore_ascii_case(&new.email))
        });
        let delivery = if has_guests {
            calendar::scheduling::client_notifies(
                self,
                account_id,
                existing.calendar_id,
                stored.ical_raw.as_deref(),
                args.notify,
                adding,
            )
            .await?
        } else {
            ClientNotices::None
        };
        let had = MeetingKind::parse(existing.meeting_provider.as_deref())?;
        let removing = args.online_meeting.as_deref() == Some("none") && had.is_some();
        let wanted = MeetingKind::parse(args.online_meeting.as_deref())?;
        let adding_meeting = wanted.filter(|_| had.is_none());
        if had == Some(MeetingKind::Teams) && (removing || wanted == Some(MeetingKind::Zoom)) {
            return Err(CoreError::Other(
                "Outlook can't take a Teams meeting off an event. Delete the event instead.".into(),
            ));
        }
        if had == Some(MeetingKind::Zoom) && wanted == Some(MeetingKind::Teams) {
            return Err(CoreError::Other(
                "Remove the Zoom meeting before adding a Teams meeting.".into(),
            ));
        }
        if adding_meeting == Some(MeetingKind::Teams) {
            // Outlook would invite guests again to an event it doesn't have.
            if has_guests && stored.caldav_href.is_none() && !stored.dirty {
                return Err(CoreError::Other(
                    "This event isn't in Outlook. Create a new event for a Teams meeting.".into(),
                ));
            }
            let account = self
                .db
                .read(move |conn| repo::accounts::get(conn, account_id))
                .await?
                .ok_or_else(|| CoreError::NotFound("account".into()))?;
            self.prepare_teams(&account, existing.calendar_id, open_url)
                .await?;
        }
        // The link of a hosted meeting belongs to its service, not the form.
        if removing || adding_meeting == Some(MeetingKind::Teams) {
            args.join_url = None;
        } else if had.is_some() {
            args.join_url = existing.join_url.clone();
        }
        let topic = args.summary.trim().to_owned();
        let agenda = args.description.clone();
        let zoom_details = zoom::MeetingDetails {
            topic: &topic,
            agenda: agenda.as_deref(),
            start_ms: args.starts_at,
            end_ms: args.ends_at,
        };
        let mut new_zoom = None;
        if adding_meeting == Some(MeetingKind::Zoom) && self.role == SyncRole::Replica {
            args.join_url = None;
        } else if adding_meeting == Some(MeetingKind::Zoom) {
            let made = self.make_zoom_meeting(&zoom_details).await?;
            args.join_url = Some(made.join_url);
            new_zoom = Some(made.id);
        }
        let zoom_changed = had == Some(MeetingKind::Zoom)
            && !removing
            && (existing.summary.as_deref() != Some(args.summary.as_str())
                || existing.description != args.description
                || existing.starts_at != args.starts_at
                || existing.ends_at != Some(args.ends_at));
        let old_ref = self
            .db
            .read(move |conn| repo::calendar::meeting_ref(conn, event_id))
            .await?;
        let change_zoom =
            old_ref.filter(|_| self.role != SyncRole::Replica && (removing || zoom_changed));
        let zoom_noted = change_zoom.clone();
        let new_ref = new_zoom.clone();
        let staging = self.staging();
        let written = self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;
                let current = calendar::scheduling::check_snapshot(&tx, &stored)?;
                // Preserve responses attendees already gave; new addresses start out
                // NEEDS-ACTION.
                let attendees: Vec<EventAttendee> = args
                    .attendees
                    .iter()
                    .map(|a| EventAttendee {
                        email: a.email.clone(),
                        name: a.name.clone(),
                        partstat: current
                            .event
                            .attendees
                            .iter()
                            .find(|old| old.email.eq_ignore_ascii_case(&a.email))
                            .and_then(|old| old.partstat.clone())
                            .or_else(|| Some("NEEDS-ACTION".into())),
                    })
                    .collect();

                repo::calendar::update_local_fields_in(&tx, &args, &attendees)?;
                if removing || adding_meeting.is_some() {
                    repo::calendar::set_meeting(
                        &tx,
                        event_id,
                        adding_meeting.map(MeetingKind::name),
                        args.join_url.as_deref(),
                    )?;
                    repo::calendar::set_meeting_ref(&tx, event_id, new_ref.as_deref())?;
                }
                if let Some(meeting) = &change_zoom {
                    let details = zoom::MeetingDetails {
                        topic: args.summary.trim(),
                        agenda: args.description.as_deref(),
                        start_ms: args.starts_at,
                        end_ms: args.ends_at,
                    };
                    let details = (!removing).then_some(&details);
                    zoom_changes::note(&tx, meeting, Some(args.summary.trim()), details)?;
                }
                let saved = repo::calendar::sync_row_for(&tx, event_id)?
                    .ok_or(CoreError::CalendarEventChanged)?;
                let notices =
                    calendar::scheduling::update_notices(&tx, &staging, current, &saved, delivery)?;
                let notice = calendar::scheduling::commit(tx, notices)?;
                Ok((saved.event, notice))
            })
            .await;
        let (mut saved, notice) = match written {
            Ok(done) => done,
            Err(e) => {
                if let Some(id) = &new_zoom {
                    self.discard_zoom_meeting(id, &topic).await;
                }
                return Err(e);
            }
        };
        self.wake_calendar_change(account_id, notice).await;
        if adding_meeting == Some(MeetingKind::Teams) && !self.link_comes_later() {
            return self.await_teams_link(account_id, event_id).await;
        }
        if let Some(id) = zoom_noted {
            saved.sync_error = self.zoom_change_noted(&id).await;
        }
        Ok(saved)
    }

    /// Delete an event. Organized events with attendees email a METHOD:CANCEL
    /// when `notify`; CalDAV-backed rows become tombstones deleted at the next
    /// push, purely local rows disappear immediately. Its Zoom meeting goes
    /// too; the returned text says why when that didn't work.
    pub async fn delete_event(&self, event_id: i64, notify: bool) -> Result<Option<String>> {
        use calendar::scheduling::ClientNotices;

        let (stored, has_held_notices) = self
            .db
            .read(move |conn| {
                let Some(row) =
                    repo::calendar::sync_row_for(conn, event_id)?.filter(|row| !row.deleted)
                else {
                    return Err(CoreError::NotFound("event".into()));
                };
                let held = calendar::scheduling::has_held_guest_notices(conn, &row)?;
                Ok((row, held))
            })
            .await?;
        let ev = &stored.event;
        let delivery = if !ev.is_local {
            ClientNotices::None
        } else if notify && has_held_notices && stored.caldav_href.is_none() {
            // A calendar without the event cannot cancel Comail's invitation.
            ClientNotices::Local
        } else if has_held_notices || !ev.attendees.is_empty() {
            calendar::scheduling::client_notifies(
                self,
                ev.account_id,
                ev.calendar_id,
                stored.ical_raw.as_deref(),
                notify,
                false,
            )
            .await?
        } else {
            ClientNotices::None
        };
        let zoom_id = if ev.is_local && self.role != SyncRole::Replica {
            self.db
                .read(move |conn| repo::calendar::meeting_ref(conn, event_id))
                .await?
        } else {
            None
        };
        let zoom_noted = zoom_id.clone();
        let title = ev.summary.clone();
        let staging = self.staging();
        // A create in the default calendar can already be on its way to the
        // provider before it has a remote ID. Keep its tombstone so the
        // acknowledgement can attach that ID for the follow-up deletion.
        let account_id = ev.account_id;
        let notice = self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;
                let current = calendar::scheduling::check_snapshot(&tx, &stored)?;
                let notices =
                    calendar::scheduling::delete_notices(&tx, &staging, current, delivery)?;
                if let Some(meeting) = &zoom_id {
                    zoom_changes::note(&tx, meeting, title.as_deref(), None)?;
                }
                let (needs_push, mail_backed): (bool, bool) = tx.query_row(
                    "SELECT calendar_id IS NOT NULL OR
                        (dirty = 1 AND EXISTS(SELECT 1 FROM caldav_config WHERE account_id = ?2)),
                        message_id IS NOT NULL
                 FROM calendar_events WHERE id = ?1 AND account_id = ?2",
                    rusqlite::params![event_id, account_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                if needs_push || mail_backed {
                    repo::calendar::mark_deleted(&tx, event_id)?;
                } else {
                    repo::calendar::hard_delete(&tx, event_id)?;
                }
                if needs_push {
                    let payload = serde_json::json!({ "eventId": event_id });
                    repo::actions::enqueue(
                        &tx,
                        account_id,
                        "cal_delete",
                        None,
                        None,
                        &payload,
                        None,
                    )?;
                }
                calendar::scheduling::commit(tx, notices)
            })
            .await?;
        self.wake_calendar_change(account_id, notice).await;
        Ok(match zoom_noted {
            Some(id) => self.zoom_change_noted(&id).await,
            None => None,
        })
    }

    async fn wake_calendar_change(&self, account_id: i64, notice: Option<(Vec<i64>, i64)>) {
        if let Some((thread_ids, dispatch_at)) = notice {
            self.bus.emit(CoreEvent::MailUpdated { thread_ids });
            self.wake_queued_send(account_id, dispatch_at);
        }
        self.nudge_cal(Some(account_id)).await;
    }

    // ---------- caldav ----------

    /// Connect a calendar server to an account. Generic servers store the app
    /// password in the keyring; Google reuses the account's OAuth tokens (the
    /// caller must have completed the calendar-scope re-consent first).
    /// Discovery doubles as the connection test - nothing persists on failure.
    pub async fn connect_calendar(&self, args: ConnectCalendarArgs) -> Result<Vec<Calendar>> {
        let account_id = args.account_id;
        let kind = if args.kind == "google" {
            "google"
        } else {
            "generic"
        };
        let base_url = match kind {
            "google" => caldav::GOOGLE_CALDAV_BASE.to_string(),
            _ => {
                let url = args
                    .url
                    .clone()
                    .filter(|u| !u.trim().is_empty())
                    .ok_or_else(|| CoreError::CalDav("server URL is required".into()))?;
                let mut url = url.trim().to_string();
                if !url.contains("://") {
                    url = format!("https://{url}");
                }
                url
            }
        };

        // Build auth without persisting anything yet.
        let auth = match kind {
            "google" => caldav::DavAuth::Bearer(
                self.tokens
                    .access_token(account_id, Provider::Gmail)
                    .await?,
            ),
            _ => {
                let user = args.username.clone().unwrap_or_default();
                let pass = args
                    .password
                    .clone()
                    .filter(|p| !p.is_empty())
                    .ok_or_else(|| CoreError::CalDav("password is required".into()))?;
                caldav::DavAuth::Basic(user, pass)
            }
        };
        let transport = caldav::HttpTransport::new(auth, &base_url)?;
        let discovery = caldav::discovery::discover(&transport, &base_url).await?;

        // Persist: keyring first, then config + collections.
        if kind == "generic"
            && let Some(pass) = args.password.clone()
        {
            self.credentials()
                .store_async(account_id, Slot::CaldavPassword, pass)
                .await?;
        }
        let cfg = repo::caldav::CaldavConfig {
            account_id,
            kind: kind.to_string(),
            base_url,
            username: args.username.clone(),
            principal_url: discovery.principal_url.clone(),
            home_set_url: Some(discovery.home_set_url.clone()),
            enabled: true,
            last_error: None,
        };
        let calendars = discovery.calendars.clone();
        let out = self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;
                repo::caldav::upsert_config(&tx, &cfg)?;
                let mut first_id = None;
                for c in &calendars {
                    let id = repo::caldav::upsert_calendar(
                        &tx,
                        account_id,
                        &c.url,
                        c.display_name.as_deref(),
                        c.color.as_deref(),
                        false,
                    )?;
                    first_id.get_or_insert(id);
                }
                if let Some(id) = first_id {
                    // Keep an existing default if one is set; else first wins.
                    let has_default: i64 = tx.query_row(
                        "SELECT COUNT(*) FROM calendars WHERE account_id = ?1 AND is_default = 1",
                        rusqlite::params![account_id],
                        |r| r.get(0),
                    )?;
                    if has_default == 0 {
                        repo::caldav::set_default_calendar(&tx, account_id, id)?;
                    }
                }
                let list = repo::caldav::list_calendars(&tx, Some(account_id))?;
                tx.commit()?;
                Ok(list)
            })
            .await?;

        self.spawn_cal_task(account_id).await;
        self.nudge_cal(Some(account_id)).await;
        Ok(out)
    }

    /// Google calendar connection: re-run the OAuth consent with the
    /// calendar scope added (scopes are fixed at consent time, so the account
    /// must re-consent) and swap in the widened tokens, then discover.
    pub async fn connect_google_calendar(
        &self,
        account_id: i64,
        open_url: impl FnOnce(String) + Send,
    ) -> Result<Vec<Calendar>> {
        let account = self
            .db
            .read(move |conn| repo::accounts::get(conn, account_id))
            .await?
            .ok_or_else(|| CoreError::NotFound("account".into()))?;
        if account.provider != Provider::Gmail {
            return Err(CoreError::CalDav(
                "google calendar needs a Gmail account".into(),
            ));
        }

        let outcome = tokio::select! {
            r = oauth::flow::authorize_with(
                self.tokens.oauth(),
                Provider::Gmail,
                &[oauth::providers::GOOGLE_CALENDAR_SCOPE],
                Some(&account.email),
                open_url,
            ) => r?,
            _ = self.oauth_cancel.notified() => {
                return Err(CoreError::Auth("sign-in cancelled".into()));
            }
        };
        if !outcome.email.eq_ignore_ascii_case(&account.email) {
            return Err(CoreError::Auth(format!(
                "consent was granted for {} - expected {}",
                outcome.email, account.email
            )));
        }
        self.tokens
            .store_initial(
                account_id,
                outcome.access_token,
                outcome.expires_in,
                outcome.refresh_token,
            )
            .await?;

        self.connect_calendar(ConnectCalendarArgs {
            account_id,
            kind: "google".into(),
            url: None,
            username: None,
            password: None,
        })
        .await
    }

    /// Mint a Graph token for one extra scope, widening consent in the
    /// browser when the scope was never granted (incremental consent, like
    /// `connect_google_calendar`). `open_url` opens the consent page.
    async fn graph_token_with_consent(
        &self,
        account_id: i64,
        scope: &str,
        open_url: impl FnOnce(String) + Send,
    ) -> Result<String> {
        let account = self
            .db
            .read(move |conn| repo::accounts::get(conn, account_id))
            .await?
            .ok_or_else(|| CoreError::NotFound("account".into()))?;
        if account.provider != Provider::Microsoft {
            return Err(CoreError::Auth("needs a Microsoft account".into()));
        }

        let extra_scopes = [scope];
        match self
            .tokens
            .access_token_for_scope(account_id, Provider::Microsoft, scope)
            .await
        {
            Ok(t) => Ok(t),
            // Scope not yet consented (or refresh token stale): widen consent
            // in the browser, then mint the Graph token again.
            Err(CoreError::NeedsReauth) => {
                let outcome = tokio::select! {
                    r = oauth::flow::authorize_with(
                        self.tokens.oauth(),
                        Provider::Microsoft,
                        &extra_scopes,
                        Some(&account.email),
                        open_url,
                    ) => r?,
                    _ = self.oauth_cancel.notified() => {
                        return Err(CoreError::Auth("sign-in cancelled".into()));
                    }
                };
                if !outcome.email.eq_ignore_ascii_case(&account.email) {
                    return Err(CoreError::Auth(format!(
                        "consent was granted for {} - expected {}",
                        outcome.email, account.email
                    )));
                }
                self.tokens
                    .store_initial(
                        account_id,
                        outcome.access_token,
                        outcome.expires_in,
                        outcome.refresh_token,
                    )
                    .await?;
                self.tokens
                    .access_token_for_scope(account_id, Provider::Microsoft, scope)
                    .await
            }
            Err(e) => Err(e),
        }
    }

    /// Microsoft calendar connection: Outlook / Microsoft 365 has no CalDAV
    /// endpoint, so the calendar syncs via Graph. Widens consent to
    /// `Calendars.ReadWrite` when needed, lists the account's calendars and
    /// persists them under a "microsoft"-kind config; the shared calendar
    /// task then pulls via calendarView delta.
    pub async fn connect_microsoft_calendar(
        &self,
        account_id: i64,
        open_url: impl FnOnce(String) + Send,
    ) -> Result<Vec<Calendar>> {
        let token = self
            .graph_token_with_consent(account_id, oauth::providers::MS_CALENDARS_SCOPE, open_url)
            .await?;
        self.adopt_microsoft_calendars(account_id, &token).await
    }

    /// Connect the calendar right after a Microsoft sign-in, whose consent
    /// already covers it. Never asks anything: an organisation may have turned
    /// the permission down, and then the calendar stays unconnected.
    fn connect_microsoft_calendar_quietly(&self, account_id: i64) {
        let core = self.clone();
        self.tasks.spawn(async move {
            let connected = async {
                let skip = core
                    .db
                    .read(move |conn| {
                        Ok(repo::caldav::get_config(conn, account_id)?.is_some()
                            || repo::caldav::was_disconnected(conn, account_id)?)
                    })
                    .await?;
                if skip {
                    return Ok(());
                }
                let token = core
                    .tokens
                    .access_token_for_scope(
                        account_id,
                        Provider::Microsoft,
                        oauth::providers::MS_CALENDARS_SCOPE,
                    )
                    .await?;
                core.adopt_microsoft_calendars(account_id, &token).await?;
                core.bus.emit(CoreEvent::CalendarUpdated { account_id });
                Ok::<_, CoreError>(())
            };
            if let Err(e) = connected.await {
                tracing::info!("outlook calendar not connected at sign-in: {e}");
            }
        });
    }

    async fn adopt_microsoft_calendars(
        &self,
        account_id: i64,
        token: &str,
    ) -> Result<Vec<Calendar>> {
        let discovered = graph::list_calendars(token).await?;
        if discovered.is_empty() {
            return Err(CoreError::CalDav("no calendars found".into()));
        }

        let cfg = repo::caldav::CaldavConfig {
            account_id,
            kind: "microsoft".to_string(),
            base_url: graph::GRAPH_BASE.to_string(),
            username: None,
            principal_url: None,
            home_set_url: None,
            enabled: true,
            last_error: None,
        };
        let out = self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;
                repo::caldav::upsert_config(&tx, &cfg)?;
                let mut default_id = None;
                let mut first_id = None;
                for c in &discovered {
                    let id = repo::caldav::upsert_calendar(
                        &tx,
                        account_id,
                        &c.id,
                        c.name.as_deref(),
                        c.hex_color.as_deref(),
                        !c.can_edit,
                    )?;
                    first_id.get_or_insert(id);
                    if c.is_default {
                        default_id.get_or_insert(id);
                    }
                }
                if let Some(id) = default_id.or(first_id) {
                    // Keep an existing default if one is set; else Outlook's
                    // default calendar (or the first) wins.
                    let has_default: i64 = tx.query_row(
                        "SELECT COUNT(*) FROM calendars WHERE account_id = ?1 AND is_default = 1",
                        rusqlite::params![account_id],
                        |r| r.get(0),
                    )?;
                    if has_default == 0 {
                        repo::caldav::set_default_calendar(&tx, account_id, id)?;
                    }
                }
                let list = repo::caldav::list_calendars(&tx, Some(account_id))?;
                tx.commit()?;
                Ok(list)
            })
            .await?;

        self.spawn_cal_task(account_id).await;
        self.nudge_cal(Some(account_id)).await;
        Ok(out)
    }

    /// Disconnect the calendar server: events stay locally, sync bookkeeping
    /// is cleared, credentials removed.
    pub async fn disconnect_calendar(&self, account_id: i64) -> Result<()> {
        self.cal_handles.write().await.remove(&account_id);
        self.db
            .write(move |conn| {
                let tx = conn.transaction()?;
                repo::caldav::delete_config(&tx, account_id)?;
                repo::caldav::set_disconnected(&tx, account_id, true)?;
                tx.commit()?;
                Ok(())
            })
            .await?;
        let _ = self
            .credentials()
            .store_async(account_id, Slot::CaldavPassword, String::new())
            .await;
        self.bus.emit(CoreEvent::CalendarUpdated { account_id });
        Ok(())
    }

    pub async fn list_calendars(&self, account_id: Option<i64>) -> Result<Vec<Calendar>> {
        self.db
            .read(move |conn| repo::caldav::list_calendars(conn, account_id))
            .await
    }

    pub async fn set_calendar_enabled(&self, calendar_id: i64, enabled: bool) -> Result<()> {
        self.db
            .write(move |conn| repo::caldav::set_calendar_enabled(conn, calendar_id, enabled))
            .await?;
        let cal = self
            .db
            .read(move |conn| repo::caldav::get_calendar(conn, calendar_id))
            .await?;
        if let Some(cal) = cal {
            self.bus.emit(CoreEvent::CalendarUpdated {
                account_id: cal.account_id,
            });
        }
        Ok(())
    }

    /// User override of the calendar's display color (`#RRGGBB`). None
    /// clears the override so the next discovery restores the server color.
    pub async fn set_calendar_color(&self, calendar_id: i64, color: Option<String>) -> Result<()> {
        if let Some(c) = &color {
            let valid = c.len() == 7
                && c.starts_with('#')
                && c[1..].chars().all(|ch| ch.is_ascii_hexdigit());
            if !valid {
                return Err(CoreError::Other("invalid color".into()));
            }
        }
        let cal = self
            .db
            .read(move |conn| repo::caldav::get_calendar(conn, calendar_id))
            .await?
            .ok_or_else(|| CoreError::NotFound("calendar".into()))?;
        self.db
            .write(move |conn| {
                repo::caldav::set_calendar_color(conn, calendar_id, color.as_deref())
            })
            .await?;
        self.bus.emit(CoreEvent::CalendarUpdated {
            account_id: cal.account_id,
        });
        Ok(())
    }

    /// Make this calendar the account's target for newly created events.
    pub async fn set_default_calendar(&self, calendar_id: i64) -> Result<()> {
        let cal = self
            .db
            .read(move |conn| repo::caldav::get_calendar(conn, calendar_id))
            .await?
            .ok_or_else(|| CoreError::NotFound("calendar".into()))?;
        if cal.read_only {
            return Err(CoreError::Other("calendar is read-only".into()));
        }
        let account_id = cal.account_id;
        self.db
            .write(move |conn| repo::caldav::set_default_calendar(conn, account_id, calendar_id))
            .await?;
        self.bus.emit(CoreEvent::CalendarUpdated { account_id });
        Ok(())
    }

    pub async fn calendar_sync_now(&self, account_id: Option<i64>) -> Result<()> {
        let receivers = {
            let handles = self.cal_handles.read().await;
            match account_id {
                Some(id) => vec![
                    handles
                        .get(&id)
                        .ok_or_else(|| CoreError::NotFound("connected calendar".into()))?
                        .sync_now(),
                ],
                None => handles
                    .values()
                    .map(caldav::task::CalTaskHandle::sync_now)
                    .collect(),
            }
        };
        await_sync_passes(
            receivers,
            SYNC_NOW_TIMEOUT,
            "Calendar sync is still running",
        )
        .await
    }

    // ---------- carddav (read-only contacts) ----------

    /// Connect a CardDAV server to an account. The password is typed, or
    /// reused from a generic CalDAV login on the same server. Discovery
    /// doubles as the connection test - nothing persists on failure.
    pub async fn connect_contacts(&self, args: ConnectContactsArgs) -> Result<ContactServer> {
        let account_id = args.account_id;
        let base_url = carddav::normalize_url(&args.url)
            .ok_or_else(|| CoreError::CardDav("server URL is required".into()))?;
        let origin = carddav::origin_of(&base_url)
            .ok_or_else(|| CoreError::CardDav("invalid DAV server URL".into()))?;

        let (username, password) = match args.reuse_calendar_account_id {
            Some(cal_account) => {
                let login = self
                    .list_calendar_logins()
                    .await?
                    .into_iter()
                    .find(|l| l.account_id == cal_account)
                    .ok_or_else(|| CoreError::CardDav("no calendar sign-in to reuse".into()))?;
                if !carddav::same_server(&origin, &login.origin) {
                    return Err(CoreError::CardDav(format!(
                        "the calendar sign-in belongs to a different server than {origin}"
                    )));
                }
                let pass = self
                    .credentials()
                    .load_async(cal_account, Slot::CaldavPassword)
                    .await?;
                (login.username, pass)
            }
            None => {
                let pass = args
                    .password
                    .clone()
                    .filter(|p| !p.is_empty())
                    .ok_or_else(|| CoreError::CardDav("password is required".into()))?;
                (args.username.clone().unwrap_or_default(), pass)
            }
        };

        let transport = caldav::HttpTransport::new(
            caldav::DavAuth::Basic(username.clone(), password.clone()),
            &base_url,
        )
        .map_err(carddav::as_carddav)?;
        let discovery = carddav::discovery::discover(&transport, &base_url).await?;
        let (previous_config, previous_books) = self
            .db
            .read(move |conn| {
                Ok((
                    repo::carddav::get_config(conn, account_id)?,
                    repo::carddav::list_address_books(conn, Some(account_id))?,
                ))
            })
            .await?;
        if previous_config.is_some_and(|cfg| {
            cfg.username.as_deref() == Some(username.as_str())
                && cfg.home_set_url.as_deref() == Some(discovery.home_set_url.as_str())
        }) {
            let urls: Vec<_> = previous_books.into_iter().map(|book| book.url).collect();
            carddav::discovery::confirm_missing_books(&transport, &discovery, &urls).await?;
        }

        // Persist: keyring first, then config + address books.
        self.credentials()
            .store_async(account_id, Slot::CarddavPassword, password)
            .await?;
        let cfg = repo::carddav::CarddavConfig {
            account_id,
            base_url,
            username: Some(username),
            principal_url: discovery.principal_url.clone(),
            home_set_url: Some(discovery.home_set_url.clone()),
            enabled: true,
            last_error: None,
            last_synced_at: None,
        };
        let books = discovery.books;
        let server = self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;
                repo::carddav::upsert_config(&tx, &cfg)?;
                let urls: Vec<String> = books.iter().map(|b| b.url.clone()).collect();
                repo::carddav::prune_address_books(&tx, account_id, &urls)?;
                for b in &books {
                    repo::carddav::upsert_address_book(
                        &tx,
                        account_id,
                        &b.url,
                        b.display_name.as_deref(),
                    )?;
                }
                let server = repo::carddav::list_servers(&tx)?
                    .into_iter()
                    .find(|s| s.account_id == account_id);
                tx.commit()?;
                Ok(server)
            })
            .await?
            .ok_or_else(|| CoreError::NotFound("contact server".into()))?;

        // A reconnect replaces the running task; the first pull starts now.
        self.spawn_contacts_task(account_id).await;
        self.nudge_contacts(Some(account_id)).await;
        self.bus.emit(CoreEvent::ContactsUpdated {
            account_id,
            changed: false,
        });
        Ok(server)
    }

    /// Disconnect the CardDAV server: its contacts go (harvested ones keep
    /// what mail taught us), credentials are removed.
    pub async fn disconnect_contacts(&self, account_id: i64) -> Result<()> {
        self.contacts_handles.write().await.remove(&account_id);
        self.db
            .write(move |conn| {
                let tx = conn.transaction()?;
                repo::carddav::delete_config(&tx, account_id)?;
                tx.commit()?;
                Ok(())
            })
            .await?;
        let _ = self
            .credentials()
            .delete_async(account_id, Slot::CarddavPassword)
            .await;
        self.bus.emit(CoreEvent::ContactsUpdated {
            account_id,
            changed: true,
        });
        Ok(())
    }

    /// Every connected CardDAV server with its address books and sync status.
    pub async fn list_contact_servers(&self) -> Result<Vec<ContactServer>> {
        self.db.read(|conn| repo::carddav::list_servers(conn)).await
    }

    /// Include or exclude one address book. Excluding drops its contacts
    /// right away; including pulls it in full.
    pub async fn set_address_book_enabled(
        &self,
        address_book_id: i64,
        enabled: bool,
    ) -> Result<()> {
        let book = self
            .db
            .read(move |conn| repo::carddav::get_address_book(conn, address_book_id))
            .await?
            .ok_or_else(|| CoreError::NotFound("address book".into()))?;
        self.db
            .write(move |conn| {
                let tx = conn.transaction()?;
                repo::carddav::set_address_book_enabled(&tx, address_book_id, enabled)?;
                tx.commit()?;
                Ok(())
            })
            .await?;
        if enabled {
            self.nudge_contacts(Some(book.account_id)).await;
        }
        self.bus.emit(CoreEvent::ContactsUpdated {
            account_id: book.account_id,
            changed: !enabled,
        });
        Ok(())
    }

    pub async fn contacts_sync_now(&self, account_id: Option<i64>) {
        self.nudge_contacts(account_id).await;
    }

    /// Address-book details for one email address (contact pane); None when
    /// no enabled address book holds it.
    pub async fn get_contact_card(&self, email: String) -> Result<Option<ContactCard>> {
        self.db
            .read(move |conn| repo::carddav::card_for_email(conn, &email))
            .await
    }

    /// Generic CalDAV logins a CardDAV connection could reuse (no secrets).
    pub async fn list_calendar_logins(&self) -> Result<Vec<CalendarLogin>> {
        self.db
            .read(|conn| {
                let mut out = Vec::new();
                for cfg in repo::caldav::all_configs(conn)? {
                    if cfg.kind != "generic" {
                        continue;
                    }
                    let Some(origin) = carddav::origin_of(&cfg.base_url) else {
                        continue;
                    };
                    out.push(CalendarLogin {
                        account_id: cfg.account_id,
                        username: cfg.username.unwrap_or_default(),
                        origin,
                    });
                }
                Ok(out)
            })
            .await
    }

    /// Queue a CalDAV write for the account's calendar task, when the account
    /// has one configured. No-op otherwise (purely local calendars).
    async fn enqueue_cal_put(&self, event_id: i64, account_id: i64) -> Result<()> {
        self.db
            .write(move |conn| {
                let tx = conn.transaction()?;
                calendar::scheduling::queue_put(&tx, event_id, account_id)?;
                tx.commit()?;
                Ok(())
            })
            .await?;
        self.nudge_cal(Some(account_id)).await;
        Ok(())
    }

    /// Draft + queue an email carrying an ICS part, through the normal send
    /// pipeline. The ICS is staged like an attachment.
    async fn send_calendar_mail(
        &self,
        account_id: i64,
        to: Vec<Address>,
        subject: String,
        body_text: String,
        ics: &str,
    ) -> Result<()> {
        let ics = self.stage_file("invite.ics", ics.as_bytes()).await?;
        let draft_id = self
            .save_draft(SaveDraftArgs {
                draft_id: None,
                account_id,
                to,
                cc: Vec::new(),
                bcc: Vec::new(),
                subject,
                body_text,
                body_html: None,
                mode: "new".into(),
                in_reply_to_message_id: None,
                attachments: vec![ics],
                planned_send_at: None,
                planned_done: false,
                track_opens: Some(Some(false)),
            })
            .await?;
        self.queue_send(QueueSendArgs {
            draft_id,
            send_at: None,
            follow_up_at: None,
        })
        .await?;
        Ok(())
    }

    // ---------- AI ----------

    async fn ai_config(&self, scenario: Scenario) -> Result<ai::AiConfig> {
        let settings = self.db.read(|conn| repo::settings::get(conn)).await?;
        self.ai_config_from(&settings, scenario).await
    }

    /// Build an [`ai::AiConfig`] for `scenario` from already-loaded settings,
    /// picking the model for the scenario's tier (all tiers share the base URL
    /// and stored API key).
    async fn ai_config_from(
        &self,
        settings: &Settings,
        scenario: Scenario,
    ) -> Result<ai::AiConfig> {
        let on_device = ai::apple::is_apple(&settings.ai_base_url);
        let api_key = match self.credentials().load_async(0, Slot::AiApiKey).await {
            // Never put the key on the wire in plain text to another machine.
            Ok(_) if !on_device && !key_may_travel_to(&settings.ai_base_url) => String::new(),
            Ok(k) if !on_device => k,
            // Apple Intelligence runs on-device; local endpoints (LM Studio,
            // Ollama over http://) need no key either. Hosted ones do, so fail
            // early with a pointer to Settings.
            _ if on_device || settings.ai_base_url.starts_with("http://") => String::new(),
            _ => return Err(CoreError::AiNotConfigured),
        };
        Ok(ai::AiConfig {
            base_url: settings.ai_base_url.clone(),
            // The on-device provider has exactly one model, whatever the tier.
            model: if on_device {
                ai::apple::MODEL_ID.to_string()
            } else {
                resolve_ai_model(settings, scenario)
            },
            api_key,
            language: ai::ui_language_name(&settings.language).map(str::to_string),
            zero_retention: settings.ai_zero_retention,
            usage_sink: self.usage_sink(scenario),
        })
    }

    /// Records each model call's token usage under `scenario`.
    fn usage_sink(&self, scenario: Scenario) -> Option<Arc<dyn Fn(ai::AiUsage) + Send + Sync>> {
        let db = self.db.clone();
        let scenario = scenario.as_str().to_string();
        Some(Arc::new(move |usage: ai::AiUsage| {
            let db = db.clone();
            let scenario = scenario.clone();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    let result = db
                        .write(move |conn| {
                            repo::ai_usage::record(
                                conn,
                                now_ms(),
                                &usage.model,
                                &scenario,
                                usage.prompt_tokens,
                                usage.completion_tokens,
                                usage.total_tokens,
                                usage.exact,
                            )
                        })
                        .await;
                    if let Err(e) = result {
                        tracing::warn!("recording ai usage: {e}");
                    }
                });
            }
        }))
    }

    /// The primary decision endpoint followed by the backups, in order.
    fn decision_endpoints(settings: &Settings) -> Vec<DecisionEndpoint> {
        let mut out = vec![DecisionEndpoint {
            provider: settings.decision_provider.clone(),
            model: settings.decision_model.clone(),
            base_url: settings.decision_base_url.clone(),
            format: settings.decision_format.clone(),
        }];
        out.extend(settings.decision_backups.iter().cloned());
        out.retain(|e| e.provider != "off" && !e.provider.is_empty());
        out
    }

    /// One endpoint resolved to a callable config, or `None` when it's
    /// incomplete or keyless. OpenRouter and custom endpoints fall back to the
    /// chat AI key; OpenAI does only when the chat endpoint is OpenAI too.
    async fn decision_config(
        &self,
        settings: &Settings,
        ep: &DecisionEndpoint,
    ) -> Option<ai::decisions::DecisionConfig> {
        use ai::decisions::{self as dec, Dialect};
        let (url, dialect, default_model, slot) = match ep.provider.as_str() {
            "openrouter" => (
                dec::OPENROUTER_URL.to_string(),
                Dialect::OpenRouter,
                dec::DEFAULT_OPENROUTER_MODEL,
                Slot::DecisionApiKey,
            ),
            "openai" => (
                dec::OPENAI_URL.to_string(),
                Dialect::OpenAi,
                dec::DEFAULT_OPENAI_MODEL,
                Slot::DecisionOpenAiKey,
            ),
            "custom" if !ep.base_url.trim().is_empty() => {
                let dialect = Dialect::from_setting(&ep.format);
                let model = match dialect {
                    Dialect::OpenRouter => dec::DEFAULT_OPENROUTER_MODEL,
                    Dialect::OpenAi => dec::DEFAULT_OPENAI_MODEL,
                };
                (
                    ep.base_url.trim().to_string(),
                    dialect,
                    model,
                    Slot::DecisionCustomKey,
                )
            }
            _ => return None,
        };
        let share_ai_key = match ep.provider.as_str() {
            "openai" => settings.ai_base_url.contains("api.openai.com"),
            // The chat key goes to a custom endpoint only on the chat host.
            "custom" => same_origin(&url, &settings.ai_base_url),
            _ => true,
        };
        let api_key = match self.credentials().load_async(0, slot).await {
            _ if !key_may_travel_to(&url) => String::new(),
            Ok(k) => k,
            Err(_) => match self.credentials().load_async(0, Slot::AiApiKey).await {
                Ok(k) if share_ai_key => k,
                // Local custom endpoints may need no key.
                _ if url.starts_with("http://") => String::new(),
                _ => return None,
            },
        };
        let model = ep.model.trim();
        Some(dec::DecisionConfig {
            provider: ep.provider.clone(),
            url,
            model: if model.is_empty() {
                default_model.to_string()
            } else {
                model.to_string()
            },
            api_key,
            dialect,
            min_confidence: settings.decision_min_confidence.clamp(0.0, 1.0),
            zero_retention: settings.ai_zero_retention,
            usage_sink: self.usage_sink(Scenario::Categorize),
        })
    }

    /// Every usable decision endpoint, primary first.
    async fn decision_configs(&self, settings: &Settings) -> Vec<ai::decisions::DecisionConfig> {
        let mut out = Vec::new();
        for ep in Self::decision_endpoints(settings) {
            if let Some(cfg) = self.decision_config(settings, &ep).await {
                out.push(cfg);
            }
        }
        out
    }

    /// Who answers AI checks and categories for one feature: decision models
    /// (when enabled for it), then the chat model (API, local, or Apple
    /// on-device) when allowed. Empty = no AI: checks count as "no" and
    /// categories use the built-in heuristic.
    async fn deciders(&self, settings: &Settings, use_decision: bool) -> Deciders {
        let decision = if use_decision {
            self.decision_configs(settings).await
        } else {
            Vec::new()
        };
        let chat = if decision.is_empty() || settings.decision_chat_fallback {
            self.ai_config_from(settings, Scenario::Categorize)
                .await
                .ok()
        } else {
            None
        };
        Deciders {
            decision,
            chat,
            min_confidence: settings.decision_min_confidence.clamp(0.0, 1.0),
        }
    }

    pub async fn ai_usage_stats(&self) -> Result<AiUsageStats> {
        self.db.read(|conn| repo::ai_usage::stats(conn)).await
    }

    pub async fn email_stats(&self) -> Result<EmailStats> {
        self.db.read(|conn| repo::email_stats::stats(conn)).await
    }

    /// Translate a plain-language automation request into a validated action
    /// plan. This only previews behavior; it never executes mailbox actions.
    pub async fn ai_plan_automation(&self, prompt: String) -> Result<AiAutomationPlan> {
        let prompt = prompt.trim();
        if prompt.is_empty() {
            return Ok(AiAutomationPlan {
                issues: vec!["Describe the emails to match and what Slim Email should do.".into()],
                ..AiAutomationPlan::default()
            });
        }
        let (settings, labels, splits) = self
            .db
            .read(|conn| {
                Ok((
                    repo::settings::get(conn)?,
                    repo::labels::list(conn)?,
                    repo::splits::list(conn)?,
                ))
            })
            .await?;
        let cfg = self.ai_config_from(&settings, Scenario::Categorize).await?;
        let messages = route::automation_planner_prompt(prompt, &labels, &splits);
        let output = ai::chat_structured(
            &cfg,
            messages,
            "automation_plan",
            route::automation_plan_schema(),
        )
        .await?;
        Ok(route::validate_automation_plan(
            route::parse_automation_plan(&output),
            &labels,
            &splits,
        ))
    }

    pub async fn set_ai_key(&self, api_key: String) -> Result<()> {
        if api_key.trim().is_empty() {
            return self.credentials().delete_async(0, Slot::AiApiKey).await;
        }
        self.credentials()
            .store_async(0, Slot::AiApiKey, api_key.trim().to_string())
            .await
    }

    /// Store (or, when empty, forget) the decision API key for one provider
    /// ("openrouter" | "openai" | "custom"). Unset falls back to the chat AI key.
    pub async fn set_decision_key(&self, provider: String, api_key: String) -> Result<()> {
        let slot = || match provider.as_str() {
            "openai" => Slot::DecisionOpenAiKey,
            "custom" => Slot::DecisionCustomKey,
            _ => Slot::DecisionApiKey,
        };
        let key = api_key.trim().to_string();
        if key.is_empty() {
            return self.credentials().delete_async(0, slot()).await;
        }
        self.credentials().store_async(0, slot(), key).await
    }

    pub async fn ai_status(&self) -> Result<AiStatus> {
        let settings = self.db.read(|conn| repo::settings::get(conn)).await?;
        let apple = ai::apple::availability();
        let decision = self.decision_configs(&settings).await.into_iter().next();
        let (configured, model) = if ai::apple::is_apple(&settings.ai_base_url) {
            (
                apple == ai::apple::Availability::Available,
                ai::apple::MODEL_ID.to_string(),
            )
        } else {
            (
                self.credentials()
                    .load_async(0, Slot::AiApiKey)
                    .await
                    .is_ok()
                    || settings.ai_base_url.starts_with("http://"),
                settings.ai_model,
            )
        };
        Ok(AiStatus {
            configured,
            model,
            base_url: settings.ai_base_url,
            apple_intelligence: apple.as_str().to_string(),
            decision_configured: decision.is_some(),
            decision_model: decision.map(|d| d.model).unwrap_or_default(),
        })
    }

    /// Model ids from the configured endpoint. Works keyless on OpenRouter,
    /// so this is available before an API key is saved.
    pub async fn ai_list_models(&self) -> Result<Vec<String>> {
        let settings = self.db.read(|conn| repo::settings::get(conn)).await?;
        let api_key = self
            .credentials()
            .load_async(0, Slot::AiApiKey)
            .await
            .unwrap_or_default();
        ai::list_models(&settings.ai_base_url, &api_key).await
    }

    /// Parse a natural-language palette query ("meeting tomorrow 8pm ...")
    /// into a structured intent the UI can execute.
    pub async fn ai_command(&self, query: String) -> Result<AiIntent> {
        let cfg = self.ai_config(Scenario::Command).await?;
        ai::intent(&cfg, &query).await
    }

    /// Turn a plain-language description ("all email from hoang with subject
    /// software update") into a search query, grounded in matching contacts.
    /// May instead return a clarifying question; the UI re-calls with the
    /// answers in `history`.
    pub async fn ai_search_filter(
        &self,
        request: String,
        history: Vec<ai::search_filter::FilterTurn>,
        account_id: Option<i64>,
    ) -> Result<ai::search_filter::SearchFilter> {
        let cfg = self.ai_config(Scenario::Command).await?;
        let words = ai::search_filter::name_candidates(&request);
        let (contacts, self_emails) = self
            .db
            .read(move |conn| ai::search_filter::mailbox_context(conn, &words, account_id))
            .await?;
        ai::search_filter::search_filter(&cfg, &request, &history, &contacts, &self_emails).await
    }

    pub async fn ai_summarize(&self, thread_id: i64) -> Result<crate::models::AiThreadSummary> {
        let cfg = self.ai_config(Scenario::Summarize).await?;
        let detail = self.get_thread(thread_id).await?;
        let budget = ai::apple::context_chars(&cfg.base_url, 24_000);
        let context = ai::thread_context(&detail.messages, budget);
        let bus = self.bus.clone();
        ai::summarize_thread_stream(&cfg, &detail.thread.subject, &context, move |delta| {
            bus.emit(CoreEvent::AiSummaryDelta {
                thread_id,
                delta: delta.to_owned(),
            });
        })
        .await
    }

    /// Up to 3 short reply options grounded in the thread ("Thursday works"),
    /// shown as chips in an empty reply composer; picking one drafts the reply. Runs on the instant tier: the
    /// chips are only useful if they appear before the user starts typing.
    /// With `ai_quick_replies` off nothing is sent and the list is empty.
    pub async fn ai_quick_replies(&self, thread_id: i64) -> Result<Vec<String>> {
        let settings = self.db.read(|conn| repo::settings::get(conn)).await?;
        if !settings.ai_quick_replies {
            return Ok(Vec::new());
        }
        let cfg = self.ai_config_from(&settings, Scenario::QuickReply).await?;
        let detail = self.get_thread(thread_id).await?;
        let budget = ai::apple::context_chars(&cfg.base_url, 12_000);
        let context = ai::thread_context(&detail.messages, budget);
        // Match the user's learned voice when voice drafting is enabled, same as
        // full AI drafts; otherwise pass an empty profile for the neutral prompt.
        let profile = if settings.voice_drafting {
            settings.voice_profile.as_str()
        } else {
            ""
        };
        ai::quick_replies(&cfg, &detail.thread.subject, &context, profile).await
    }

    /// Draft or rewrite email body text. With a thread, the reply is grounded
    /// in its content; without, it's freeform writing from the instruction.
    /// A non-empty `current_draft` switches to edit mode: the model revises it
    /// per the instruction instead of writing from scratch.
    /// When `voice` (or the persisted setting) is on, the draft imitates the
    /// user's learned writing style and their similar past sent emails.
    /// With a `request_id`, answer text streams as [`CoreEvent::AiDraftDelta`]
    /// while it's generated; the full draft is still returned at the end.
    #[allow(clippy::too_many_arguments)]
    pub async fn ai_draft(
        &self,
        thread_id: Option<i64>,
        reply_to_message_id: Option<i64>,
        instruction: String,
        current_draft: String,
        sender_name: String,
        voice: Option<bool>,
        has_signature: bool,
        tone: Option<String>,
        length: Option<String>,
        request_id: Option<String>,
    ) -> Result<String> {
        let settings = self.db.read(|conn| repo::settings::get(conn)).await?;
        let cfg = self.ai_config_from(&settings, Scenario::Draft).await?;
        let use_voice = voice.unwrap_or(settings.voice_drafting);

        let (subject, context, reply_target) = match thread_id {
            Some(tid) => {
                let detail = self.get_thread(tid).await?;
                (
                    detail.thread.subject.clone(),
                    ai::thread_context(
                        &detail.messages,
                        ai::apple::context_chars(&cfg.base_url, 24_000),
                    ),
                    ai::reply_target_line(&detail.messages, reply_to_message_id),
                )
            }
            None => (String::new(), String::new(), String::new()),
        };

        let mut prompt = if use_voice {
            let query = format!("{subject}\n{instruction}");
            // The on-device model's small window fits one example, not three.
            let n = if ai::apple::is_apple(&cfg.base_url) {
                1
            } else {
                3
            };
            let examples = self.voice_examples(&query, n).await.unwrap_or_default();
            ai::draft_prompt_voiced(
                &subject,
                &context,
                &reply_target,
                &instruction,
                &current_draft,
                &sender_name,
                &settings.voice_profile,
                &examples,
                has_signature,
            )
        } else {
            ai::draft_prompt(
                &subject,
                &context,
                &reply_target,
                &instruction,
                &current_draft,
                &sender_name,
                has_signature,
            )
        };
        let style = ai::draft_style_rules(
            tone.as_deref().unwrap_or_default(),
            length.as_deref().unwrap_or_default(),
            has_signature,
        );
        if let Some(system) = prompt.first_mut() {
            system.content.push_str(&style);
        }
        let messages = ai::apply_language(prompt, &cfg);

        match request_id {
            Some(request_id) => {
                let bus = self.bus.clone();
                ai::chat_stream(&cfg, messages, move |delta| {
                    bus.emit(CoreEvent::AiDraftDelta {
                        request_id: request_id.clone(),
                        delta: delta.to_owned(),
                    });
                })
                .await
            }
            None => ai::chat(&cfg, messages).await,
        }
    }

    /// The language `text` is written in, detected on device (Apple's
    /// NaturalLanguage framework): no AI call. None when unsure or unsupported.
    pub fn detect_language(&self, text: &str) -> Option<DetectedLanguage> {
        ai::apple::detect_language(text)
            .map(|(code, confidence)| DetectedLanguage { code, confidence })
    }

    /// Translate an email body into `target` (BCP-47; `target_name` is its
    /// English name for the prompt). With the "on_device" engine Apple's
    /// Translation framework goes first and the AI model covers pairs that
    /// aren't downloaded; the default "llm" engine uses the AI model on the
    /// translate tier. With a `request_id`, text streams as
    /// [`CoreEvent::AiTranslateDelta`].
    pub async fn ai_translate(
        &self,
        text: String,
        target: String,
        target_name: String,
        source: Option<String>,
        request_id: Option<String>,
    ) -> Result<AiTranslation> {
        let settings = self.db.read(|conn| repo::settings::get(conn)).await?;
        let source = source.filter(|s| !s.trim().is_empty()).or_else(|| {
            ai::apple::detect_language(&text)
                .filter(|(_, c)| *c >= 0.5)
                .map(|(code, _)| code)
        });
        let bus = self.bus.clone();
        let emit = move |delta: &str| {
            if let Some(id) = &request_id {
                bus.emit(CoreEvent::AiTranslateDelta {
                    request_id: id.clone(),
                    delta: delta.to_owned(),
                });
            }
        };
        let mut emit = emit;

        if settings.translate_engine == "on_device"
            && let Some(src) = source.as_deref()
        {
            match ai::apple::translate_on_device(&text, src, &target, &mut emit).await {
                Ok(translated) => {
                    return Ok(AiTranslation {
                        text: translated,
                        source,
                        engine: "on_device".into(),
                    });
                }
                Err(ai::apple::TranslateMiss::Failed(e)) => return Err(e),
                Err(ai::apple::TranslateMiss::Unavailable(why)) => {
                    tracing::info!("on-device translation unavailable, using the AI model: {why}");
                }
            }
        }

        let cfg = self.ai_config_from(&settings, Scenario::Translate).await?;
        let translated = ai::translate(&cfg, &text, &target_name, &mut emit).await?;
        Ok(AiTranslation {
            text: translated,
            source,
            engine: cfg.model.clone(),
        })
    }

    /// Typed follow-ups for a finished draft (e.g. "create this event"),
    /// decided by the model against a strict schema. Empty when none fit.
    pub async fn ai_draft_actions(
        &self,
        thread_id: Option<i64>,
        draft: String,
    ) -> Result<Vec<AiDraftAction>> {
        let cfg = self.ai_config(Scenario::Command).await?;
        let (subject, context) = match thread_id {
            Some(tid) => {
                let detail = self.get_thread(tid).await?;
                (
                    detail.thread.subject.clone(),
                    ai::thread_context(
                        &detail.messages,
                        ai::apple::context_chars(&cfg.base_url, 12_000),
                    ),
                )
            }
            None => (String::new(), String::new()),
        };
        ai::draft_actions(&cfg, &subject, &context, &draft).await
    }

    /// Copy-edit a draft body (plain text or simple HTML) without changing
    /// meaning, tone, or language. Returns the corrected draft.
    pub async fn ai_proofread(&self, body: String) -> Result<String> {
        let cfg = self.ai_config(Scenario::Draft).await?;
        ai::chat(&cfg, ai::proofread_prompt(&body)).await
    }

    /// Generate a clean email signature for an account from its name and
    /// address. Returns plain text with line breaks for the caller to render.
    pub async fn ai_signature(&self, name: String, email: String) -> Result<String> {
        let cfg = self.ai_config(Scenario::Draft).await?;
        ai::chat(
            &cfg,
            ai::apply_language(ai::signature_prompt(&name, &email), &cfg),
        )
        .await
    }

    /// Distill the user's writing voice from their sent mail and persist it as
    /// a style profile. Returns the profile text.
    pub async fn ai_learn_voice(&self) -> Result<String> {
        let cfg = self.ai_config(Scenario::Voice).await?;
        let samples = self
            .db
            .read(|conn| {
                let rows = repo::messages::list_sent_bodies(conn, None, 30)?;
                Ok::<_, CoreError>(
                    rows.into_iter()
                        .map(|(_, subj, body)| format!("Subject: {subj}\n{body}"))
                        .collect::<Vec<_>>(),
                )
            })
            .await?;
        if samples.is_empty() {
            return Err(CoreError::Other(
                "No sent emails to learn from yet. Send or sync some mail first.".into(),
            ));
        }
        let profile = ai::chat(&cfg, ai::voice_profile_prompt(&samples)).await?;

        let p = profile.clone();
        let now = now_ms();
        self.db
            .write(move |conn| {
                let mut s = repo::settings::get(conn)?;
                s.voice_profile = p;
                s.voice_learned_at = now;
                repo::settings::set(conn, &s)
            })
            .await?;
        Ok(profile)
    }

    /// Up to `k` (incoming → the user's reply) exchanges from their sent mail
    /// most relevant to `query`, for few-shot voice imitation. Prefers semantic
    /// retrieval; falls back to recent sent mail when the index is empty.
    async fn voice_examples(&self, query: &str, k: usize) -> Result<Vec<(String, String)>> {
        let hits = self.vector_hits(query, 40, None).await.unwrap_or_default();
        let hit_ids: Vec<i64> = hits.iter().map(|(id, _)| *id).collect();
        self.db
            .read(move |conn| {
                let sent_ids = repo::messages::filter_sent(conn, &hit_ids)?;
                let mut out: Vec<(String, String)> = Vec::new();
                for mid in sent_ids {
                    if out.len() >= k {
                        break;
                    }
                    if let Some(pair) = build_example_pair(conn, mid)? {
                        out.push(pair);
                    }
                }
                if out.is_empty() {
                    // No index / no similar sent mail: use recent sent as exemplars.
                    for (_, subject, body) in
                        repo::messages::list_sent_bodies(conn, None, k as i64)?
                    {
                        out.push((format!("(Compose a new email. Subject: {subject})"), body));
                    }
                }
                Ok::<_, CoreError>(out)
            })
            .await
    }

    // ---------- search ----------

    pub async fn search(
        &self,
        query: String,
        account_id: Option<i64>,
        limit: i64,
    ) -> Result<repo::search::SearchResults> {
        let mut parsed = search::parse(&query);
        // Scope every branch (lexical, semantic, operator filters) to the UI's
        // active account when one is selected; None searches all accounts.
        parsed.account_id = account_id;
        let limit = limit.clamp(1, 100);
        let t0 = std::time::Instant::now();

        // The lexical DB read and the semantic branch (a CPU-bound model
        // forward pass + KNN) are independent - run them concurrently so
        // latency is max(lexical, semantic), not their sum. Semantic is
        // best-effort and skipped for queries too short to carry meaning.
        let lex_fut = {
            let q = parsed.clone();
            self.db.read(move |conn| {
                repo::search::lexical_candidates(conn, &q, repo::search::candidate_cap(limit))
            })
        };
        let vec_fut = async {
            if parsed.text.chars().count() < 3 {
                Vec::new()
            } else {
                self.vector_hits(&parsed.text, 200, Some(&parsed))
                    .await
                    .unwrap_or_default()
            }
        };
        let (lexical, vec_hits) = tokio::join!(lex_fut, vec_fut);
        let lexical = lexical?;
        let t_branches = t0.elapsed();

        let parsed2 = parsed.clone();
        let out = self
            .db
            .read(move |conn| {
                let now = chrono::Utc::now().timestamp_millis();
                let mut out = repo::search::rank(conn, &parsed2, lexical, &vec_hits, limit, now)?;
                out.explain = repo::search::explain(conn, &parsed2)?;
                Ok(out)
            })
            .await;
        // Query text stays out of the log: it is often a name or address.
        tracing::debug!(
            query_chars = parsed.text.chars().count(),
            "search: branches {:?}, rank+hydrate {:?}",
            t_branches,
            t0.elapsed() - t_branches
        );
        out
    }

    /// What `query` will do - its understood filters and anything it could
    /// not use - for the search box's live explain row. Cheap: parsing plus a
    /// label-table lookup, so it can run on every keystroke.
    pub async fn explain_search(&self, query: String) -> Result<search::SearchExplain> {
        self.db
            .read(move |conn| repo::search::explain(conn, &search::parse(&query)))
            .await
    }

    /// Remember that `thread_id` was opened from a search for `query`, so
    /// future searches rank it (and its sender) higher. Local only.
    pub async fn record_search_open(&self, query: String, thread_id: i64) -> Result<()> {
        let key = search::parse(&query).terms.join(" ");
        self.db
            .write(move |conn| {
                repo::search_history::record(
                    conn,
                    &key,
                    thread_id,
                    chrono::Utc::now().timestamp_millis(),
                )
            })
            .await
    }

    pub async fn clear_search_history(&self) -> Result<()> {
        self.db
            .write(|conn| repo::search_history::clear(conn))
            .await
    }

    /// Embed `text` as a query and return the top-`k` (message_id, score) hits
    /// from the in-memory index. Empty when no local model is loaded. Query
    /// embeddings are cached, so repeated or backspaced-over queries skip the
    /// model forward pass entirely.
    async fn vector_hits(
        &self,
        text: &str,
        k: usize,
        scope: Option<&search::ParsedQuery>,
    ) -> Result<Vec<(i64, f32)>> {
        let Some(embedder) = self.embed.embedder().await else {
            return Ok(Vec::new());
        };
        let qv = match self.embed.cached_query(text).await {
            Some(v) => v,
            None => {
                let t = text.to_string();
                let v = tokio::task::spawn_blocking(move || embedder.embed_query(&t))
                    .await
                    .map_err(|e| CoreError::Other(format!("embed query join: {e}")))??;
                self.embed.cache_query(text.to_string(), v.clone()).await;
                v
            }
        };
        let scoped_ids = match scope.cloned() {
            Some(query) => Some(
                self.db
                    .read(move |conn| repo::search::semantic_candidate_ids(conn, &query))
                    .await?,
            ),
            None => None,
        };
        let idx = self.embed.index.read().await;
        Ok(match scoped_ids {
            Some(ids) => idx.search_where(&qv, k, |id| ids.contains(&id)),
            None => idx.search(&qv, k),
        })
    }

    /// Pre-compute and cache the query embedding for `query` while the user is
    /// still typing, so the search that fires when they pause skips the model
    /// forward pass. Best-effort: no-ops when the model isn't loaded, the
    /// query is too short for the semantic branch, or it's already cached.
    pub async fn warm_query_embedding(&self, query: String) {
        let parsed = search::parse(&query);
        if parsed.text.chars().count() < 3 {
            return;
        }
        let Some(embedder) = self.embed.embedder().await else {
            return;
        };
        if self.embed.cached_query(&parsed.text).await.is_some() {
            return;
        }
        let t = parsed.text.clone();
        if let Ok(Ok(v)) = tokio::task::spawn_blocking(move || embedder.embed_query(&t)).await {
            self.embed.cache_query(parsed.text, v).await;
        }
    }

    // ---------- semantic index / RAG ----------

    pub async fn embedding_status(&self) -> Result<EmbeddingStatus> {
        let settings = self.db.read(|conn| repo::settings::get(conn)).await?;
        let enabled = self.local_embeddings && settings.embedding_backend == "local";
        let model = settings.embedding_model.clone();
        let model_id = embed::spec_or_default(&model).key.to_string();
        let m = model_id.clone();
        let (total, embedded, pending) = self
            .db
            .read(move |conn| repo::embeddings::counts(conn, &m))
            .await?;
        let ready = self.embed.embedder().await.is_some()
            && *self.embed.active_model.read().await == model_id;
        let model_on_disk = embed::model_present(&self.paths.models_dir(), &model_id);
        let download = self.embed.download.snapshot();
        Ok(EmbeddingStatus {
            enabled,
            model: model_id,
            total,
            embedded,
            pending,
            ready,
            model_on_disk,
            downloading: download.is_some(),
            download_bytes: download.map_or(0, |(received, _)| received),
            download_total: download.map_or(0, |(_, total)| total),
        })
    }

    /// Requeue the whole mailbox for (re-)embedding. The worker drains it.
    pub async fn semantic_reindex(&self) -> Result<i64> {
        let n = self
            .db
            .write(|conn| repo::embeddings::mark_all_pending(conn))
            .await?;
        Ok(n as i64)
    }

    /// Operator-aware hybrid retrieval (semantic RAG fused with `from:`/`to:`/
    /// `subject:`/`is:`/`has:` keyword filters) hydrated to message details for
    /// citation. Powers the assistant's first-message seed and its `search_inbox`
    /// tool, so the model can search by meaning, sender, recipient, and more.
    async fn retrieve_search(
        &self,
        query: &str,
        k: usize,
        account_id: Option<i64>,
    ) -> Result<Vec<MessageDetail>> {
        let mut parsed = crate::search::parse(query);
        parsed.account_id = account_id;
        // Semantic branch only carries meaning for queries of a few chars+.
        let vec_hits = if parsed.text.chars().count() >= 3 {
            self.vector_hits(&parsed.text, 200, Some(&parsed))
                .await
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let k = k as i64;
        self.db
            .read(move |conn| {
                let ids = repo::search::message_hits(conn, &parsed, &vec_hits, k)?;
                let mut out = Vec::new();
                for id in ids {
                    if let Ok(d) = repo::messages::detail(conn, id) {
                        out.push(d);
                    }
                }
                Ok::<_, CoreError>(out)
            })
            .await
    }

    /// Make sure `msgs` carry their bodies: request any not yet downloaded and
    /// wait briefly for them, so the model reads real text instead of a
    /// one-line snippet. Returns whatever is available when the wait ends.
    async fn ensure_bodies(&self, msgs: Vec<MessageDetail>) -> Vec<MessageDetail> {
        let missing = |m: &MessageDetail| {
            m.text_body.as_deref().is_none_or(|b| b.trim().is_empty())
                && (m.body_state == "none" || m.body_state == "fetching")
        };
        let pending: Vec<(i64, i64)> = msgs
            .iter()
            .filter(|m| missing(m))
            .map(|m| (m.account_id, m.id))
            .collect();
        if pending.is_empty() {
            return msgs;
        }
        for &(account_id, id) in &pending {
            self.request_body(account_id, id).await;
        }
        let ids: Vec<i64> = pending.iter().map(|p| p.1).collect();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
        let mut fresh = loop {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            let want = ids.clone();
            let fresh: std::collections::HashMap<i64, MessageDetail> = self
                .db
                .read(move |conn| {
                    Ok::<_, CoreError>(
                        want.iter()
                            .filter_map(|&id| repo::messages::detail(conn, id).ok())
                            .map(|d| (d.id, d))
                            .collect(),
                    )
                })
                .await
                .unwrap_or_default();
            let done = ids
                .iter()
                .all(|id| fresh.get(id).is_none_or(|d| !missing(d)));
            if done || std::time::Instant::now() >= deadline {
                break fresh;
            }
        };
        msgs.into_iter()
            .map(|m| match fresh.remove(&m.id) {
                Some(d) if !missing(&d) => d,
                _ => m,
            })
            .collect()
    }

    // ---------- snippets / splits / settings ----------

    pub async fn list_snippets(&self) -> Result<Vec<Snippet>> {
        self.db.read(|conn| repo::snippets::list(conn)).await
    }

    pub async fn save_snippet(
        &self,
        id: Option<i64>,
        name: String,
        shortcut: Option<String>,
        subject: Option<String>,
        body_text: String,
    ) -> Result<Snippet> {
        self.db
            .write(move |conn| {
                repo::snippets::save(
                    conn,
                    id,
                    &name,
                    shortcut.as_deref(),
                    subject.as_deref(),
                    &body_text,
                )
            })
            .await
    }

    pub async fn delete_snippet(&self, id: i64) -> Result<()> {
        self.db
            .write(move |conn| repo::snippets::delete(conn, id))
            .await
    }

    pub async fn use_snippet(&self, id: i64) -> Result<()> {
        self.db
            .write(move |conn| repo::snippets::bump_usage(conn, id))
            .await
    }

    pub async fn list_splits(&self) -> Result<Vec<SplitRule>> {
        self.db.read(|conn| repo::splits::list(conn)).await
    }

    /// First split rule (in position order) that matches a thread, if any.
    /// `threads.routed_tab` can't answer this for rules with a `target` (they
    /// write the target's route key, not `split:<id>`), so re-run the matcher.
    pub async fn find_matching_split(&self, thread_id: i64) -> Result<Option<SplitRule>> {
        self.db
            .read(move |conn| {
                let rules = repo::splits::list(conn)?;
                let decision = route::decide(&route::RuleSubject::load(conn, thread_id)?, &rules);
                Ok(decision
                    .matched_split
                    .and_then(|id| rules.into_iter().find(|r| r.id == id)))
            })
            .await
    }

    /// Move threads into an inbox tab by hand (#227): `tab` is a route key,
    /// "important", "other", "label:<id>" (a category) or "split:<id>".
    pub async fn move_to_tab(&self, thread_ids: Vec<i64>, tab: String) -> Result<()> {
        self.db
            .write(move |conn| {
                let tx = conn.transaction()?;
                for id in &thread_ids {
                    route::move_to_tab(&tx, *id, &tab)?;
                }
                tx.commit()?;
                Ok(())
            })
            .await
    }

    /// Why a thread is in its tab: the stored route plus a trace of every split
    /// rule tried. `current` can differ from the rules' verdict when the AI
    /// classifier or the heuristic routed the thread.
    pub async fn explain_route(&self, thread_id: i64) -> Result<route::RouteExplanation> {
        self.db
            .read(move |conn| {
                let current: Option<String> = conn
                    .query_row(
                        "SELECT routed_tab FROM threads WHERE id = ?1",
                        rusqlite::params![thread_id],
                        |r| r.get(0),
                    )
                    .optional()?
                    .flatten();
                let rules = repo::splits::list(conn)?;
                let decision = route::explain(&route::RuleSubject::load(conn, thread_id)?, &rules);
                Ok(route::RouteExplanation { current, decision })
            })
            .await
    }

    /// Dry-run a draft condition against recent mail for the rule editor.
    pub async fn preview_split_condition(
        &self,
        condition: RuleCondition,
        limit: usize,
    ) -> Result<route::decide::ConditionPreview> {
        self.db
            .read(move |conn| route::decide::preview(conn, &condition, 2000, limit.min(50)))
            .await
    }

    pub async fn save_split(
        &self,
        id: Option<i64>,
        name: String,
        position: i64,
        query: SplitRuleQuery,
        condition: Option<RuleCondition>,
        target: Option<RouteKey>,
        ai: Option<AiCheck>,
        count_all: bool,
        apply_existing: bool,
    ) -> Result<SplitRule> {
        self.save_split_if_current(
            id,
            name,
            position,
            query,
            condition,
            target,
            ai,
            count_all,
            apply_existing,
            None,
        )
        .await
    }

    pub async fn save_split_if_current(
        &self,
        id: Option<i64>,
        name: String,
        position: i64,
        query: SplitRuleQuery,
        condition: Option<RuleCondition>,
        target: Option<RouteKey>,
        ai: Option<AiCheck>,
        count_all: bool,
        apply_existing: bool,
        expected: Option<SplitRule>,
    ) -> Result<SplitRule> {
        let saved = self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;
                if let Some(cond) = &condition {
                    let user_labels: Vec<i64> = repo::labels::list(&tx)?
                        .into_iter()
                        .filter(|l| !l.is_auto)
                        .map(|l| l.id)
                        .collect();
                    let errs = cond.validate(&user_labels);
                    if !errs.is_empty() {
                        let msg = errs.iter().map(|e| e.to_string()).collect::<Vec<_>>();
                        return Err(CoreError::Other(format!(
                            "invalid rule condition: {}",
                            msg.join("; ")
                        )));
                    }
                }
                route::reroute::validate_target(&tx, id, target)?;
                let before = repo::splits::list(&tx)?;
                repo::splits::check_expected(&before, id, expected.as_ref())?;
                let saved = repo::splits::save(
                    &tx,
                    id,
                    &name,
                    position,
                    &query,
                    condition.as_ref(),
                    target,
                    ai.as_ref(),
                    count_all,
                )?;
                tx.commit()?;
                Ok((saved, before))
            })
            .await?;
        let (saved, before) = saved;
        self.apply_rule_change(before, apply_existing).await?;
        Ok(saved)
    }

    pub async fn set_split_color(&self, id: i64, color: Option<String>) -> Result<()> {
        if color.as_ref().is_some_and(|color| {
            color.len() != 7
                || !color.starts_with('#')
                || !color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
        }) {
            return Err(CoreError::Other("invalid split color".into()));
        }
        self.db
            .write(move |conn| repo::splits::set_color(conn, id, color.as_deref()))
            .await
    }

    /// Delete a split. Threads in its tab always fall back to the AI,
    /// heuristic or Important/Other (they'd be invisible otherwise); with
    /// `apply_existing`, other inbox threads it out-prioritized are re-sorted
    /// too.
    pub async fn delete_split(&self, id: i64, apply_existing: bool) -> Result<()> {
        self.delete_split_if_current(id, apply_existing, None).await
    }

    pub async fn delete_split_if_current(
        &self,
        id: i64,
        apply_existing: bool,
        expected: Option<SplitRule>,
    ) -> Result<()> {
        let before = self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;
                let before = repo::splits::list(&tx)?;
                repo::splits::check_expected(&before, Some(id), expected.as_ref())?;
                route::reroute::detach_targets_to(&tx, id)?;
                repo::splits::delete(&tx, id)?;
                tx.commit()?;
                Ok(before)
            })
            .await?;
        self.apply_rule_change(before, apply_existing).await?;
        Ok(())
    }

    /// What a pending rule edit, delete or reorder would do to existing inbox
    /// mail, so the UI can ask "move N threads?" before saving. Read-only.
    pub async fn preview_rule_change(
        &self,
        change: route::reroute::RuleChange,
    ) -> Result<route::reroute::RuleChangeImpact> {
        self.db
            .read(move |conn| {
                let before = repo::splits::list(conn)?;
                let after = change.apply_to(&before);
                route::reroute::impact(conn, &before, &after, 5)
            })
            .await
    }

    /// Bring stored routing in line with a rule change from `before` to the
    /// current rules. Threads left in a tab that no longer exists are always
    /// re-routed; with `apply_existing`, every inbox thread whose rule outcome
    /// changed moves too (chunked, so sync can interleave). Never touches AI or
    /// heuristic decisions the change doesn't affect. Returns threads moved.
    async fn apply_rule_change(
        &self,
        before: Vec<SplitRule>,
        apply_existing: bool,
    ) -> Result<usize> {
        let (after, fallback) = self
            .db
            .read(|conn| {
                let s = repo::settings::get(conn)?;
                Ok((
                    repo::splits::list(conn)?,
                    route::Fallback::from_settings(s.auto_labels_enabled, s.ai_categorize),
                ))
            })
            .await?;
        let mut moved = 0;
        if apply_existing {
            let ids = self
                .db
                .read(|conn| route::reroute::inbox_thread_ids(conn))
                .await?;
            for chunk in ids.chunks(route::reroute::CHUNK) {
                let (chunk, b, a) = (chunk.to_vec(), before.clone(), after.clone());
                moved += self
                    .db
                    .write(move |conn| {
                        let tx = conn.transaction()?;
                        let n = route::reroute::apply_diff(&tx, &b, &a, fallback, &chunk)?;
                        tx.commit()?;
                        Ok(n)
                    })
                    .await?;
            }
        }
        moved += self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;
                let orphans = route::reroute::orphaned_thread_ids(&tx)?;
                for &id in &orphans {
                    route::route_thread_deterministic(&tx, &after, fallback, id)?;
                }
                tx.commit()?;
                Ok(orphans.len())
            })
            .await?;
        // Also wakes the background AI router for any thread now 'pending'.
        self.bus.emit(CoreEvent::MailUpdated { thread_ids: vec![] });
        Ok(moved)
    }

    /// Persist a single shared tab order across custom splits and auto-label
    /// tabs. `order` lists every reorderable tab top-to-bottom as `(kind, id)`
    /// where `kind` is `"split"` or `"label"`; its index becomes the row's
    /// `position`. Built-in Important/Other are pinned and never included.
    ///
    /// Only re-resolves routing when the splits' relative priority actually
    /// changed (moving an auto-label around can't affect first-match-wins), so a
    /// pure label move stays cheap.
    pub async fn reorder_tabs(
        &self,
        order: Vec<(String, i64)>,
        apply_existing: bool,
    ) -> Result<()> {
        let before = self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;
                let split_ids = |tx: &rusqlite::Transaction| -> rusqlite::Result<Vec<i64>> {
                    tx.prepare("SELECT id FROM split_rules ORDER BY position, id")?
                        .query_map([], |r| r.get(0))?
                        .collect()
                };
                let before_rules = repo::splits::list(&tx)?;
                let before = split_ids(&tx)?;
                for (i, (kind, id)) in order.iter().enumerate() {
                    let pos = i as i64;
                    match kind.as_str() {
                        "split" => tx.execute(
                            "UPDATE split_rules SET position = ?2 WHERE id = ?1",
                            rusqlite::params![id, pos],
                        )?,
                        "label" => tx.execute(
                            "UPDATE labels SET position = ?2 WHERE id = ?1",
                            rusqlite::params![id, pos],
                        )?,
                        _ => 0,
                    };
                }
                let after = split_ids(&tx)?;
                tx.commit()?;
                Ok((before != after).then_some(before_rules))
            })
            .await?;
        if let Some(before) = before {
            self.apply_rule_change(before, apply_existing).await?;
        } else {
            self.bus.emit(CoreEvent::MailUpdated { thread_ids: vec![] });
        }
        Ok(())
    }

    pub async fn list_labels(&self) -> Result<Vec<Label>> {
        self.db.read(|conn| repo::labels::list(conn)).await
    }

    pub async fn save_label(
        &self,
        id: Option<i64>,
        name: String,
        color: String,
        position: i64,
    ) -> Result<Label> {
        self.db
            .write(move |conn| repo::labels::save(conn, id, &name, &color, position))
            .await
    }

    pub async fn delete_label(&self, id: i64) -> Result<()> {
        let previous_rules = self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;
                let was_category = repo::labels::get(&tx, id)?.is_some_and(|l| l.is_auto);
                let before = repo::splits::list(&tx)?;
                let tab = before
                    .iter()
                    .find(|rule| {
                        rule.query.label_tab_id == Some(id)
                            && rule.condition == Some(RuleCondition::Label { id })
                            && rule.target.is_none()
                            && rule.ai.is_none()
                    })
                    .map(|rule| rule.id);
                if let Some(tab_id) = tab {
                    route::reroute::detach_targets_to(&tx, tab_id)?;
                    repo::splits::delete(&tx, tab_id)?;
                }
                repo::labels::delete(&tx, id)?;
                if was_category {
                    route::clear_cache(&tx)?;
                }
                tx.commit()?;
                Ok(tab.map(|_| before))
            })
            .await?;
        if let Some(before) = previous_rules {
            self.apply_rule_change(before, true).await?;
        }
        Ok(())
    }

    /// Add a custom AI category: an auto label the classifier can pick, with
    /// optional guidance for the model. Cached verdicts are dropped so senders
    /// are re-judged against the new list.
    pub async fn create_category(
        &self,
        name: String,
        color: String,
        description: String,
    ) -> Result<Label> {
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err(CoreError::Other("category name is empty".into()));
        }
        let label = self
            .db
            .write(move |conn| {
                let label = repo::labels::create_auto(conn, &name, &color)?;
                if !description.trim().is_empty() {
                    let mut settings = repo::settings::get(conn)?;
                    settings
                        .ai_category_descriptions
                        .insert(label.keyword.clone(), description.trim().to_string());
                    repo::settings::set(conn, &settings)?;
                }
                route::clear_cache(conn)?;
                Ok(label)
            })
            .await?;
        Ok(label)
    }

    pub async fn restore_auto_labels(&self) -> Result<i64> {
        let restored = self
            .db
            .write(|conn| repo::labels::restore_auto_defaults(conn))
            .await?;
        if restored > 0 {
            self.reroute_all_sync().await?;
        }
        Ok(restored)
    }

    /// Re-sort every inbox thread (rules, categories, AI queue) without running
    /// the automation rules. Behind "Re-run auto labels" in the split inbox
    /// settings and the palette, where archiving or trashing mail, or one AI
    /// request per conversation, would come as a surprise.
    pub async fn relabel_auto(&self) -> Result<i64> {
        self.resort(false).await
    }

    /// Re-resolve every inbox thread's tab from scratch, run the automation
    /// rules over the inbox, and drain the AI queue, so the caller sees the
    /// final state. Behind "Run automations", which asks first when a rule
    /// would archive, trash or call the AI.
    pub async fn reroute_all(&self) -> Result<i64> {
        self.resort(true).await
    }

    /// [`Core::reroute_all`]. Without `automations` the automation rules don't
    /// run, as for [`Core::relabel_auto`] and the one-shot startup backfill,
    /// which must never archive or relabel old mail on its own.
    async fn resort(&self, automations: bool) -> Result<i64> {
        let n = self.reroute_all_sync().await?;
        // Automations before the AI categories, as for new mail (see
        // ai_router_loop), so a rule's route_to wins over the category.
        if automations {
            self.run_automations_on_inbox().await?;
        }
        // Drain the AI queue now so the caller sees the final state. A failing
        // model leaves the rest 'pending' for the background router.
        while let Ok(done) = self.classify_pending(200).await {
            if done == 0 {
                break;
            }
        }
        Ok(n)
    }

    /// Deterministic re-route of every inbox thread (rules, then the heuristic
    /// or the AI queue), in chunks so sync can interleave. Clears the AI
    /// sender cache so an edited category prompt re-evaluates. Local AI
    /// annotations are kept, and the automation rules don't run here (see
    /// [`Core::reroute_all`]).
    async fn reroute_all_sync(&self) -> Result<i64> {
        let (ids, splits, fallback) = self
            .db
            .write(|conn| {
                // Keep the one-shot backfill marker; drop real sender decisions.
                conn.execute(
                    "DELETE FROM route_cache WHERE sender_domain <> '__routing_backfill__'",
                    [],
                )?;
                let s = repo::settings::get(conn)?;
                Ok((
                    route::reroute::inbox_thread_ids(conn)?,
                    repo::splits::list(conn)?,
                    route::Fallback::from_settings(s.auto_labels_enabled, s.ai_categorize),
                ))
            })
            .await?;
        let mut n = 0i64;
        for chunk in ids.chunks(route::reroute::CHUNK) {
            let (chunk, splits) = (chunk.to_vec(), splits.clone());
            n += self
                .db
                .write(move |conn| {
                    let tx = conn.transaction()?;
                    for &id in &chunk {
                        route::route_thread_deterministic(&tx, &splits, fallback, id)?;
                    }
                    tx.commit()?;
                    Ok(chunk.len() as i64)
                })
                .await?;
        }
        n += self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;
                let orphans = route::reroute::orphaned_thread_ids(&tx)?;
                for &id in &orphans {
                    route::route_thread_deterministic(&tx, &splits, fallback, id)?;
                }
                tx.commit()?;
                Ok(orphans.len() as i64)
            })
            .await?;
        // Routing changed across many threads; a blanket refresh is fine here.
        // The emit also wakes the background AI router to handle any 'pending'.
        self.bus.emit(CoreEvent::MailUpdated { thread_ids: vec![] });
        Ok(n)
    }

    /// Resolve up to `limit` threads waiting as `pending`: first the AI
    /// checks of split rules (in rule order), then the category. Each AI step
    /// tries the decision models, then the chat model; with no AI configured
    /// at all, checks count as "no" and categories use the built-in heuristic,
    /// so nothing stays pending for want of an API key. A configured AI that
    /// fails leaves the thread pending for a later retry.
    ///
    /// Adding a category or changing a rule doesn't wait for this. Answers to
    /// the old questions are dropped then, and the threads are asked about anew.
    pub async fn classify_pending(&self, limit: i64) -> Result<i64> {
        let _guard = self.ai_router_lock.lock().await;
        loop {
            if let Some(count) = self.classify_once(limit).await? {
                return Ok(count);
            }
            tracing::debug!("ai routing: the tabs changed meanwhile, asking again");
        }
    }

    /// One pass of [`Core::classify_pending`]; `None` when its answers were
    /// dropped.
    async fn classify_once(&self, limit: i64) -> Result<Option<i64>> {
        let RoutingInputs {
            settings,
            splits,
            catalog,
        } = self.db.read(|conn| RoutingInputs::load(conn)).await?;
        let fallback =
            route::Fallback::from_settings(settings.auto_labels_enabled, settings.ai_categorize);
        // (thread id, facts if it has inbound mail, rule facts)
        let (jobs, cache) = self
            .db
            .read(move |conn| {
                let ids: Vec<i64> = conn
                    .prepare(
                        "SELECT id FROM threads WHERE routed_tab = 'pending'
                         ORDER BY last_message_at DESC LIMIT ?1",
                    )?
                    .query_map(rusqlite::params![limit], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                let mut jobs = Vec::new();
                for id in ids {
                    jobs.push((
                        id,
                        route::thread_facts(conn, id)?,
                        route::RuleSubject::load(conn, id)?,
                    ));
                }
                Ok((jobs, route::load_cache(conn)?))
            })
            .await?;
        if jobs.is_empty() {
            return Ok(Some(0));
        }

        let split_ai = if splits.iter().any(|s| s.ai.is_some()) {
            self.deciders(&settings, settings.decision_use_splits).await
        } else {
            Deciders {
                decision: Vec::new(),
                chat: None,
                min_confidence: 0.0,
            }
        };
        let cat_ai = if fallback == route::Fallback::Ai {
            self.deciders(&settings, settings.decision_use_categories)
                .await
        } else {
            Deciders {
                decision: Vec::new(),
                chat: None,
                min_confidence: 0.0,
            }
        };

        enum Verdict {
            /// A split (or other route key) claimed the thread.
            Route(String),
            /// AI category keyword, `None` = no category.
            Category(Option<String>),
            /// No AI: built-in header heuristic.
            Heuristic(route::ThreadFacts),
            Unrouted,
        }
        let mut resolved: Vec<(i64, Verdict)> = Vec::new();
        let mut decided: HashMap<String, Option<String>> = HashMap::new();
        let mut cache_writes: Vec<(String, String)> = Vec::new();
        let mut failures = 0usize;

        for (tid, facts, subject) in jobs {
            // 1. Split rules, with their AI checks answered.
            let candidates = route::decide::ai_candidates(&subject, &splits);
            let mut yes: HashSet<i64> = HashSet::new();
            if !candidates.is_empty()
                && let Some(facts) = &facts
            {
                let checks: Vec<(String, String, f64)> = candidates
                    .iter()
                    .filter_map(|sp| {
                        let ai = sp.ai.as_ref()?;
                        Some((
                            format!("split_{}", sp.id),
                            ai.instruction.clone(),
                            ai.min_confidence.unwrap_or(split_ai.min_confidence),
                        ))
                    })
                    .collect();
                match split_ai.checks(facts, None, &checks).await {
                    Ok(ids) => {
                        yes = candidates
                            .iter()
                            .filter(|sp| ids.contains(&format!("split_{}", sp.id)))
                            .map(|sp| sp.id)
                            .collect();
                    }
                    Err(e) => {
                        failures += 1;
                        tracing::warn!("split ai checks failed for thread {tid}: {e}");
                        continue;
                    }
                }
            }
            if let Some(key) = route::decide::decide_with_answers(&subject, &splits, &yes).route {
                resolved.push((tid, Verdict::Route(key.to_string())));
                continue;
            }

            // 2. Category.
            let Some(facts) = facts else {
                resolved.push((tid, Verdict::Unrouted));
                continue;
            };
            match fallback {
                route::Fallback::Off => resolved.push((tid, Verdict::Unrouted)),
                route::Fallback::Heuristic => resolved.push((tid, Verdict::Heuristic(facts))),
                route::Fallback::Ai if !cat_ai.any() => {
                    resolved.push((tid, Verdict::Heuristic(facts)))
                }
                route::Fallback::Ai => {
                    let domain = route::sender_domain(&facts.from_addr);
                    let kw = if let Some(hit) = cache.get(&domain) {
                        // Cache stores the category keyword, "" = no category.
                        (!hit.is_empty()).then(|| hit.clone())
                    } else if let Some(d) = decided.get(&domain) {
                        d.clone()
                    } else {
                        match cat_ai
                            .category(&facts, &settings.ai_category_prompt, &catalog)
                            .await
                        {
                            Ok(kw) => {
                                decided.insert(domain.clone(), kw.clone());
                                cache_writes.push((domain.clone(), kw.clone().unwrap_or_default()));
                                kw
                            }
                            // Transient failure: leave this thread 'pending' so it
                            // retries, and don't poison the cache for the sender.
                            Err(e) => {
                                failures += 1;
                                tracing::warn!("ai categorize failed for thread {tid}: {e}");
                                continue;
                            }
                        }
                    };
                    resolved.push((tid, Verdict::Category(kw)));
                }
            }
        }

        if resolved.is_empty() && failures > 0 {
            // Every model call failed (offline, quota, bad key). Report it so
            // the router backs off instead of retrying in a tight loop; the
            // threads stay 'pending' and keep their Important/Other fallback.
            return Err(CoreError::Other(format!(
                "ai routing: all {failures} classification call(s) failed"
            )));
        }

        let asked = RoutingInputs {
            settings,
            splits,
            catalog,
        };
        let count = self
            .db
            .write(move |conn| {
                use rusqlite::OptionalExtension;
                let tx = conn.transaction()?;
                let conn = &*tx;
                if !asked.same_questions(&RoutingInputs::load(conn)?) {
                    return Ok(None);
                }
                for (domain, key) in &cache_writes {
                    route::cache_put(conn, domain, key)?;
                }
                let mut count = 0i64;
                for (tid, verdict) in &resolved {
                    let key = match verdict {
                        Verdict::Route(k) => Some(k.clone()),
                        Verdict::Category(Some(kw)) => conn
                            .query_row(
                                "SELECT id FROM labels WHERE keyword = ?1 AND is_auto = 1",
                                rusqlite::params![kw],
                                |r| r.get::<_, i64>(0),
                            )
                            .optional()?
                            .map(|id| format!("label:{id}")),
                        Verdict::Category(None) | Verdict::Unrouted => None,
                        Verdict::Heuristic(facts) => route::heuristic_key(conn, facts)?,
                    };
                    // Sync or a rule edit routed the thread while the model was
                    // thinking: that newer decision wins.
                    if route::apply_ai_tab(conn, *tid, key.as_deref())? {
                        count += 1;
                    }
                }
                tx.commit()?;
                Ok(Some(count))
            })
            .await?;
        if count.is_some_and(|n| n > 0) {
            self.bus.emit(CoreEvent::MailUpdated { thread_ids: vec![] });
        }
        Ok(count)
    }

    /// Run the user's automation rules on newly received mail, once per
    /// message. A rule matches when its condition (the rule decision API) holds
    /// and, if it has an AI instruction, the decision model (or the chat
    /// classifier as fallback) says yes. Only the rule's own action allow-list
    /// runs. This is the only pass that fires `webhook` actions. Mail in the
    /// Bin or Spam is never automated (see
    /// [`repo::folders::skips_automations`]). Returns the number of threads
    /// processed.
    pub async fn run_automations(&self, limit: i64) -> Result<i64> {
        self.run_automations_on(AutomationScope::New(limit)).await
    }

    /// Run the automation rules over every conversation already in the inbox,
    /// whatever its age and whether they ran on it before: the explicit "Run
    /// automations" action, so a rule also files the mail that arrived before
    /// it was made. Webhooks stay quiet here: they announce new mail, once.
    /// In chunks, so sync and the background router interleave.
    async fn run_automations_on_inbox(&self) -> Result<i64> {
        let ids = self
            .db
            .read(|conn| route::reroute::inbox_thread_ids(conn))
            .await?;
        let mut processed = 0;
        let mut first_error = None;
        for chunk in ids.chunks(50) {
            match self
                .run_automations_on(AutomationScope::Threads(chunk.to_vec()))
                .await
            {
                Ok(n) => processed += n,
                Err(error) => {
                    tracing::warn!("automations on existing mail: {error}");
                    first_error.get_or_insert(error);
                }
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        Ok(processed)
    }

    async fn run_automations_on(&self, scope: AutomationScope) -> Result<i64> {
        /// Mail older than this is never automated, so a fresh account's
        /// backfill or a long outage can't archive history.
        const MAX_AGE_MS: i64 = 3 * 24 * 60 * 60 * 1000;
        let _guard = self.ai_router_lock.lock().await;
        let settings = self.db.read(|conn| repo::settings::get(conn)).await?;
        let rules: Vec<AiAutomationRule> = settings
            .ai_automation_rules
            .iter()
            .filter(|rule| {
                rule.enabled
                    && !rule.actions.is_empty()
                    && (rule.condition.is_some() || !rule.instruction.trim().is_empty())
            })
            .cloned()
            .collect();
        let cutoff = now_ms() - MAX_AGE_MS;
        let no_rules = rules.is_empty();
        let only_new = matches!(scope, AutomationScope::New(_));
        if no_rules && matches!(scope, AutomationScope::Threads(_)) {
            return Ok(0);
        }

        // (thread id, newest inbound message id, rule facts, AI facts)
        let jobs = self
            .db
            .write(move |conn| {
                // Mail nothing will ever automate is settled right away, so
                // creating a rule later doesn't sweep up a backlog.
                if no_rules {
                    conn.execute(
                        "UPDATE messages SET automations_applied = 1 WHERE automations_applied = 0",
                        [],
                    )?;
                    return Ok(Vec::new());
                }
                let rows = match &scope {
                    AutomationScope::New(limit) => {
                        conn.execute(
                            "UPDATE messages SET automations_applied = 1
                             WHERE automations_applied = 0
                               AND (date < ?1 OR is_outgoing = 1 OR is_draft = 1)",
                            rusqlite::params![cutoff],
                        )?;
                        // Nor mail in the Bin or Spam. Mail deleted or marked
                        // as spam elsewhere comes back as a new row there,
                        // which must not fire a rule again.
                        for folder in repo::folders::automation_skipped_ids(conn)? {
                            conn.execute(
                                "UPDATE messages SET automations_applied = 1
                                 WHERE folder_id = ?1 AND automations_applied = 0",
                                [folder],
                            )?;
                        }
                        let mut stmt = conn.prepare(
                            "SELECT thread_id, MAX(id) FROM messages
                             WHERE automations_applied = 0 AND is_outgoing = 0 AND is_draft = 0
                             GROUP BY thread_id ORDER BY MAX(date) DESC LIMIT ?1",
                        )?;
                        stmt.query_map(rusqlite::params![limit], |r| {
                            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
                        })?
                        .collect::<rusqlite::Result<Vec<_>>>()?
                    }
                    AutomationScope::Threads(ids) => {
                        let mut rows = Vec::new();
                        for &tid in ids {
                            let mid: Option<i64> = conn.query_row(
                                "SELECT MAX(id) FROM messages
                                 WHERE thread_id = ?1 AND is_outgoing = 0 AND is_draft = 0",
                                rusqlite::params![tid],
                                |r| r.get(0),
                            )?;
                            rows.extend(mid.map(|mid| (tid, mid)));
                        }
                        rows
                    }
                };
                let mut out = Vec::new();
                for (tid, mid) in rows {
                    let subject = route::RuleSubject::load(conn, tid)?;
                    let facts = route::thread_facts(conn, tid)?;
                    out.push((tid, mid, subject, facts));
                }
                Ok(out)
            })
            .await?;
        if jobs.is_empty() {
            return Ok(0);
        }

        let needs_ai = rules.iter().any(|r| !r.instruction.trim().is_empty());
        let ai = if needs_ai {
            self.deciders(&settings, settings.decision_use_rules).await
        } else {
            Deciders {
                decision: Vec::new(),
                chat: None,
                min_confidence: 0.0,
            }
        };

        // Deterministic gate first; only survivors with an AI check cost a
        // model call.
        let gated: Vec<Vec<&AiAutomationRule>> = jobs
            .iter()
            .map(|(_, _, subject, _)| {
                rules
                    .iter()
                    .filter(|r| {
                        r.condition
                            .as_ref()
                            .is_none_or(|c| route::decide::matches(c, subject))
                    })
                    .collect()
            })
            .collect();
        let (bodies, deferred) = self.check_bodies(&jobs, &gated, &ai, only_new).await?;

        // (thread id, newest message id, actions to run in rule order)
        let mut plans: Vec<(i64, i64, Vec<AiAutomationAction>)> = Vec::new();
        let mut hooks: Vec<PendingWebhook> = Vec::new();
        let mut failures = 0usize;
        for ((tid, mid, _, facts), gated) in jobs.into_iter().zip(gated) {
            // Its body is still downloading: leave it unautomated; the
            // MailUpdated sent when the body lands starts the next pass, and
            // if it never lands, a pass runs when the wait is over.
            if facts
                .as_ref()
                .is_some_and(|f| deferred.contains(&f.message_id))
            {
                continue;
            }
            let checks: Vec<(String, String, f64, bool)> = gated
                .iter()
                .filter(|r| !r.instruction.trim().is_empty())
                .map(|r| {
                    (
                        r.id.clone(),
                        r.instruction.clone(),
                        r.min_confidence.unwrap_or(ai.min_confidence),
                        r.read_body,
                    )
                })
                .collect();
            let mut yes: HashSet<String> = HashSet::new();
            if let (false, Some(facts)) = (checks.is_empty(), &facts) {
                let body = bodies.get(&facts.message_id).map(String::as_str);
                match ai.rule_checks(facts, body, &checks).await {
                    Ok(ids) => yes = ids,
                    // A configured model that failed: retry this message on a
                    // later pass rather than silently dropping its AI rules.
                    Err(e) => {
                        failures += 1;
                        tracing::warn!("automation checks failed for thread {tid}: {e}");
                        continue;
                    }
                }
            }
            let ai_yes: HashSet<&str> = yes.iter().map(String::as_str).collect();
            plans.push((tid, mid, actions_for(&gated, &ai_yes)));
            if only_new {
                hooks.extend(webhooks_for(&gated, &ai_yes, tid, mid));
            }
        }

        fn actions_for(
            gated: &[&AiAutomationRule],
            ai_yes: &std::collections::HashSet<&str>,
        ) -> Vec<AiAutomationAction> {
            // The user's rule/action order, so compound behavior is deterministic.
            gated
                .iter()
                .filter(|r| r.instruction.trim().is_empty() || ai_yes.contains(r.id.as_str()))
                .flat_map(|r| r.actions.iter().cloned())
                .collect()
        }

        fn webhooks_for(
            gated: &[&AiAutomationRule],
            ai_yes: &std::collections::HashSet<&str>,
            thread_id: i64,
            message_id: i64,
        ) -> Vec<PendingWebhook> {
            gated
                .iter()
                .filter(|r| r.instruction.trim().is_empty() || ai_yes.contains(r.id.as_str()))
                .filter_map(|r| {
                    Some(PendingWebhook {
                        thread_id,
                        message_id,
                        rule_id: r.id.clone(),
                        rule_name: r.name.clone(),
                        url: webhook::rule_target(r)?,
                    })
                })
                .collect()
        }

        if plans.is_empty() && failures > 0 {
            return Err(CoreError::Other(format!(
                "automations: all {failures} decision call(s) failed"
            )));
        }

        let processed = plans.len() as i64;
        let mut touched_accounts = HashSet::new();
        let mut changed = false;
        let mut first_error = None;
        // Messages this pass settled; only these are announced to webhooks,
        // so each new message reaches a webhook once.
        let mut announced = HashSet::new();
        for (tid, mid, actions) in plans {
            let matched = !actions.is_empty();
            let result = self
                .db
                .write(move |conn| {
                    let tx = conn.transaction()?;
                    if only_new {
                        let claimed = tx.execute(
                            "UPDATE messages SET automations_applied = 1
                         WHERE id = ?1 AND thread_id = ?2 AND automations_applied = 0",
                            (mid, tid),
                        )?;
                        if claimed == 0 {
                            return Ok(None);
                        }
                    }
                    let accounts = apply_automation_plan(&tx, tid, mid, &actions)?;
                    tx.commit()?;
                    Ok(Some(accounts))
                })
                .await;
            match result {
                Ok(None) => {}
                Ok(Some(accounts)) => {
                    changed |= matched;
                    touched_accounts.extend(accounts);
                    announced.insert(mid);
                }
                Err(error) => {
                    tracing::warn!("automation failed for thread {tid}: {error}");
                    first_error.get_or_insert(error);
                }
            }
        }
        hooks.retain(|hook| announced.contains(&hook.message_id));
        if !hooks.is_empty() {
            self.send_webhooks(hooks);
        }
        for account in touched_accounts {
            self.nudge(Some(account), || SyncCmd::RunActions).await;
        }
        if changed {
            self.bus.emit(CoreEvent::MailUpdated { thread_ids: vec![] });
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        Ok(processed)
    }

    /// Hand the matched rules' webhooks to a background task, oldest message
    /// first, so neither a body still downloading nor a slow endpoint holds up
    /// routing. Best effort: a delivery that still fails after its retries is
    /// logged (rule id and status only) and dropped.
    fn send_webhooks(&self, hooks: Vec<PendingWebhook>) {
        let core = self.clone();
        self.tasks.spawn(async move {
            let mut tokens: HashMap<String, Option<String>> = HashMap::new();
            for hook in hooks.into_iter().rev() {
                let rule = hook.rule_id.clone();
                if let Err(e) = core.send_webhook(hook, &mut tokens).await {
                    tracing::warn!("webhook for rule {rule} failed: {e}");
                }
            }
        });
    }

    /// POST one message to its rule's webhook. The receiver acts on the text,
    /// so the body gets a moment to download first; if it doesn't arrive the
    /// message is still announced, with a null body. Not if it was deleted or
    /// moved to the Bin or Spam meanwhile.
    async fn send_webhook(
        &self,
        hook: PendingWebhook,
        tokens: &mut HashMap<String, Option<String>>,
    ) -> Result<()> {
        let (thread_id, message_id) = (hook.thread_id, hook.message_id);
        self.await_bodies(vec![message_id], webhook::BODY_WAIT)
            .await;
        let message = self
            .db
            .read(move |conn| {
                if repo::folders::message_in_skipped_folder(conn, message_id)? {
                    return Ok(None);
                }
                webhook::load_message(conn, thread_id, message_id)
            })
            .await?;
        // Deleted, or moved to the Bin or Spam, while it waited: nothing to
        // announce.
        let Some(message) = message else {
            tracing::info!(
                message = message_id,
                "webhook dropped: the message is gone or in the Bin or Spam"
            );
            return Ok(());
        };
        // The token belongs to the origin the rule posts to now. If the user
        // pointed the rule elsewhere while this message waited, it stays home.
        let rules = self
            .db
            .read(|conn| repo::settings::get(conn))
            .await?
            .ai_automation_rules;
        let token = match tokens.get(&hook.rule_id) {
            _ if !webhook::token_goes_to(&rules, &hook.rule_id, &hook.url) => None,
            Some(token) => token.clone(),
            None => {
                let token = self.rule_webhook_token(&hook.rule_id).await;
                tokens.insert(hook.rule_id.clone(), token.clone());
                token
            }
        };
        let delivery = webhook::Delivery {
            url: hook.url,
            token,
            payload: webhook::Payload {
                event: webhook::EVENT,
                rule: webhook::RuleRef {
                    id: hook.rule_id,
                    name: hook.rule_name,
                },
                message,
            },
        };
        webhook::deliver(&delivery).await
    }

    /// Ask once for each listed message body not downloaded yet, and wait at
    /// most `limit` for them all. Messages that are gone are not waited for.
    async fn await_bodies(&self, message_ids: Vec<i64>, limit: std::time::Duration) {
        let deadline = tokio::time::Instant::now() + limit;
        let mut asked: HashSet<i64> = HashSet::new();
        loop {
            let ids = message_ids.clone();
            let pending = self
                .db
                .read(move |conn| {
                    let mut pending = Vec::new();
                    for id in ids {
                        let row = conn
                            .query_row(
                                "SELECT account_id, body_state FROM messages WHERE id = ?1",
                                rusqlite::params![id],
                                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
                            )
                            .optional()?;
                        if let Some((account_id, state)) = row
                            && state != "cached"
                        {
                            pending.push((id, account_id, state == "none"));
                        }
                    }
                    Ok(pending)
                })
                .await;
            let Ok(pending) = pending else {
                return;
            };
            if pending.is_empty() {
                return;
            }
            // Each body is asked for once, and again if its fetch fell back
            // to 'none' (a transient failure); a fetch recorded as failed is
            // the sync worker's to retry, on its own schedule.
            for (id, account_id, idle) in pending {
                if asked.insert(id) || idle {
                    self.request_uncached_body(account_id, id).await;
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
    }

    /// Like [`Self::request_body`], but a body that is downloaded by now is
    /// left alone: marking it as fetching again would let a failed fetch hide
    /// text that is already on disk.
    async fn request_uncached_body(&self, account_id: i64, message_id: i64) {
        let claimed = self
            .db
            .write(move |conn| {
                let changed = conn.execute(
                    "UPDATE messages SET body_state = 'fetching'
                     WHERE id = ?1 AND body_state <> 'cached'",
                    rusqlite::params![message_id],
                )?;
                Ok(changed > 0)
            })
            .await;
        if matches!(claimed, Ok(true)) {
            self.nudge(Some(account_id), || SyncCmd::FetchBody { message_id })
                .await;
        }
    }

    /// The text of each message an AI check that reads the whole email is
    /// asked about (a gated rule with `read_body`), keyed by the id of the
    /// message its facts describe, so headers and body always belong to one
    /// message. Mail already in the inbox uses what is downloaded. For new
    /// mail, missing bodies are requested and their messages returned as
    /// deferred: the pass skips them instead of waiting, until the body lands
    /// or [`CHECK_BODY_WAIT`] has passed; after that they are checked on
    /// their preview, by a pass started for it when the wait is over.
    async fn check_bodies(
        &self,
        jobs: &[(i64, i64, route::RuleSubject, Option<route::ThreadFacts>)],
        gated: &[Vec<&AiAutomationRule>],
        ai: &Deciders,
        only_new: bool,
    ) -> Result<(HashMap<i64, String>, HashSet<i64>)> {
        if !ai.any() {
            return Ok((HashMap::new(), HashSet::new()));
        }
        let wanted: Vec<i64> = jobs
            .iter()
            .zip(gated)
            .filter_map(|((_, _, _, facts), gated)| {
                let reads = gated
                    .iter()
                    .any(|r| r.read_body && !r.instruction.trim().is_empty());
                facts.as_ref().filter(|_| reads).map(|f| f.message_id)
            })
            .collect();
        if wanted.is_empty() {
            return Ok((HashMap::new(), HashSet::new()));
        }
        let (bodies, missing) = self
            .db
            .read(move |conn| {
                let mut bodies = HashMap::new();
                let mut missing = Vec::new();
                for mid in wanted {
                    if let Some(text) = route::check_body(conn, mid)? {
                        bodies.insert(mid, text);
                    } else if let Some(account_id) = conn
                        .query_row(
                            "SELECT account_id FROM messages WHERE id = ?1",
                            rusqlite::params![mid],
                            |r| r.get::<_, i64>(0),
                        )
                        .optional()?
                    {
                        missing.push((mid, account_id));
                    }
                }
                Ok((bodies, missing))
            })
            .await?;
        let mut deferred = HashSet::new();
        if only_new && !missing.is_empty() {
            let ids: Vec<i64> = missing.iter().map(|&(mid, _)| mid).collect();
            let first_seen;
            {
                let mut waits = self
                    .check_body_waits
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                (deferred, first_seen) =
                    defer_missing_bodies(&mut waits, &ids, std::time::Instant::now());
            }
            for (mid, account_id) in missing {
                if first_seen.contains(&mid) {
                    self.request_uncached_body(account_id, mid).await;
                }
            }
            if !first_seen.is_empty() {
                self.run_automations_after(CHECK_BODY_WAIT);
            }
        }
        Ok((bodies, deferred))
    }

    /// Start one more pass over new mail after `wait`. A download that fails
    /// sends no `MailUpdated`, so without this a thread waiting for its body
    /// would stay unautomated until some unrelated mail change came along.
    fn run_automations_after(&self, wait: std::time::Duration) {
        let core = self.clone();
        self.tasks.spawn(async move {
            tokio::time::sleep(wait).await;
            if let Err(e) = core.run_automations(50).await {
                tracing::warn!("automations after the body wait: {e}");
            }
        });
    }

    /// Store (or, when empty, forget) the bearer token a rule's webhook sends
    /// as `Authorization: Bearer <token>`. It lives in the OS keyring like
    /// every other secret, never in the settings blob that holds the rule.
    pub async fn set_rule_webhook_token(&self, rule_id: String, token: String) -> Result<()> {
        if !webhook::valid_token_owner(&rule_id) {
            return Err(CoreError::Other(
                "this rule cannot store a webhook token".into(),
            ));
        }
        let token = token.trim().to_string();
        if token.is_empty() {
            return self
                .credentials()
                .delete_async(0, Slot::WebhookToken(rule_id))
                .await;
        }
        if !webhook::valid_token(&token) {
            return Err(CoreError::Other(
                "a webhook token cannot contain spaces or non-ASCII characters".into(),
            ));
        }
        self.credentials()
            .store_async(0, Slot::WebhookToken(rule_id), token)
            .await
    }

    /// Send one made-up message ([`webhook::sample_message`]) to a webhook from
    /// the rule editor, before the rule is saved, and report what the receiver
    /// answered. `token` is the one typed in the form. Without one, the rule's
    /// saved token goes along only when `use_saved_token` is set and the saved
    /// rule already posts to this URL's origin, so the test cannot carry it to
    /// another host either.
    pub async fn test_rule_webhook(
        &self,
        rule_id: String,
        rule_name: String,
        url: String,
        token: String,
        use_saved_token: bool,
    ) -> Result<WebhookTestResult> {
        let Some(url) = webhook::parse_url(&url) else {
            return Err(CoreError::Other(
                "enter the full webhook URL, starting with https:// (http:// for this computer only)"
                    .into(),
            ));
        };
        let token = token.trim();
        let token = if !token.is_empty() {
            if !webhook::valid_token(token) {
                return Err(CoreError::Other(
                    "a webhook token cannot contain spaces or non-ASCII characters".into(),
                ));
            }
            Some(token.to_string())
        } else if use_saved_token {
            let rules = self
                .db
                .read(|conn| repo::settings::get(conn))
                .await?
                .ai_automation_rules;
            if webhook::token_goes_to(&rules, &rule_id, &url) {
                self.rule_webhook_token(&rule_id).await
            } else {
                None
            }
        } else {
            None
        };
        let delivery = webhook::Delivery {
            url,
            token,
            payload: webhook::Payload {
                event: webhook::TEST_EVENT,
                rule: webhook::RuleRef {
                    id: rule_id,
                    name: rule_name,
                },
                message: webhook::sample_message(),
            },
        };
        Ok(webhook::try_delivery(&delivery).await)
    }

    /// Whether a rule's webhook has a stored bearer token. The token itself
    /// never travels back to the UI.
    pub async fn has_rule_webhook_token(&self, rule_id: String) -> Result<bool> {
        Ok(self.rule_webhook_token(&rule_id).await.is_some())
    }

    /// The bearer token stored for a rule's webhook, if any.
    async fn rule_webhook_token(&self, rule_id: &str) -> Option<String> {
        if !webhook::valid_token_owner(rule_id) {
            return None;
        }
        let slot = Slot::WebhookToken(rule_id.to_string());
        self.credentials().load_async(0, slot).await.ok()
    }

    /// Send one tiny question to every configured decision provider, in chain
    /// order, so Settings can show which are reachable (and how fast).
    pub async fn test_decision_provider(&self) -> Result<Vec<DecisionTestResult>> {
        let settings = self.db.read(|conn| repo::settings::get(conn)).await?;
        let mut out = Vec::new();
        for ep in Self::decision_endpoints(&settings) {
            let Some(cfg) = self.decision_config(&settings, &ep).await else {
                out.push(DecisionTestResult {
                    provider: ep.provider.clone(),
                    model: ep.model.clone(),
                    ok: false,
                    latency_ms: 0,
                    probability: 0.0,
                    error: "missing API key or endpoint".into(),
                });
                continue;
            };
            let started = std::time::Instant::now();
            let result = ai::decisions::decide(
                &cfg,
                "From: billing@example.com\nSubject: Your invoice #1042\n\nAmount due: $40.",
                &[("invoice".into(), route::check_question("It is an invoice"))],
            )
            .await;
            let latency_ms = started.elapsed().as_millis() as i64;
            out.push(match result {
                Ok(answers) => match answers.get("invoice") {
                    Some(ai::decisions::Answer::Predicate { probability }) => DecisionTestResult {
                        provider: cfg.provider,
                        model: cfg.model,
                        ok: true,
                        latency_ms,
                        probability: *probability,
                        error: String::new(),
                    },
                    _ => DecisionTestResult {
                        provider: cfg.provider,
                        model: cfg.model,
                        ok: false,
                        latency_ms,
                        probability: 0.0,
                        error: "no answer for the test question".into(),
                    },
                },
                Err(e) => DecisionTestResult {
                    provider: cfg.provider,
                    model: cfg.model,
                    ok: false,
                    latency_ms,
                    probability: 0.0,
                    error: e.to_string(),
                },
            });
        }
        Ok(out)
    }

    /// Exact unread counts for every split tab and sidebar row in one call.
    pub async fn unread_counts(&self, account_id: Option<i64>) -> Result<UnreadCounts> {
        self.db
            .read(move |conn| {
                let splits = repo::splits::list(conn)?;
                let labels = repo::labels::list(conn)?;
                repo::counts::unread_counts(conn, account_id, &splits, &labels)
            })
            .await
    }

    /// Every conversation each inbox tab holds, read or not (the "all"
    /// tab-count setting).
    pub async fn tab_totals(&self, account_id: Option<i64>) -> Result<TabTotals> {
        self.db
            .read(move |conn| {
                let splits = repo::splits::list(conn)?;
                let labels = repo::labels::list(conn)?;
                repo::counts::tab_totals(conn, account_id, &splits, &labels)
            })
            .await
    }

    /// The newest verification code received in the last `max_age_minutes`.
    pub async fn latest_verification_code(
        &self,
        max_age_minutes: i64,
    ) -> Result<Option<VerificationCode>> {
        let since = now_ms() - max_age_minutes.max(1) * 60_000;
        let recent = self
            .db
            .read(move |conn| repo::messages::recent_received(conn, since, 50))
            .await?;
        Ok(recent.into_iter().find_map(|m| {
            let code = m.verification_code?;
            Some(VerificationCode {
                code,
                message_id: m.id,
                thread_id: m.thread_id,
                sender: m
                    .from
                    .name
                    .filter(|n| !n.trim().is_empty())
                    .unwrap_or(m.from.email),
                subject: m.subject,
                received_at: m.date,
            })
        }))
    }

    /// A spoken briefing over the newest unread Important threads (Siri's
    /// "catch me up"). Falls back to a plain sender/subject rundown when no AI
    /// provider is configured or the call fails.
    pub async fn inbox_brief(&self) -> Result<String> {
        let (total, unread) = self
            .db
            .read(|conn| {
                let tx = conn.transaction()?;
                let sample = repo::threads::unread_important_sample(&tx)?;
                tx.commit()?;
                Ok(sample)
            })
            .await?;
        if total == 0 {
            return Ok("You're all caught up - no unread important email.".into());
        }
        let intro = format!(
            "You have {total} unread important conversation{}.",
            if total == 1 { "" } else { "s" }
        );
        let sender = |t: &ThreadSummary| {
            t.participants
                .first()
                .map(|a| {
                    a.name
                        .clone()
                        .filter(|n| !n.trim().is_empty())
                        .unwrap_or(a.email.clone())
                })
                .unwrap_or_default()
        };
        let lines: String = unread
            .iter()
            .map(|t| format!("- {}: {} - {}\n", sender(t), t.subject, t.snippet))
            .collect();
        if let Ok(cfg) = self.ai_config(Scenario::Summarize).await {
            match ai::chat(&cfg, ai::brief_prompt(&lines)).await {
                Ok(text) if !text.trim().is_empty() => {
                    return Ok(format!("{intro} {}", text.trim()));
                }
                Ok(_) => {}
                Err(e) => tracing::warn!("inbox brief via ai failed: {e}"),
            }
        }
        let rundown: Vec<String> = unread
            .iter()
            .take(3)
            .map(|t| format!("{} about \"{}\"", sender(t), t.subject))
            .collect();
        Ok(format!("{intro} Latest: {}.", rundown.join("; ")))
    }

    /// The verification code in one message, if any (for notifications).
    pub async fn message_verification_code(&self, message_id: i64) -> Result<Option<String>> {
        let detail = self
            .db
            .read(move |conn| repo::messages::detail(conn, message_id))
            .await?;
        Ok(detail.verification_code)
    }

    /// Sender picture as a data URL: a colleague's photo from the Microsoft
    /// 365 directory, else Gravatar, a BIMI brand logo or the site's icon.
    pub async fn sender_avatar(&self, email: &str) -> Option<String> {
        if let Some(photo) = self.org_photo(email).await {
            return Some(photo);
        }
        avatars::resolve(self.db.files(), &self.paths.data_dir, email).await
    }

    /// The directory photo of someone at the same domain as one of the
    /// user's Microsoft accounts. Only that domain is asked: the directory
    /// has the organization's own people, and other senders shouldn't cost a
    /// Graph request each.
    async fn org_photo(&self, email: &str) -> Option<String> {
        let email = email.trim().to_ascii_lowercase();
        let domain = email.rsplit_once('@')?.1.to_string();
        if let Some(hit) = avatars::cached_org_photo(self.db.files(), &self.paths.data_dir, &email)
        {
            return hit;
        }
        let accounts = self.db.read(|conn| repo::accounts::list(conn)).await.ok()?;
        for account in accounts.iter().filter(|a| {
            a.provider == Provider::Microsoft
                && a.auth_kind == AuthKind::Oauth2
                && a.email
                    .rsplit_once('@')
                    .is_some_and(|(_, d)| d.eq_ignore_ascii_case(&domain))
        }) {
            let token = match self.org_photo_token(account.id).await {
                Some(token) => token,
                None => continue,
            };
            return avatars::org_photo(self.db.files(), &self.paths.data_dir, &email, &token).await;
        }
        None
    }

    /// A Graph token that may read the directory's photos, minted without
    /// asking the user; None while that isn't allowed (or just failed).
    async fn org_photo_token(&self, account_id: i64) -> Option<String> {
        let blocked = self
            .org_photo_blocked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&account_id)
            .copied();
        match blocked {
            Some(None) => return None,
            Some(Some(at)) if at.elapsed() < ORG_PHOTO_RETRY => return None,
            _ => {}
        }
        let result = self
            .tokens
            .access_token_for_scope(
                account_id,
                Provider::Microsoft,
                oauth::providers::MS_USER_READ_BASIC_SCOPE,
            )
            .await;
        let mut blocked = self
            .org_photo_blocked
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match result {
            Ok(token) => {
                blocked.remove(&account_id);
                Some(token)
            }
            Err(CoreError::NeedsReauth) => {
                blocked.insert(account_id, None);
                None
            }
            Err(e) => {
                tracing::debug!(account = account_id, "directory photos unavailable: {e}");
                blocked.insert(account_id, Some(std::time::Instant::now()));
                None
            }
        }
    }

    /// Whether colleagues' photos load for a Microsoft account: "on", "off"
    /// (the user can allow it with [`Core::allow_org_photos`]) or
    /// "unavailable" (not a Microsoft 365 sign-in, or it can't be checked now).
    pub async fn org_photos_status(&self, account_id: i64) -> Result<String> {
        let account = self
            .db
            .read(move |conn| repo::accounts::get(conn, account_id))
            .await?
            .ok_or_else(|| CoreError::NotFound("account".into()))?;
        if account.provider != Provider::Microsoft || account.auth_kind != AuthKind::Oauth2 {
            return Ok("unavailable".into());
        }
        self.org_photo_blocked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&account_id);
        Ok(match self.org_photo_token(account_id).await {
            Some(_) => "on",
            None => match self
                .org_photo_blocked
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&account_id)
            {
                Some(None) => "off",
                _ => "unavailable",
            },
        }
        .into())
    }

    /// Ask the user (in the browser) to let comail read colleagues' photos
    /// from their organization's directory.
    pub async fn allow_org_photos(
        &self,
        account_id: i64,
        open_url: impl FnOnce(String) + Send,
    ) -> Result<()> {
        self.graph_token_with_consent(
            account_id,
            oauth::providers::MS_USER_READ_BASIC_SCOPE,
            open_url,
        )
        .await?;
        self.org_photo_blocked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&account_id);
        Ok(())
    }

    pub async fn get_settings(&self) -> Result<Settings> {
        self.db.read(|conn| repo::settings::get(conn)).await
    }

    pub async fn set_settings(&self, settings: Settings) -> Result<()> {
        self.store_settings(settings).await?;
        // Start/stop/move the MCP server if its settings changed.
        if let Err(e) = self.mcp_apply_settings().await {
            tracing::warn!("mcp: apply settings failed: {e}");
        }
        Ok(())
    }

    /// Save settings without re-applying the MCP server. Used by MCP tools
    /// themselves: they can't change MCP settings, and awaiting the server
    /// restart from inside one of its own handlers would make the handler
    /// future recursive (and not provably `Send`).
    pub(crate) async fn store_settings(&self, mut settings: Settings) -> Result<()> {
        // A negative delay would send at once; keep it in the range the UI offers.
        settings.undo_send_seconds = settings.undo_send_seconds.clamp(0, 300);
        self.apply_oauth_settings(&settings);
        let orphaned = self
            .db
            .write(move |conn| {
                // New category guidance invalidates cached sender verdicts.
                let before = repo::settings::get(conn)?;
                if before.ai_category_descriptions != settings.ai_category_descriptions
                    || before.ai_category_prompt != settings.ai_category_prompt
                {
                    route::clear_cache(conn)?;
                }
                repo::settings::set(conn, &settings)?;
                Ok(webhook::orphaned_tokens(
                    &before.ai_automation_rules,
                    &settings.ai_automation_rules,
                ))
            })
            .await?;
        // A deleted rule, or one that no longer posts anywhere, keeps no token.
        if !orphaned.is_empty() {
            let credentials = self.credentials().clone();
            let forget = move || {
                for rule_id in orphaned {
                    if webhook::valid_token_owner(&rule_id)
                        && let Err(e) = credentials.delete(0, Slot::WebhookToken(rule_id))
                    {
                        tracing::warn!("webhooks: forgetting an unused token failed: {e}");
                    }
                }
            };
            if let Err(e) = tokio::task::spawn_blocking(forget).await {
                tracing::warn!("webhooks: forgetting unused tokens failed: {e}");
            }
        }
        Ok(())
    }

    /// Write a settings export file (`kind` "ai" | "all"). With
    /// `include_secrets` the AI keys (and, for "all", the OAuth app secrets)
    /// go in too; a non-empty `password` encrypts the contents. An "all"
    /// file also carries snippets, labels, splits, per-account settings and
    /// `local`, the frontend's own interface preferences.
    pub async fn export_settings(
        &self,
        kind: String,
        include_secrets: bool,
        password: Option<String>,
        path: String,
        local: serde_json::Map<String, serde_json::Value>,
    ) -> Result<()> {
        let kind = settings_transfer::Kind::parse(&kind)?;
        let settings = self.get_settings().await?;
        let extras = if kind == settings_transfer::Kind::All {
            let settings = settings.clone();
            self.db
                .read(move |conn| settings_transfer::collect_extras(conn, &settings, local))
                .await?
        } else {
            settings_transfer::Extras::default()
        };
        let text = settings_transfer::export(
            self.credentials(),
            &settings,
            kind,
            include_secrets,
            password.as_deref(),
            now_ms(),
            extras,
        )
        .await?;
        // The file can hold API keys and OAuth secrets: owner-only on Unix.
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            use std::io::Write;
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = options.open(&path)?;
            // An existing file keeps its old mode on open; tighten it.
            #[cfg(unix)]
            file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
            file.write_all(text.as_bytes())
        })
        .await
        .map_err(|e| CoreError::Other(e.to_string()))??;
        Ok(())
    }

    /// Read a settings file's header (and, if plain or the password opens it,
    /// what it holds) without applying anything.
    pub async fn inspect_settings_file(
        &self,
        path: String,
        password: Option<String>,
    ) -> Result<settings_transfer::FileInfo> {
        tokio::task::spawn_blocking(move || {
            let text = settings_transfer::read_file(std::path::Path::new(&path))?;
            settings_transfer::inspect(&text, password.as_deref())
        })
        .await
        .map_err(|e| CoreError::Other(e.to_string()))?
    }

    /// Apply a settings file over the current settings (only the keys its
    /// kind carries), and store its AI keys when `include_secrets`.
    pub async fn import_settings(
        &self,
        path: String,
        password: Option<String>,
        include_secrets: bool,
    ) -> Result<settings_transfer::ImportSummary> {
        let current = self.get_settings().await?;
        let current_copy = current.clone();
        let settings_transfer::Merged {
            settings: mut merged,
            secrets,
            mut applied,
            kind,
            extras,
            imported_rules,
            tabs_imported,
        } = tokio::task::spawn_blocking(move || {
            let text = settings_transfer::read_file(std::path::Path::new(&path))?;
            settings_transfer::merge(&current, &text, password.as_deref(), include_secrets)
        })
        .await
        .map_err(|e| CoreError::Other(e.to_string()))??;
        let local = extras.local.clone();
        // Snippets, labels and splits go in first: rules and notification
        // tabs in the merged settings are then pointed at their ids here.
        let splits_before = if extras.splits.is_empty() {
            None
        } else {
            Some(self.db.read(|conn| repo::splits::list(conn)).await?)
        };
        let (merged_back, extra) = self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;
                let extra = settings_transfer::apply_extras(
                    &tx,
                    &extras,
                    &mut merged,
                    &imported_rules,
                    tabs_imported,
                )?;
                tx.commit()?;
                Ok((merged, extra))
            })
            .await?;
        let merged = merged_back;
        applied += extra.total();
        if let Some(before) = splits_before
            && extra.splits > 0
        {
            self.apply_rule_change(before, false).await?;
        }
        let forget = settings_transfer::keys_to_forget(&current_copy, &merged, &secrets);
        self.set_settings(merged).await?;
        for slot in forget {
            self.credentials().delete_async(0, slot).await?;
        }
        let secrets_applied = secrets.len();
        for (slot, secret) in secrets {
            self.credentials().store_async(0, slot, secret).await?;
        }
        Ok(settings_transfer::ImportSummary {
            kind: match kind {
                settings_transfer::Kind::Ai => "ai".into(),
                settings_transfer::Kind::All => "all".into(),
            },
            settings_applied: applied,
            secrets_applied,
            local,
        })
    }

    /// Return notifications that are ready for the native host to dispatch.
    /// Eligibility is decided by sync before enqueueing; this API only exposes
    /// durable delivery state to the host process.
    pub async fn due_notifications(&self, limit: i64) -> Result<Vec<NotificationOutboxItem>> {
        let now = now_ms();
        let limit = limit.clamp(1, 100);
        self.db
            .read(move |conn| repo::notifications::list_due(conn, now, limit))
            .await
    }

    /// Whether the notification settings let one due notification through.
    pub async fn notification_decision(
        &self,
        item: &NotificationOutboxItem,
        settings: &Settings,
    ) -> Result<Decision> {
        let (item, settings, now) = (item.clone(), settings.clone(), now_ms());
        self.db
            .read(move |conn| repo::notifications::decide(conn, &item, &settings, now))
            .await
    }

    /// A short, cleaned excerpt of a message's body for its new-mail
    /// notification (opt-in via `notification_body_excerpt`). Never returns
    /// text for mail in a spam folder.
    pub async fn notification_body_excerpt(&self, message_id: i64) -> Result<BodyExcerpt> {
        self.db
            .read(move |conn| repo::notifications::body_excerpt(conn, message_id))
            .await
    }

    /// Defer a pending notification's next dispatch without consuming a delivery
    /// attempt, used while waiting for its thread's tab to resolve.
    pub async fn defer_notification_delivery(&self, id: i64, not_before: i64) -> Result<bool> {
        self.db
            .write(move |conn| repo::notifications::defer(conn, id, not_before))
            .await
    }

    /// Atomically claim one due notification. A false result means another
    /// dispatcher or a state transition won the race.
    pub async fn claim_notification_delivery(&self, id: i64) -> Result<bool> {
        let now = now_ms();
        self.db
            .write(move |conn| repo::notifications::try_claim(conn, id, now))
            .await
    }

    pub async fn mark_notification_delivered(&self, id: i64) -> Result<bool> {
        let now = now_ms();
        self.db
            .write(move |conn| repo::notifications::mark_delivered(conn, id, now))
            .await
    }

    pub async fn suppress_notification_delivery(
        &self,
        id: i64,
        reason: impl Into<String>,
    ) -> Result<bool> {
        let now = now_ms();
        let reason = reason.into();
        self.db
            .write(move |conn| repo::notifications::mark_suppressed(conn, id, now, &reason))
            .await
    }

    /// Return a claimed notification to the pending queue after a bounded
    /// delay. The cap prevents a bad caller from making a row disappear for an
    /// unreasonable amount of time.
    pub async fn retry_notification_delivery(
        &self,
        id: i64,
        delay_ms: i64,
        error: impl Into<String>,
    ) -> Result<bool> {
        const MAX_DELAY_MS: i64 = 24 * 60 * 60 * 1_000;
        let retry_at = now_ms().saturating_add(delay_ms.clamp(0, MAX_DELAY_MS));
        let error = error.into();
        self.db
            .write(move |conn| repo::notifications::retry(conn, id, retry_at, &error))
            .await
    }

    /// Recover rows left in `delivering` by a process crash. Native delivery is
    /// necessarily at-least-once because the OS send and SQLite commit cannot
    /// share a transaction.
    pub async fn recover_notification_deliveries(&self) -> Result<usize> {
        let now = now_ms();
        self.db
            .write(move |conn| repo::notifications::recover_delivering(conn, now))
            .await
    }
}

/// Build a (incoming → the user's reply) example from one of their sent
/// messages: the reply is its body, the incoming side is the message it
/// replied to (the prior message in its thread), or a synthetic prompt if it
/// started the thread. Returns None if the sent body is empty.
fn build_example_pair(
    conn: &rusqlite::Connection,
    sent_id: i64,
) -> Result<Option<(String, String)>> {
    let sent = repo::messages::detail(conn, sent_id)?;
    let reply = sent.text_body.clone().unwrap_or_default();
    if reply.trim().is_empty() {
        return Ok(None);
    }
    let msgs = repo::messages::list_for_thread(conn, sent.thread_id)?;
    let mut incoming: Option<&MessageDetail> = None;
    for m in &msgs {
        if m.id == sent_id {
            break;
        }
        incoming = Some(m);
    }
    let incoming_text = match incoming {
        Some(m) => {
            let body = ai::message_text(m);
            format!("Subject: {}\nFrom: {}\n{}", m.subject, m.from.email, body)
        }
        None => format!("(Compose a new email. Subject: {})", sent.subject),
    };
    Ok(Some((incoming_text, reply)))
}

/// Locate installer-bundled model files. The host (Tauri app) sets
/// `COMAIL_RESOURCE_DIR` to its resource dir so comail-core stays Tauri-free.
fn bundled_model_dir(key: &str) -> Option<std::path::PathBuf> {
    let base = std::env::var_os("COMAIL_RESOURCE_DIR")?;
    let dir = std::path::PathBuf::from(base).join("models").join(key);
    dir.join("model.safetensors").exists().then_some(dir)
}

async fn copy_model_files(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    tokio::fs::create_dir_all(dst).await?;
    for f in embed::MODEL_FILES {
        let source = src.join(f);
        let target = dst.join(f);
        let expected = tokio::fs::metadata(&source).await?.len();
        if tokio::fs::metadata(&target)
            .await
            .is_ok_and(|m| m.is_file() && m.len() == expected)
        {
            continue;
        }
        // Publish a complete file even if the first launch was interrupted.
        let temporary = tempfile::NamedTempFile::new_in(dst)?;
        tokio::fs::copy(source, temporary.path()).await?;
        temporary.persist(target)?;
    }
    Ok(())
}

#[cfg(test)]
mod bundled_model_tests {
    use super::*;

    /// Run against an extracted installer with COMAIL_RESOURCE_DIR pointing at
    /// its resources. This path never falls back to downloading a model.
    #[tokio::test]
    #[ignore = "requires the packaged embedding resources"]
    async fn packaged_model_works_offline() {
        let spec = embed::spec_or_default(embed::DEFAULT_MODEL);
        let source = bundled_model_dir(spec.key).expect("missing bundled model");
        let profile = tempfile::tempdir().unwrap();
        let installed = profile.path().join(spec.key);
        copy_model_files(&source, &installed).await.unwrap();
        // Simulate a previous version exiting during its first-run copy.
        std::fs::write(installed.join("model.safetensors"), b"partial").unwrap();
        copy_model_files(&source, &installed).await.unwrap();

        let model = embed::LocalCandle::load(&installed, spec).unwrap();
        let vector = model.embed_query("train tickets").unwrap();
        assert_eq!(vector.len(), spec.dim);
        let squared_norm: f32 = vector.iter().map(|x| x * x).sum();
        assert!((squared_norm - 1.0).abs() < 0.001);
    }
}

struct AttachmentSource {
    attachment_id: i64,
    message_id: i64,
    part: Option<String>,
    section: Option<String>,
    account_id: i64,
    folder_id: Option<i64>,
    uid: Option<i64>,
    validity: Option<i64>,
    staged_id: Option<i64>,
}

impl AttachmentSource {
    async fn publish(self, db: &db::Db, path: std::path::PathBuf, bytes: &[u8]) -> Result<()> {
        let parent = path
            .parent()
            .ok_or_else(|| CoreError::Other("invalid attachment path".into()))?;
        let partial = tempfile::NamedTempFile::new_in(parent)?.into_temp_path();
        db.files().write(&partial, bytes).await?;
        quarantine::mark(&partial)?;
        db.write(move |conn| {
            let tx = conn.transaction()?;
            // A reset or a move can replace the remote UID while the file is
            // downloading. Only publish if this is still the original part.
            let updated = tx.execute(
                "UPDATE attachments SET file_path = ?1
                 WHERE id = ?2 AND message_id = ?3 AND part_id IS ?4 AND imap_section IS ?5 AND staged_id IS ?6
                   AND EXISTS (SELECT 1 FROM messages m LEFT JOIN folders f ON f.id = m.folder_id
                       WHERE m.id = ?3 AND m.account_id = ?7 AND m.folder_id IS ?8
                         AND m.uid IS ?9 AND f.uidvalidity IS ?10)",
                rusqlite::params![path.to_string_lossy(), self.attachment_id, self.message_id, self.part,
                    self.section, self.staged_id, self.account_id, self.folder_id, self.uid, self.validity],
            )?;
            if updated != 1 {
                return Err(CoreError::NotFound("attachment location changed while downloading".into()));
            }
            partial.persist(path).map_err(|error| error.error)?;
            tx.commit()?;
            Ok(())
        }).await
    }
}

/// Selective downloads made before transfer metadata was applied are stored
/// under the attachment ID in the original cache root. Current downloads use
/// a separate decoded/ root so later reads never reinterpret their bytes.
fn legacy_attachment_plan(
    path: &str,
    section: Option<&str>,
    json: Option<&str>,
) -> Option<mime::PlannedAttachment> {
    if std::path::Path::new(path)
        .parent()?
        .parent()?
        .ends_with("decoded")
    {
        return None;
    }
    mime::MimePlan::cached_attachment(json, section)
}

/// A file extension for a MIME type, used to name an on-disk attachment when
/// the message gave it no filename. Without a recognizable extension the OS
/// can't route "Open in app" to the right handler (e.g. a `text/calendar`
/// invite written as a bare `attachment-3` never reaches the calendar app).
fn ext_for_mime(mime: &str) -> Option<&'static str> {
    Some(
        match mime
            .split(';')
            .next()
            .unwrap_or(mime)
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "text/calendar" => "ics",
            "application/pdf" => "pdf",
            "text/plain" => "txt",
            "text/html" => "html",
            "text/csv" => "csv",
            "application/json" => "json",
            "application/zip" => "zip",
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            "image/webp" => "webp",
            "image/svg+xml" => "svg",
            "message/rfc822" => "eml",
            _ => return None,
        },
    )
}

/// Unicode `Bidi_Control` characters. In a filename they reorder how the name
/// is displayed, e.g. `invoice\u{202E}fdp.app` shows as `invoiceppa.pdf`, so a
/// sender can disguise the real extension.
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// An attachment name as shown to the user (attachment chip, preview title,
/// save-as default). Stripping bidi controls here, not only on the cached
/// file, is what defeats the spoof: the user decides to open a file from the
/// name the UI shows.
pub(crate) fn display_filename(name: &str) -> String {
    name.chars().filter(|&c| !is_bidi_control(c)).collect()
}

/// Names Windows maps to devices, with or without an extension (`CON.pdf`,
/// `com1.txt`). Writing to one talks to the device instead of creating a file.
fn is_windows_device_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    match (stem.get(..3), stem.get(3..)) {
        (Some("COM" | "LPT"), Some(n)) => {
            matches!(
                n,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        }
        _ => false,
    }
}

fn safe_filename(name: &str) -> String {
    // `:` matters beyond portability: on Windows a name like `C:evil.dll` is
    // drive-relative, and `Path::join` replaces the attachment directory with
    // it, writing the file into the process's working directory. The other
    // characters are ones Windows rejects in file names.
    let cleaned: String = name
        .chars()
        .filter(|&c| !is_bidi_control(c))
        .map(|c| {
            if matches!(
                c,
                '/' | '\\' | '\0' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
            ) || c.is_control()
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(['.', ' ']);
    let base = if trimmed.is_empty() {
        "attachment"
    } else {
        trimmed
    };
    let base: String = base.chars().take(200).collect();
    // Truncation can expose a trailing dot or space, which Windows drops.
    let base = base.trim_end_matches(['.', ' ']);
    if is_windows_device_name(base) {
        format!("_{base}")
    } else {
        base.to_string()
    }
}

// Sync puts imported files in attachments, while compose and send only use
// draft_attachments. There is no mapping that would let us substitute one for
// the other or prove a staged file represents the original.
fn ensure_draft_content_available(conn: &rusqlite::Connection, draft_id: i64) -> Result<()> {
    let content = conn
        .query_row(
            "SELECT m.body_state != 'cached' OR (b.text_body IS NULL AND b.html_body IS NULL),
                    EXISTS (SELECT 1 FROM attachments WHERE message_id = m.id)
                      OR (m.has_attachments AND NOT EXISTS (
                          SELECT 1 FROM draft_attachments WHERE draft_id = m.id)),
                    m.to_json, m.cc_json, m.bcc_json,
                    dm.message_id IS NULL AND EXISTS (
                        SELECT 1 FROM message_refs WHERE message_id = m.id)
             FROM messages m
             LEFT JOIN message_bodies b ON b.message_id = m.id
             LEFT JOIN drafts_meta dm ON dm.message_id = m.id
             WHERE m.id = ?1 AND m.is_draft = 1
               AND (m.uid IS NOT NULL OR m.message_id IS NOT NULL OR dm.message_id IS NULL)",
            [draft_id],
            |row| {
                Ok((
                    row.get::<_, bool>(0)?,
                    row.get::<_, bool>(1)?,
                    [
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                    ],
                    row.get::<_, bool>(5)?,
                ))
            },
        )
        .optional()?;
    if let Some((missing_body, missing_files, recipients, missing_reply)) = content
        && (missing_body
            || missing_files
            || missing_reply
            || recipients
                .iter()
                .any(|field| serde_json::from_str::<Vec<Address>>(field).is_err()))
    {
        return Err(CoreError::ActionRejected(
            "This server draft has content Slim Email cannot preserve. Open the original draft in your mail provider to edit it with its body, recipients, and files.".into(),
        ).localized("draft_content_unavailable"));
    }
    Ok(())
}

fn load_draft(conn: &rusqlite::Connection, draft_id: i64) -> Result<SaveDraftArgs> {
    ensure_draft_content_available(conn, draft_id)?;
    let mut draft = conn
        .query_row(
            "SELECT m.account_id, m.to_json, m.cc_json, m.bcc_json, m.subject,
                    COALESCE(b.text_body, ''), b.html_body,
                    COALESCE(dm.mode, 'new'), dm.in_reply_to_message_id,
                    m.is_draft, dm.planned_send_at, COALESCE(dm.planned_done, 0),
                    dm.track_opens
             FROM messages m
             LEFT JOIN message_bodies b ON b.message_id = m.id
             LEFT JOIN drafts_meta dm ON dm.message_id = m.id
             WHERE m.id = ?1",
            rusqlite::params![draft_id],
            |row| {
                let is_draft = row.get::<_, i64>(9)? != 0;
                Ok((
                    SaveDraftArgs {
                        draft_id: Some(draft_id),
                        account_id: row.get(0)?,
                        to: serde_json::from_str(&row.get::<_, String>(1)?).unwrap_or_default(),
                        cc: serde_json::from_str(&row.get::<_, String>(2)?).unwrap_or_default(),
                        bcc: serde_json::from_str(&row.get::<_, String>(3)?).unwrap_or_default(),
                        subject: row.get(4)?,
                        body_text: row.get(5)?,
                        body_html: row.get(6)?,
                        mode: row.get(7)?,
                        in_reply_to_message_id: row.get(8)?,
                        attachments: Vec::new(),
                        planned_send_at: row.get(10)?,
                        planned_done: row.get::<_, i64>(11)? != 0,
                        track_opens: Some(row.get(12)?),
                    },
                    is_draft,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound("draft".into()))?;
    if !draft.1 {
        return Err(CoreError::NotFound("draft".into()));
    }

    let mut stmt = conn.prepare(
        "SELECT file_path, filename
         FROM draft_attachments WHERE draft_id = ?1 ORDER BY id",
    )?;
    draft.0.attachments = stmt
        .query_map(rusqlite::params![draft_id], |row| {
            Ok(crate::models::DraftAttachmentIn {
                file_path: row.get(0)?,
                filename: row.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(draft.0)
}

fn persist_draft(
    tx: &rusqlite::Transaction<'_>,
    mut args: SaveDraftArgs,
    staged: &[DraftAttachmentIn],
) -> Result<(i64, Vec<i64>, Option<i64>)> {
    if let Some(html) = args.body_html.take() {
        args.body_html = Some(open_tracking::OwnImages::load(tx)?.removed(html));
    }
    let drafts_folder = repo::folders::by_role(tx, args.account_id, roles::DRAFTS)?.map(|f| f.id);

    let previous = args.draft_id.map(|id| editable_draft(tx, id)).transpose()?;
    let old_thread = previous.as_ref().and_then(|row| row.thread_id);
    // A reopened cross-account reply may lack the original in its conversation.
    let parent_id = match args.draft_id {
        Some(id) => tx
            .query_row(
                "SELECT in_reply_to_message_id FROM drafts_meta WHERE message_id = ?1",
                [id],
                |row| row.get::<_, Option<i64>>(0),
            )
            .optional()?
            .flatten()
            .or(args.in_reply_to_message_id),
        None => args.in_reply_to_message_id,
    };
    let local_thread = tx
        .query_row(
            "SELECT t.id FROM threads t
         WHERE t.account_id = ?1 AND t.id IN (
             SELECT thread_id FROM messages WHERE id = ?2 AND account_id = ?1
             UNION SELECT ?3
         ) ORDER BY t.id = ?3 DESC LIMIT 1",
            rusqlite::params![args.account_id, parent_id, old_thread],
            |row| row.get(0),
        )
        .optional()?;
    let tid = match local_thread {
        Some(tid) => tid,
        None => repo::threads::create(
            tx,
            args.account_id,
            None,
            &crate::mime::normalize_subject(&args.subject),
        )?,
    };
    let account_email: String = tx.query_row(
        "SELECT email FROM accounts WHERE id = ?1",
        [args.account_id],
        |row| row.get(0),
    )?;

    let track_opens: Option<bool> = match (args.track_opens, args.draft_id) {
        (Some(given), _) => given,
        (None, Some(id)) => tx
            .query_row(
                "SELECT track_opens FROM drafts_meta WHERE message_id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?
            .flatten(),
        (None, None) => None,
    };

    let mut moved_account = None;
    let mut copy_source = None;
    if let Some(row) = previous
        .as_ref()
        .filter(|row| row.account_id != args.account_id)
    {
        if row.uid.is_some() {
            copy_source = Some(row.id);
            let source = row
                .folder_id
                .map(|id| repo::folders::get(tx, id))
                .transpose()?
                .flatten()
                .filter(|folder| folder.account_id == row.account_id)
                .ok_or_else(|| CoreError::NotFound("draft source folder".into()))?;

            // Header sync dedupes by account and Message-ID. Without that
            // header it could reinsert the old UID while a move is pending.
            // Keep the original server draft in place if sync cannot
            // dedupe it or the account lacks a usable Trash folder.
            let trash = repo::folders::by_role(tx, row.account_id, roles::TRASH)?;
            if let Some(trash) = trash.filter(|f| {
                f.id != source.id
                    && row
                        .message_id
                        .as_deref()
                        .is_some_and(|id| !id.trim().is_empty())
            }) {
                let old_thread = row
                    .thread_id
                    .ok_or_else(|| CoreError::NotFound("draft source thread".into()))?;
                enqueue_move(
                    tx,
                    row.account_id,
                    old_thread,
                    row.id,
                    row.folder_id,
                    row.uid,
                    trash.id,
                    "trash",
                )?;
                moved_account = Some(row.account_id);
            }
        } else if repo::actions::has_pending_for_message(tx, row.id)? {
            return Err(CoreError::ActionDeferred(
                "draft has a pending action in the original account".into(),
            ));
        }
    }

    let draft_id = match previous.filter(|_| copy_source.is_none()) {
        Some(row) => {
            tx.execute(
                "UPDATE messages SET subject = ?2, to_json = ?3, cc_json = ?4,
                        bcc_json = ?5, date = ?6, account_id = ?7, folder_id = ?8,
                        thread_id = ?9, from_addr = ?10,
                        from_name = CASE WHEN account_id = ?7 THEN from_name END,
                        uid = CASE WHEN account_id = ?7 AND folder_id IS ?8 THEN uid END
                 WHERE id = ?1",
                rusqlite::params![
                    row.id,
                    args.subject,
                    serde_json::to_string(&args.to)?,
                    serde_json::to_string(&args.cc)?,
                    serde_json::to_string(&args.bcc)?,
                    now_ms(),
                    args.account_id,
                    drafts_folder,
                    tid,
                    account_email,
                ],
            )?;
            row.id
        }
        None => {
            let nm = repo::messages::NewMessage {
                account_id: args.account_id,
                folder_id: drafts_folder.unwrap_or(0),
                uid: None,
                message_id: None,
                gm_msgid: None,
                gm_thrid: None,
                subject: args.subject.clone(),
                from: Some(Address {
                    name: None,
                    email: account_email,
                }),
                to: args.to.clone(),
                cc: args.cc.clone(),
                bcc: args.bcc.clone(),
                date: now_ms(),
                internal_date: None,
                is_read: true,
                is_starred: false,
                is_draft: true,
                is_outgoing: true,
                is_automated: false,
                has_attachments: false,
                size: None,
                snippet: crate::mime::make_snippet(&args.body_text),
                references: Vec::new(),
                list_unsubscribe: None,
                list_unsubscribe_post: None,
                sender_addr: None,
            };
            repo::messages::insert(tx, &nm, tid)?
        }
    };
    if let Some(source_id) = copy_source {
        tx.execute(
            "INSERT INTO message_refs (message_id, ref_message_id)
             SELECT ?1, ref_message_id FROM message_refs WHERE message_id = ?2",
            rusqlite::params![draft_id, source_id],
        )?;
    }
    tx.execute(
        "INSERT INTO drafts_meta (message_id, mode, in_reply_to_message_id, planned_send_at, planned_done, track_opens)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(message_id) DO UPDATE SET in_reply_to_message_id = excluded.in_reply_to_message_id,
                                               planned_send_at = excluded.planned_send_at,
                                               planned_done = excluded.planned_done,
                                               track_opens = excluded.track_opens",
        rusqlite::params![draft_id, args.mode, parent_id, args.planned_send_at, args.planned_done, track_opens],
    )?;

    tx.execute(
        "INSERT INTO message_bodies (message_id, text_body, html_body) VALUES (?1, ?2, ?3)
         ON CONFLICT(message_id) DO UPDATE SET text_body = excluded.text_body,
                                               html_body = excluded.html_body",
        rusqlite::params![draft_id, args.body_text, args.body_html],
    )?;
    tx.execute(
        "UPDATE messages SET body_state = 'cached', snippet = ?2 WHERE id = ?1",
        rusqlite::params![draft_id, crate::mime::make_snippet(&args.body_text)],
    )?;
    // Staged outgoing attachments: replace on every save.
    tx.execute(
        "DELETE FROM draft_attachments WHERE draft_id = ?1",
        rusqlite::params![draft_id],
    )?;
    for att in staged {
        tx.execute(
            "INSERT INTO draft_attachments (draft_id, file_path, filename, id)
             VALUES (?1,?2,?3,?4)",
            rusqlite::params![
                draft_id,
                att.file_path,
                att.filename,
                replication::schema::local_id(tx)?
            ],
        )?;
    }
    tx.execute(
        "UPDATE messages SET has_attachments = ?2 WHERE id = ?1",
        rusqlite::params![draft_id, (!staged.is_empty()) as i64],
    )?;
    let mut thread_ids = vec![tid];
    repo::threads::recompute(tx, tid)?;
    if let Some(old) = old_thread.filter(|old| *old != tid) {
        repo::threads::recompute(tx, old)?;
        thread_ids.push(old);
    }
    Ok((draft_id, thread_ids, moved_account))
}

/// Whether a draft can still be changed: it exists and isn't being sent.
pub fn is_editable_draft(conn: &rusqlite::Connection, id: i64) -> Result<bool> {
    match editable_draft(conn, id) {
        Ok(_) => Ok(true),
        Err(e) if matches!(e.code(), "db" | "io") => Err(e),
        Err(_) => Ok(false),
    }
}

fn editable_draft(conn: &rusqlite::Connection, id: i64) -> Result<repo::messages::MessageRow> {
    let is_draft = conn
        .query_row("SELECT is_draft FROM messages WHERE id = ?1", [id], |row| {
            row.get::<_, bool>(0)
        })
        .optional()?;
    if is_draft != Some(true) {
        return Err(CoreError::NotFound("draft".into()));
    }
    ensure_draft_content_available(conn, id)?;
    let queued: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM pending_actions WHERE message_id = ?1
         AND kind = 'send' AND (state IN ('pending', 'inflight') OR send_phase IS NOT NULL))",
        [id],
        |row| row.get(0),
    )?;
    if queued {
        return Err(
            CoreError::Other("draft already queued".into()).localized("draft_delivery_in_progress")
        );
    }
    repo::messages::get_row(conn, id)?.ok_or_else(|| CoreError::NotFound("draft".into()))
}

/// Copy a composer-picked file into the app-managed draft-attachment staging
/// area and return the staged absolute path. A path already inside the staging
/// root (a reloaded draft round-tripping its own staged path) is returned
/// unchanged. This guarantees dispatch only ever reads files the app itself
/// wrote, closing an arbitrary local-file read/exfiltration path through the
/// `save_draft` IPC command.
async fn stage_draft_attachment(
    staging: &files::Staging,
    src: &str,
    filename: &str,
) -> Result<String> {
    if blob_at(staging, src).is_some() {
        // On a copy the file itself may still be at the server.
        return Ok(src.to_owned());
    }
    tokio::fs::create_dir_all(&staging.dir).await?;
    let root = tokio::fs::canonicalize(&staging.dir).await?;
    if std::path::Path::new(src).starts_with(&staging.dir) {
        staging.files.is_here(src).await;
    }
    let canon_src = tokio::fs::canonicalize(src)
        .await
        .map_err(|e| CoreError::Other(format!("attachment {filename}: {e}")))?;
    if canon_src.starts_with(&root) {
        // Already staged (e.g. re-saving a draft reloaded from the DB).
        return Ok(canon_src.to_string_lossy().into_owned());
    }
    let dst = new_staged_path(&root, filename).await?;
    staging.files.import(&canon_src, &dst).await?;
    Ok(dst.to_string_lossy().into_owned())
}

/// The blob a path names, if it is one of [`Core::blob_path`]'s.
fn blob_at(staging: &files::Staging, path: &str) -> Option<BlobId> {
    let name = std::path::Path::new(path)
        .strip_prefix(staging.dir.join("blobs"))
        .ok()?;
    staging.files.blob_named(name.to_str()?)
}

/// A free place in the staging area, in a folder of its own so the file keeps
/// its name.
async fn new_staged_path(root: &std::path::Path, filename: &str) -> Result<std::path::PathBuf> {
    let sub = root.join(crate::mime::rand_token());
    tokio::fs::create_dir_all(&sub).await?;
    Ok(sub.join(safe_filename(filename)))
}

/// Plain-text body for an outgoing invite email (the ICS carries the real
/// event; this is what non-calendar clients show).
fn invite_body_text(args: &CreateEventArgs) -> String {
    use chrono::TimeZone;
    let fmt = |ms: i64| {
        chrono::Local
            .timestamp_millis_opt(ms)
            .earliest()
            .map(|dt| {
                if args.all_day {
                    dt.format("%a, %b %e, %Y").to_string()
                } else {
                    dt.format("%a, %b %e, %Y at %H:%M").to_string()
                }
            })
            .unwrap_or_default()
    };
    let mut out = format!(
        "You are invited: {}\n\nWhen: {} - {}\n",
        args.summary.trim(),
        fmt(args.starts_at),
        fmt(if args.all_day {
            args.ends_at - 1
        } else {
            args.ends_at
        })
    );
    if let Some(loc) = args.location.as_deref().filter(|l| !l.is_empty()) {
        out.push_str(&format!("Where: {loc}\n"));
    }
    if let Some(url) = args.join_url.as_deref().filter(|u| !u.is_empty()) {
        out.push_str(&format!("Join: {url}\n"));
    }
    if let Some(desc) = args.description.as_deref().filter(|d| !d.is_empty()) {
        out.push_str(&format!("\n{desc}\n"));
    }
    out
}

/// Opens a sign-in or consent page in the browser.
pub type OpenUrl = Box<dyn FnOnce(String) + Send>;

/// How long creating a Teams meeting waits for Outlook's link.
const TEAMS_LINK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MeetingKind {
    Teams,
    Zoom,
}

impl MeetingKind {
    fn parse(name: Option<&str>) -> Result<Option<Self>> {
        match name {
            None | Some("none") => Ok(None),
            Some("teams") => Ok(Some(Self::Teams)),
            Some("zoom") => Ok(Some(Self::Zoom)),
            Some(_) => Err(CoreError::Other("unknown meeting service".into())),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Teams => "teams",
            Self::Zoom => "zoom",
        }
    }
}

fn is_offline(e: &CoreError) -> bool {
    matches!(
        e,
        CoreError::Network(_) | CoreError::Io(_) | CoreError::Tls(_) | CoreError::Offline
    )
}

/// Which mail an automation pass looks at.
enum AutomationScope {
    /// Newly received mail the rules haven't handled yet, up to this many
    /// threads.
    New(i64),
    /// These threads as of their newest incoming message, however old and
    /// whether or not the rules ran on them before.
    Threads(Vec<i64>),
}

/// Whether two URLs share scheme, host and port.
fn same_origin(a: &str, b: &str) -> bool {
    match (url::Url::parse(a.trim()), url::Url::parse(b.trim())) {
        (Ok(a), Ok(b)) => a.origin() == b.origin(),
        _ => false,
    }
}

/// Whether an API key may be sent to `base_url`: over https, or over plain
/// http only to this computer (LM Studio, Ollama). A key sent in plain text
/// across a network can be read by anyone on the path.
fn key_may_travel_to(base_url: &str) -> bool {
    let Ok(url) = url::Url::parse(base_url.trim()) else {
        return false;
    };
    match url.scheme() {
        "https" => true,
        "http" => match url.host() {
            Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        },
        _ => false,
    }
}

/// A webhook a matched rule asked for, before the message facts are loaded.
struct PendingWebhook {
    thread_id: i64,
    message_id: i64,
    rule_id: String,
    rule_name: String,
    url: url::Url,
}

/// Validate a model-selected route against current local rows. The model only
/// receives configured values, but this protects stale/deleted targets too.
fn valid_automation_route(conn: &rusqlite::Connection, target: &str) -> Result<bool> {
    let (table, id) = match target.parse::<models::RouteKey>() {
        Ok(models::RouteKey::Important | models::RouteKey::Other) => return Ok(true),
        Ok(models::RouteKey::Split(id)) => ("split_rules", id),
        Ok(models::RouteKey::Label(id)) => ("labels", id),
        Ok(models::RouteKey::Pending) | Err(_) => return Ok(false),
    };
    let sql = format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE id = ?1)");
    Ok(conn.query_row(&sql, rusqlite::params![id], |row| row.get::<_, i64>(0))? != 0)
}

/// Upper bound for one manual Inbox pass, shared by every account in the request.
const SYNC_NOW_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);

/// Wait for every account's requested sync pass at once. The passes already
/// run concurrently (one actor per account); this waits on them concurrently
/// too, under a single shared deadline, and only reports once every account
/// has settled. A failing or hung account therefore neither hides the others'
/// results nor lets the caller refresh before they finish. Distinct failure
/// messages are joined, so a single-account request keeps its exact error.
async fn await_sync_passes(
    receivers: Vec<tokio::sync::oneshot::Receiver<std::result::Result<(), String>>>,
    limit: std::time::Duration,
    timeout_message: &str,
) -> Result<()> {
    let outcomes = futures::future::join_all(
        receivers
            .into_iter()
            .map(|receiver| tokio::time::timeout(limit, receiver)),
    )
    .await;
    let mut failures: Vec<String> = Vec::new();
    for outcome in outcomes {
        let message = match outcome {
            Err(_) => Some(timeout_message.to_owned()),
            Ok(Err(_)) => Some("sync actor stopped".to_string()),
            Ok(Ok(Err(message))) => Some(message),
            Ok(Ok(Ok(()))) => None,
        };
        if let Some(message) = message
            && !failures.contains(&message)
        {
            failures.push(message);
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(CoreError::Other(failures.join("; ")))
    }
}

#[cfg(test)]
mod sync_now_wait_tests {
    use super::*;
    use std::time::{Duration, Instant};
    use tokio::sync::oneshot;

    type Pass = oneshot::Sender<std::result::Result<(), String>>;

    fn channel() -> (Pass, oneshot::Receiver<std::result::Result<(), String>>) {
        oneshot::channel()
    }

    #[tokio::test]
    async fn waits_for_every_account_before_reporting_the_first_failure() {
        let (fail_tx, fail_rx) = channel();
        let (slow_tx, slow_rx) = channel();
        fail_tx.send(Err("authentication required".into())).unwrap();
        let slow = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            slow_tx.send(Ok(())).unwrap();
        });
        let started = Instant::now();
        let err = await_sync_passes(
            vec![fail_rx, slow_rx],
            Duration::from_secs(5),
            "Inbox sync timed out",
        )
        .await
        .unwrap_err();
        assert!(
            started.elapsed() >= Duration::from_millis(70),
            "returned before the slow account settled"
        );
        assert_eq!(
            err.to_string(),
            CoreError::Other("authentication required".into()).to_string()
        );
        slow.await.unwrap();
    }

    #[tokio::test]
    async fn shares_one_deadline_instead_of_stacking_per_account_timeouts() {
        let (a_tx, a_rx) = channel();
        let (b_tx, b_rx) = channel();
        let first = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            a_tx.send(Ok(())).unwrap();
        });
        let started = Instant::now();
        let err = await_sync_passes(
            vec![a_rx, b_rx],
            Duration::from_millis(300),
            "Inbox sync timed out",
        )
        .await
        .unwrap_err();
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_millis(420),
            "timeouts stacked: {elapsed:?}"
        );
        assert!(err.to_string().contains("Inbox sync timed out"));
        first.await.unwrap();
        drop(b_tx);
    }

    #[tokio::test]
    async fn succeeds_only_when_all_accounts_succeed_and_dedupes_messages() {
        let (a_tx, a_rx) = channel();
        let (b_tx, b_rx) = channel();
        a_tx.send(Ok(())).unwrap();
        b_tx.send(Ok(())).unwrap();
        await_sync_passes(
            vec![a_rx, b_rx],
            Duration::from_secs(1),
            "Inbox sync timed out",
        )
        .await
        .unwrap();

        let (c_tx, c_rx) = channel();
        let (d_tx, d_rx) = channel();
        c_tx.send(Err("offline".into())).unwrap();
        d_tx.send(Err("offline".into())).unwrap();
        let err = await_sync_passes(
            vec![c_rx, d_rx],
            Duration::from_secs(1),
            "Inbox sync timed out",
        )
        .await
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            CoreError::Other("offline".into()).to_string()
        );
    }

    #[tokio::test]
    async fn reports_a_stopped_actor() {
        let (tx, rx) = channel();
        drop(tx);
        let err = await_sync_passes(vec![rx], Duration::from_secs(1), "Inbox sync timed out")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("sync actor stopped"));
    }
}

#[cfg(test)]
mod bulk_undo_tests {
    use super::*;
    use crate::db::testutil;

    /// #244: deleting unread mail with "mark as read when archiving or
    /// deleting" on queues mark_read and trash in one gesture. Undo must put
    /// the mail back, not only mark it unread again.
    #[tokio::test]
    async fn undo_brings_back_mail_deleted_with_mark_read_on() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::start(Paths::for_tests(dir.path())).await.unwrap();
        let (mids, thread_ids) = core
            .db
            .write(|conn| {
                let tx = conn.transaction()?;
                testutil::seed_account(&tx);
                tx.execute_batch(
                    "UPDATE folders SET uidvalidity=42;
                     INSERT INTO folders(id,account_id,imap_name,role,uidvalidity)
                     VALUES (2,1,'Trash','trash',42);",
                )?;
                let mut settings = repo::settings::get(&tx)?;
                settings.archive_marks_read = true;
                repo::settings::set(&tx, &settings)?;
                let seeded: Vec<(i64, i64)> = (0..2)
                    .map(|i| {
                        testutil::seed_message(&tx, "news@list.example", &format!("#{i}"), true)
                    })
                    .collect();
                tx.commit()?;
                Ok((
                    seeded.iter().map(|s| s.1).collect::<Vec<_>>(),
                    seeded.iter().map(|s| s.0).collect::<Vec<_>>(),
                ))
            })
            .await
            .unwrap();

        core.perform_action(PerformActionArgs {
            kind: ActionKind::Trash,
            thread_ids: thread_ids.clone(),
            params: None,
        })
        .await
        .unwrap();
        assert!(core.undo_last().await.unwrap());

        let state = core
            .db
            .read(move |conn| {
                mids.iter()
                    .map(|mid| {
                        Ok(conn.query_row(
                            "SELECT folder_id, is_read FROM messages WHERE id=?1",
                            [mid],
                            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)),
                        )?)
                    })
                    .collect::<Result<Vec<_>>>()
            })
            .await
            .unwrap();
        assert_eq!(
            state,
            vec![(1, false), (1, false)],
            "back in the inbox, unread"
        );
    }

    #[tokio::test]
    async fn one_undo_restores_a_whole_bulk_archive() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::start(Paths::for_tests(dir.path())).await.unwrap();
        let (first_mid, thread_ids) = core
            .db
            .write(|conn| {
                let tx = conn.transaction()?;
                testutil::seed_account(&tx);
                tx.execute_batch(
                    "UPDATE folders SET uidvalidity=42;
                     INSERT INTO folders(id,account_id,imap_name,role,uidvalidity)
                     VALUES (2,1,'Archive','archive',42);",
                )?;
                let seeded: Vec<(i64, i64)> = (0..300)
                    .map(|i| {
                        testutil::seed_message(&tx, "news@list.example", &format!("#{i}"), true)
                    })
                    .collect();
                tx.execute(
                    "UPDATE messages SET list_unsubscribe='<mailto:u@list.example>'",
                    [],
                )?;
                tx.commit()?;
                Ok((seeded[0].1, seeded.iter().map(|s| s.0).collect::<Vec<_>>()))
            })
            .await
            .unwrap();

        core.perform_action(PerformActionArgs {
            kind: ActionKind::Archive,
            thread_ids: thread_ids.clone(),
            params: None,
        })
        .await
        .unwrap();
        assert!(
            core.sender_inbox_threads(first_mid)
                .await
                .unwrap()
                .is_empty()
        );
        let stamps: (i64, i64) = core
            .db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(DISTINCT created_at), COUNT(*) FROM pending_actions WHERE kind='archive'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(stamps, (1, 300), "one gesture, one timestamp");

        assert!(core.undo_last().await.unwrap());
        let mut restored = core.sender_inbox_threads(first_mid).await.unwrap();
        restored.sort();
        assert_eq!(restored, thread_ids);
    }
}

#[cfg(test)]
mod no_archive_folder_tests {
    use super::*;
    use crate::db::testutil;

    fn archive(thread_id: i64) -> PerformActionArgs {
        PerformActionArgs {
            kind: ActionKind::Archive,
            thread_ids: vec![thread_id],
            params: None,
        }
    }

    #[tokio::test]
    async fn archiving_with_nowhere_to_archive_to_names_the_cause() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::start(Paths::for_tests(dir.path())).await.unwrap();
        // A 163.com-style account: an Inbox and a Trash, no Archive or All Mail.
        let thread_id = core
            .db
            .write(|conn| {
                let tx = conn.transaction()?;
                testutil::seed_account(&tx);
                tx.execute(
                    "INSERT INTO folders(id,account_id,imap_name,role) VALUES (2,1,'Trash','trash')",
                    [],
                )?;
                let (thread_id, _) =
                    testutil::seed_message(&tx, "12306@rails.com.cn", "Payment notice", false);
                tx.commit()?;
                Ok(thread_id)
            })
            .await
            .unwrap();

        let error = core.perform_action(archive(thread_id)).await.unwrap_err();
        assert_eq!(error.code(), "not_found");
        assert_eq!(error.message_key(), Some("no_archive_folder"));
        let queued: i64 = core
            .db
            .read(|conn| {
                Ok(conn.query_row("SELECT COUNT(*) FROM pending_actions", [], |r| r.get(0))?)
            })
            .await
            .unwrap();
        assert_eq!(queued, 0, "nothing changes when archiving fails");

        // Once the account has an Archive folder, asking for one does nothing
        // (no server is needed) and archiving goes ahead.
        core.db
            .write(|conn| {
                conn.execute(
                    "INSERT INTO folders(id,account_id,imap_name,role) VALUES (3,1,'&X1JoYw-','archive')",
                    [],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        core.create_archive_folder(1, "zh".into()).await.unwrap();
        core.perform_action(archive(thread_id)).await.unwrap();
    }
}

#[cfg(test)]
mod trash_regression_tests {
    use super::*;
    use crate::db::testutil;

    /// #188: a follow-up that came due puts a sent-only thread in the inbox
    /// (and its Important tab) until it's archived.
    #[test]
    fn a_due_follow_up_shows_in_the_inbox_until_archived() {
        use crate::db::repo::threads::{ListArgs, TabFilter};
        use crate::models::View;
        let mut c = testutil::conn();
        testutil::seed_account(&c);
        c.execute(
            "INSERT INTO folders(id,account_id,imap_name,role) VALUES (2,1,'Archive','archive')",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO folders(id,account_id,imap_name,role) VALUES (3,1,'Sent','sent')",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO threads (account_id, subject_norm, last_message_at) VALUES (1,'q',1000)",
            [],
        )
        .unwrap();
        let tid = c.last_insert_rowid();
        c.execute(
            "INSERT INTO messages (thread_id, account_id, folder_id, uid, message_id, subject,
             from_addr, date, is_read, is_automated, is_draft, is_outgoing)
             VALUES (?1, 1, 3, 7, 'q@test.dev', 'q', 'me@test.dev', 1000, 1, 0, 0, 1)",
            [tid],
        )
        .unwrap();
        let mid = c.last_insert_rowid();
        repo::threads::recompute(&c, tid).unwrap();
        let inbox = |c: &rusqlite::Connection, tab: Option<TabFilter>| {
            repo::threads::list(
                c,
                &ListArgs {
                    view: View::Inbox,
                    folder_id: None,
                    tab,
                    account_id: None,
                    cursor: None,
                    limit: 50,
                },
            )
            .unwrap()
            .threads
        };
        repo::follow_ups::set(&c, mid, 5_000).unwrap();
        assert!(inbox(&c, None).is_empty());
        // Send & Done archives right after sending: the reminder waits on.
        apply_thread_action(&mut c, tid, ActionKind::Archive, None).unwrap();
        assert_eq!(
            repo::follow_ups::for_thread(&c, tid).unwrap(),
            Some((5_000, false))
        );
        assert_eq!(repo::follow_ups::fire_due(&c, 5_000).unwrap(), vec![tid]);
        let shown = inbox(&c, None);
        assert_eq!(shown.len(), 1);
        assert!(shown[0].follow_up_due);
        assert_eq!(inbox(&c, Some(TabFilter::Important)).len(), 1);
        apply_thread_action(&mut c, tid, ActionKind::Archive, None).unwrap();
        assert!(inbox(&c, None).is_empty());
        assert_eq!(repo::follow_ups::for_thread(&c, tid).unwrap(), None);
    }

    /// #172: with "mark as read when archiving" on, archiving unread mail
    /// marks it read first; off (the default) leaves it unread.
    #[test]
    fn archive_marks_read_only_when_the_setting_is_on() {
        for on in [false, true] {
            let mut c = testutil::conn();
            testutil::seed_account(&c);
            c.execute("INSERT INTO folders(id,account_id,imap_name,role) VALUES (2,1,'Archive','archive')", [])
                .unwrap();
            let mut settings = repo::settings::get(&c).unwrap();
            settings.archive_marks_read = on;
            repo::settings::set(&c, &settings).unwrap();
            let (tid, mid) = testutil::seed_message(&c, "sender@test.dev", "unread", false);
            repo::threads::recompute(&c, tid).unwrap();
            let actions = apply_thread_action(&mut c, tid, ActionKind::Archive, None).unwrap();
            let read: bool = c
                .query_row("SELECT is_read FROM messages WHERE id=?1", [mid], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(read, on);
            assert_eq!(actions.len(), if on { 2 } else { 1 });
        }
    }

    /// #180: Send + Archive archives the thread while the reply is still
    /// queued to send. Only the received mail may move; the queued draft is
    /// headed for Sent, and a move queued for it failed once it was sent.
    #[test]
    fn archive_leaves_a_draft_that_is_queued_to_send() {
        let mut c = testutil::conn();
        testutil::seed_account(&c);
        c.execute_batch(
            "INSERT INTO folders(id,account_id,imap_name,role) VALUES
            (2,1,'Archive','archive'),(3,1,'Drafts','drafts');",
        )
        .unwrap();
        let (tid, received) = testutil::seed_message(&c, "sender@test.dev", "reply", false);
        c.execute(
            "INSERT INTO messages (thread_id, account_id, folder_id, uid, subject, from_addr,
             date, is_read, is_automated, is_draft, is_outgoing)
             VALUES (?1, 1, 3, NULL, 'Re: reply', 'me@test.dev', 2000, 1, 0, 1, 1)",
            [tid],
        )
        .unwrap();
        let draft = c.last_insert_rowid();
        c.execute(
            "INSERT INTO pending_actions (account_id, kind, message_id, thread_id, not_before, created_at)
             VALUES (1, 'send', ?1, ?2, 99999999999999, 0)",
            rusqlite::params![draft, tid],
        )
        .unwrap();
        repo::threads::recompute(&c, tid).unwrap();

        let actions = apply_thread_action(&mut c, tid, ActionKind::Archive, None).unwrap();
        assert_eq!(actions.len(), 1, "only the received message moves");
        let folder_of = |id: i64| -> i64 {
            c.query_row("SELECT folder_id FROM messages WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .unwrap()
        };
        assert_eq!(folder_of(received), 2);
        assert_eq!(
            folder_of(draft),
            3,
            "the queued draft stays put for the send"
        );
    }

    /// #219: deleting a scheduled email cancels the send and bins the
    /// draft. A reply in its Undo Send window keeps going.
    #[test]
    fn trash_cancels_a_scheduled_send_but_not_an_undo_window_one() {
        for (not_before, scheduled) in [(now_ms() + 3_600_000, true), (now_ms() + 10_000, false)] {
            let mut c = testutil::conn();
            testutil::seed_account(&c);
            c.execute_batch(
                "INSERT INTO folders(id,account_id,imap_name,role) VALUES
                (2,1,'Trash','trash'),(3,1,'Drafts','drafts');",
            )
            .unwrap();
            c.execute(
                "INSERT INTO threads (account_id, subject_norm, last_message_at) VALUES (1,'later',1000)",
                [],
            )
            .unwrap();
            let tid = c.last_insert_rowid();
            c.execute(
                "INSERT INTO messages (thread_id, account_id, folder_id, uid, subject, from_addr,
                 date, is_read, is_automated, is_draft, is_outgoing)
                 VALUES (?1, 1, 3, 5, 'later', 'me@test.dev', 1000, 1, 0, 1, 1)",
                [tid],
            )
            .unwrap();
            let draft = c.last_insert_rowid();
            c.execute(
                "INSERT INTO pending_actions (account_id, kind, message_id, thread_id, not_before, created_at)
                 VALUES (1, 'send', ?1, ?2, ?3, 0)",
                rusqlite::params![draft, tid, not_before],
            )
            .unwrap();
            let send = c.last_insert_rowid();
            repo::threads::recompute(&c, tid).unwrap();

            apply_thread_action(&mut c, tid, ActionKind::Trash, None).unwrap();
            let state: String = c
                .query_row(
                    "SELECT state FROM pending_actions WHERE id=?1",
                    [send],
                    |r| r.get(0),
                )
                .unwrap();
            let folder: i64 = c
                .query_row("SELECT folder_id FROM messages WHERE id=?1", [draft], |r| {
                    r.get(0)
                })
                .unwrap();
            if scheduled {
                assert_eq!(state, "cancelled");
                assert_eq!(folder, 2, "the draft goes to the Bin");
            } else {
                assert_eq!(state, "pending", "a reply about to go keeps going");
                assert_eq!(folder, 3);
            }
        }
    }

    #[test]
    fn set_aside_leaves_the_inbox_for_its_own_view_until_moved_back() {
        let mut c = testutil::conn();
        testutil::seed_account(&c);
        let (tid, _) = testutil::seed_message(&c, "sender@test.dev", "voucher", false);
        let ids = |c: &rusqlite::Connection, view| {
            repo::threads::list(
                c,
                &repo::threads::ListArgs {
                    view,
                    tab: None,
                    account_id: Some(1),
                    folder_id: None,
                    cursor: None,
                    limit: 50,
                },
            )
            .unwrap()
            .threads
            .iter()
            .map(|t| t.id)
            .collect::<Vec<_>>()
        };
        let params = ActionParams {
            wake_at: Some(repo::snoozes::ASIDE_AT),
            target_folder_id: None,
            label_id: None,
        };
        apply_thread_action(&mut c, tid, ActionKind::Snooze, Some(&params)).unwrap();
        assert_eq!(ids(&c, View::Aside), vec![tid]);
        assert!(ids(&c, View::Inbox).is_empty());
        assert!(ids(&c, View::Snoozed).is_empty(), "set aside isn't snoozed");
        let counts = repo::counts::unread_counts(&c, Some(1), &[], &[]).unwrap();
        assert_eq!(counts.views["aside"], 1);
        assert_eq!(counts.views["snoozed"], 0);

        apply_thread_action(&mut c, tid, ActionKind::Unarchive, None).unwrap();
        assert!(ids(&c, View::Aside).is_empty());
        assert_eq!(ids(&c, View::Inbox), vec![tid]);
    }

    #[test]
    fn outbox_lists_mail_waiting_to_go_out() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        c.execute_batch(
            "INSERT INTO folders(id,account_id,imap_name,role) VALUES (3,1,'Drafts','drafts');",
        )
        .unwrap();
        c.execute(
            "INSERT INTO threads (account_id, subject_norm, last_message_at) VALUES (1,'later',1000)",
            [],
        )
        .unwrap();
        let tid = c.last_insert_rowid();
        c.execute(
            "INSERT INTO messages (thread_id, account_id, folder_id, uid, subject, from_addr,
             date, is_read, is_automated, is_draft, is_outgoing)
             VALUES (?1, 1, 3, 5, 'later', 'me@test.dev', 1000, 1, 0, 1, 1)",
            [tid],
        )
        .unwrap();
        let draft = c.last_insert_rowid();
        repo::threads::recompute(&c, tid).unwrap();
        let outbox = |c: &rusqlite::Connection| {
            let page = repo::threads::list(
                c,
                &repo::threads::ListArgs {
                    view: View::Outbox,
                    tab: None,
                    account_id: Some(1),
                    folder_id: None,
                    cursor: None,
                    limit: 50,
                },
            )
            .unwrap();
            let count = repo::counts::unread_counts(c, Some(1), &[], &[])
                .unwrap()
                .views["outbox"];
            (page.threads.len(), count)
        };
        assert_eq!(outbox(&c), (0, 0), "a plain draft isn't waiting to go out");
        c.execute(
            "INSERT INTO pending_actions (account_id, kind, message_id, thread_id, not_before, created_at)
             VALUES (1, 'send', ?1, ?2, ?3, 0)",
            rusqlite::params![draft, tid, now_ms() + 3_600_000],
        )
        .unwrap();
        assert_eq!(outbox(&c), (1, 1));
        c.execute("UPDATE pending_actions SET state='cancelled'", [])
            .unwrap();
        assert_eq!(outbox(&c), (0, 0));
    }

    #[test]
    fn move_to_inbox_brings_mail_back_from_trash_spam_and_custom_folders() {
        // #243: Move to Inbox from the Trash did nothing.
        let mut c = testutil::conn();
        testutil::seed_account(&c);
        c.execute_batch(
            "INSERT INTO folders(id,account_id,imap_name,role) VALUES
            (2,1,'Trash','trash'),(3,1,'Spam','spam'),(4,1,'Custom',NULL),(5,1,'Sent','sent');",
        )
        .unwrap();
        for from in [2, 3, 4] {
            let (tid, mid) = testutil::seed_message(&c, "sender@test.dev", "back", false);
            c.execute("UPDATE messages SET folder_id=?1 WHERE id=?2", [from, mid])
                .unwrap();
            repo::threads::recompute(&c, tid).unwrap();
            let actions = apply_thread_action(&mut c, tid, ActionKind::Unarchive, None).unwrap();
            assert_eq!(actions.len(), 1, "from folder {from}");
            let folder: i64 = c
                .query_row("SELECT folder_id FROM messages WHERE id=?1", [mid], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(folder, 1, "from folder {from}");
        }
        // Sent mail in the thread stays in Sent.
        let (tid, mid) = testutil::seed_message(&c, "me@test.dev", "mine", false);
        c.execute("UPDATE messages SET folder_id=5 WHERE id=?1", [mid])
            .unwrap();
        repo::threads::recompute(&c, tid).unwrap();
        assert!(
            apply_thread_action(&mut c, tid, ActionKind::Unarchive, None)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn trash_moves_custom_folder_mail_and_hides_it_from_normal_views() {
        let mut c = testutil::conn();
        testutil::seed_account(&c);
        c.execute_batch(
            "INSERT INTO folders(id,account_id,imap_name,role) VALUES
            (2,1,'Trash','trash'),(3,1,'Spam','spam'),(4,1,'Custom',NULL);",
        )
        .unwrap();
        let (tid, mid) = testutil::seed_message(&c, "sender@test.dev", "trash test", false);
        c.execute(
            "UPDATE messages SET folder_id=4, is_starred=1 WHERE id=?1",
            [mid],
        )
        .unwrap();
        repo::threads::recompute(&c, tid).unwrap();
        let actions = apply_thread_action(&mut c, tid, ActionKind::Trash, None).unwrap();
        assert_eq!(actions.len(), 1, "role-less folders must enqueue a move");
        let folder: i64 = c
            .query_row("SELECT folder_id FROM messages WHERE id=?1", [mid], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(folder, 2);
        for view in [
            View::All,
            View::Starred,
            View::Inbox,
            View::Snoozed,
            View::Sent,
            View::Drafts,
            View::Outbox,
            View::Aside,
            View::Done,
            View::Spam,
            View::Trash,
        ] {
            let is_trash = matches!(view, View::Trash);
            let page = repo::threads::list(
                &c,
                &repo::threads::ListArgs {
                    view,
                    tab: None,
                    account_id: Some(1),
                    folder_id: None,
                    cursor: None,
                    limit: 50,
                },
            )
            .unwrap();
            assert_eq!(page.threads.len(), usize::from(is_trash));
        }
        assert!(
            apply_thread_action(&mut c, tid, ActionKind::Trash, None)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn trashing_a_draft_saved_only_here_deletes_it_without_a_remote_move() {
        let mut c = testutil::conn();
        testutil::seed_account(&c);
        c.execute_batch(
            "INSERT INTO folders(id,account_id,imap_name,role) VALUES
            (2,1,'Trash','trash'),(3,1,'Drafts','drafts'),(4,1,'Archive','archive');",
        )
        .unwrap();
        let (tid, mid) = testutil::seed_message(&c, "me@test.dev", "local draft", false);
        c.execute(
            "UPDATE messages SET folder_id=3, uid=NULL, message_id=NULL, is_draft=1, is_outgoing=1
             WHERE id=?1",
            [mid],
        )
        .unwrap();
        repo::threads::recompute(&c, tid).unwrap();

        // Archiving has no server copy to file: nothing is queued, it is refiled here.
        assert!(
            apply_thread_action(&mut c, tid, ActionKind::Archive, None)
                .unwrap()
                .is_empty()
        );
        let folder: i64 = c
            .query_row("SELECT folder_id FROM messages WHERE id=?1", [mid], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(folder, 4);

        assert!(
            apply_thread_action(&mut c, tid, ActionKind::Trash, None)
                .unwrap()
                .is_empty()
        );
        let left: i64 = c
            .query_row("SELECT count(*) FROM messages WHERE id=?1", [mid], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(left, 0);
        let queued: i64 = c
            .query_row("SELECT count(*) FROM pending_actions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(queued, 0);
    }

    #[test]
    fn trashing_a_server_draft_still_moves_it() {
        let mut c = testutil::conn();
        testutil::seed_account(&c);
        c.execute_batch(
            "INSERT INTO folders(id,account_id,imap_name,role) VALUES
            (2,1,'Trash','trash'),(3,1,'Drafts','drafts');",
        )
        .unwrap();
        let (tid, mid) = testutil::seed_message(&c, "me@test.dev", "server draft", false);
        c.execute(
            "UPDATE messages SET folder_id=3, uid=7, message_id='d@test.invalid', is_draft=1
             WHERE id=?1",
            [mid],
        )
        .unwrap();
        repo::threads::recompute(&c, tid).unwrap();
        assert_eq!(
            apply_thread_action(&mut c, tid, ActionKind::Trash, None)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn move_and_undo_capture_remote_identity_before_optimistic_changes() {
        let mut c = testutil::conn();
        testutil::seed_account(&c);
        c.execute_batch(
            "UPDATE folders SET uidvalidity=41 WHERE id=1;
            INSERT INTO folders(id,account_id,imap_name,role,uidvalidity)
            VALUES (2,1,'Trash','trash',42);",
        )
        .unwrap();
        let (tid, mid) = testutil::seed_message(&c, "sender@test.dev", "identity", false);
        c.execute(
            "UPDATE messages SET uid=11,message_id='move@test.invalid' WHERE id=?1",
            [mid],
        )
        .unwrap();
        let ids = apply_thread_action(&mut c, tid, ActionKind::Trash, None).unwrap();
        let action = repo::actions::get(&c, ids[0].0).unwrap().unwrap();
        assert_eq!(action.payload["srcUid"], 11);
        assert_eq!(action.payload["srcUidValidity"], 41);
        assert_eq!(action.payload["srcMessageId"], "move@test.invalid");
        assert_eq!(repo::messages::get_row(&c, mid).unwrap().unwrap().uid, None);
        c.execute(
            "UPDATE pending_actions SET state='done' WHERE id=?1",
            [action.id],
        )
        .unwrap();
        revert_action(&mut c, &action).unwrap();
        let inverse_id = c
            .query_row("SELECT MAX(id) FROM pending_actions", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap();
        let inverse = repo::actions::get(&c, inverse_id).unwrap().unwrap();
        assert_eq!(inverse.payload["srcFolderId"], 2);
        assert!(inverse.payload["srcUid"].is_null());
        assert_eq!(inverse.payload["srcUidValidity"], 42);
        assert_eq!(inverse.payload["srcMessageId"], "move@test.invalid");
        assert_eq!(inverse.payload["targetFolderId"], 1);
    }

    #[test]
    fn spam_moves_custom_folder_mail_too() {
        let mut c = testutil::conn();
        testutil::seed_account(&c);
        c.execute_batch(
            "INSERT INTO folders(id,account_id,imap_name,role) VALUES
            (2,1,'Spam','spam'),(3,1,'Custom',NULL);",
        )
        .unwrap();
        let (tid, mid) = testutil::seed_message(&c, "sender@test.dev", "spam test", false);
        c.execute("UPDATE messages SET folder_id=3 WHERE id=?1", [mid])
            .unwrap();
        assert_eq!(
            apply_thread_action(&mut c, tid, ActionKind::Spam, None)
                .unwrap()
                .len(),
            1
        );
        let folder: i64 = c
            .query_row("SELECT folder_id FROM messages WHERE id=?1", [mid], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(folder, 2);
    }
}

/// How long a failed directory-photo token waits before it is tried again.
const ORG_PHOTO_RETRY: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// Which of the new messages still missing a body sit out this pass, and which
/// of them are missing for the first time (their bodies get requested). A
/// message stays on record for as long as it keeps turning up without its
/// body, so a pass that comes long after [`CHECK_BODY_WAIT`] checks it on its
/// preview instead of starting the wait again.
fn defer_missing_bodies(
    waits: &mut HashMap<i64, std::time::Instant>,
    missing: &[i64],
    now: std::time::Instant,
) -> (HashSet<i64>, HashSet<i64>) {
    waits.retain(|mid, since| {
        missing.contains(mid) || now.duration_since(*since) < CHECK_BODY_WAIT * 4
    });
    let mut deferred = HashSet::new();
    let mut first_seen = HashSet::new();
    for &mid in missing {
        let since = *waits.entry(mid).or_insert_with(|| {
            first_seen.insert(mid);
            now
        });
        if now.duration_since(since) < CHECK_BODY_WAIT {
            deferred.insert(mid);
        }
    }
    (deferred, first_seen)
}

#[cfg(test)]
mod check_body_wait_tests {
    use super::*;

    #[test]
    fn a_late_pass_checks_the_preview_instead_of_waiting_again() {
        let mut waits = HashMap::new();
        let start = std::time::Instant::now();

        let (deferred, first_seen) = defer_missing_bodies(&mut waits, &[7], start);
        assert!(deferred.contains(&7) && first_seen.contains(&7));

        // Inside the wait: still skipped, and not asked for a second time.
        let (deferred, first_seen) =
            defer_missing_bodies(&mut waits, &[7], start + CHECK_BODY_WAIT / 2);
        assert!(deferred.contains(&7) && first_seen.is_empty());

        // The next pass comes ten minutes later, on a quiet mailbox.
        let (deferred, first_seen) =
            defer_missing_bodies(&mut waits, &[7], start + CHECK_BODY_WAIT * 10);
        assert!(deferred.is_empty() && first_seen.is_empty());

        // Once the message is settled it stops turning up and is forgotten.
        defer_missing_bodies(&mut waits, &[], start + CHECK_BODY_WAIT * 20);
        assert!(waits.is_empty());
    }
}

/// Routing, annotations, mailbox changes, remote queue entries and the processed
/// marker must share a commit. Retrying a failed plan replays it from the start.
fn apply_automation_plan(
    tx: &rusqlite::Transaction<'_>,
    tid: i64,
    mid: i64,
    actions: &[AiAutomationAction],
) -> Result<Vec<i64>> {
    let mut prefixes = Vec::new();
    let mut notes = Vec::new();
    for action in actions {
        match action.kind.as_str() {
            "route_to"
                if valid_automation_route(tx, &action.value)?
                    && route::tab_override(tx, tid)?.is_none() =>
            {
                route::apply_tab(tx, tid, Some(&action.value))?;
            }
            "subject_prefix" if !action.value.trim().is_empty() => {
                prefixes.push(action.value.as_str())
            }
            "body_note" if !action.value.trim().is_empty() => notes.push(action.value.trim()),
            _ => {}
        }
    }
    if !prefixes.is_empty() || !notes.is_empty() {
        tx.execute(
            "UPDATE messages SET local_subject_prefix = ?2, local_body_note = ?3 WHERE id = ?1",
            rusqlite::params![mid, prefixes.concat(), notes.join("\n\n")],
        )?;
    }
    let mut accounts = Vec::new();
    for action in actions {
        let mut params = None;
        let kind = match action.kind.as_str() {
            "mark_read" => ActionKind::MarkRead,
            "star" => ActionKind::Star,
            "archive" => ActionKind::Archive,
            "trash" => ActionKind::Trash,
            "add_label" | "remove_label" => {
                let Ok(label_id) = action.value.parse() else {
                    continue;
                };
                params = Some(ActionParams {
                    wake_at: None,
                    target_folder_id: None,
                    label_id: Some(label_id),
                });
                if action.kind == "add_label" {
                    ActionKind::AddLabel
                } else {
                    ActionKind::RemoveLabel
                }
            }
            _ => continue,
        };
        accounts.extend(
            apply_thread_action_tx(tx, tid, kind, params.as_ref())?
                .into_iter()
                .map(|(_, account)| account),
        );
    }
    if actions.iter().any(|a| a.kind == "add_label") {
        route::reapply_splits_only(tx, &repo::splits::list(tx)?, tid)?;
    }
    tx.execute(
        "UPDATE messages SET automations_applied = 1
         WHERE thread_id = ?1 AND id <= ?2 AND automations_applied = 0",
        (tid, mid),
    )?;
    Ok(accounts)
}

fn action_identity_payload(
    conn: &rusqlite::Connection,
    message_id: i64,
) -> Result<serde_json::Value> {
    let row = repo::messages::get_row(conn, message_id)?
        .ok_or_else(|| CoreError::NotFound("message for action".into()))?;
    let validity = row
        .folder_id
        .map(|id| repo::folders::get(conn, id))
        .transpose()?
        .flatten()
        .and_then(|folder| folder.uidvalidity);
    Ok(serde_json::json!({ "folderId": row.folder_id, "uid": row.uid, "uidValidity": validity }))
}

/// Resolve one concrete destination in each selected account before enqueueing the batch.
fn resolve_move_targets(
    conn: &rusqlite::Connection,
    args: &PerformActionArgs,
) -> Result<HashMap<i64, i64>> {
    let id = args
        .params
        .as_ref()
        .and_then(|p| p.target_folder_id)
        .ok_or_else(|| {
            CoreError::ActionRejected("Choose a destination folder".into())
                .localized("move_destination_unavailable")
        })?;
    let folders = repo::folders::list(conn, None)?;
    let chosen = folders.iter().find(|f| f.id == id).ok_or_else(|| {
        CoreError::NotFound("destination folder".into()).localized("move_destination_unavailable")
    })?;
    let mut accounts = HashMap::new();
    let mut stmt = conn.prepare("SELECT account_id FROM threads WHERE id=?1")?;
    for thread in &args.thread_ids {
        accounts.insert(*thread, stmt.query_row([thread], |r| r.get::<_, i64>(0))?);
    }
    if !accounts.values().any(|a| *a == chosen.account_id) {
        return Err(
            CoreError::ActionRejected("Destination belongs to another account".into())
                .localized("move_destination_unavailable"),
        );
    }
    accounts
        .into_iter()
        .map(|(thread, account)| {
            if account == chosen.account_id {
                return Ok((thread, id));
            }
            let mut matches = folders.iter().filter(|f| {
                f.account_id == account
                    && f.role == chosen.role
                    && (chosen.role.is_some()
                        || (f.imap_name == chosen.imap_name && f.delimiter == chosen.delimiter))
            });
            let dest = matches
                .next()
                .filter(|_| matches.next().is_none())
                .ok_or_else(|| {
                    CoreError::ActionRejected(
                        "Choose a folder available in every selected account".into(),
                    )
                    .localized("move_destination_unavailable")
                })?;
            Ok((thread, dest.id))
        })
        .collect()
}

fn move_identity_payload(
    conn: &rusqlite::Connection,
    message_id: i64,
    source_folder: Option<i64>,
    source_uid: Option<i64>,
    target_folder: i64,
) -> Result<serde_json::Value> {
    let message = repo::messages::get_row(conn, message_id)?
        .ok_or_else(|| CoreError::NotFound("message for move".into()))?;
    let validity = source_folder
        .map(|id| repo::folders::get(conn, id))
        .transpose()?
        .flatten()
        .and_then(|folder| folder.uidvalidity);
    Ok(serde_json::json!({
        "srcFolderId": source_folder,
        "srcUid": source_uid,
        "srcUidValidity": validity,
        "srcMessageId": message.message_id,
        "targetFolderId": target_folder,
    }))
}

/// Shared optimistic move path for user actions and legacy Trash-intent repair.
#[allow(clippy::too_many_arguments)]
pub(crate) fn enqueue_move(
    tx: &rusqlite::Transaction,
    account_id: i64,
    thread_id: i64,
    msg_id: i64,
    src_folder: Option<i64>,
    src_uid: Option<i64>,
    target: i64,
    kind_str: &str,
) -> Result<i64> {
    if repo::messages::remote_mutation_blocked(tx, msg_id)? {
        return Err(CoreError::ActionRejected(
            "This saved message has no verified server location".into(),
        )
        .localized("move_location_unknown"));
    }
    let payload = move_identity_payload(tx, msg_id, src_folder, src_uid, target)?;
    repo::messages::set_uid_and_folder(tx, msg_id, target, None)?;
    repo::actions::enqueue(
        tx,
        account_id,
        kind_str,
        Some(msg_id),
        Some(thread_id),
        &payload,
        None,
    )
}

/// A draft that only lives in Comail has no server copy to move: a remote
/// move could never find it and failed a day later ("Could not verify remote
/// move"), putting the draft back. Handle it here instead: Trash deletes it,
/// as discarding it from the composer does; other moves only refile it
/// locally. Returns false for anything with a server copy.
fn move_local_draft(
    tx: &rusqlite::Transaction,
    msg_id: i64,
    target: i64,
    trash: bool,
) -> Result<bool> {
    if !is_local_only_draft(tx, msg_id)? {
        return Ok(false);
    }
    if trash {
        repo::messages::delete(tx, msg_id)?;
    } else {
        repo::messages::set_uid_and_folder(tx, msg_id, target, None)?;
    }
    Ok(true)
}

/// A draft saved only in Comail: no server UID and no move of it in flight
/// or done (a move clears the UID until sync finds the moved copy).
fn is_local_only_draft(tx: &rusqlite::Transaction, msg_id: i64) -> Result<bool> {
    Ok(tx
        .query_row(
            "SELECT m.is_draft = 1 AND m.uid IS NULL AND NOT EXISTS(
                 SELECT 1 FROM pending_actions p WHERE p.message_id = m.id
                   AND p.kind IN ('move','trash','archive','unarchive','spam','not_spam')
                   AND p.state IN ('pending','inflight','done'))
             FROM messages m WHERE m.id = ?1",
            [msg_id],
            |r| r.get::<_, bool>(0),
        )
        .optional()?
        .unwrap_or(false))
}

/// Optimistic local mutation + enqueue, in one transaction.
/// Returns (action_id, account_id) pairs.
#[cfg(test)]
fn apply_thread_action(
    conn: &mut rusqlite::Connection,
    thread_id: i64,
    kind: ActionKind,
    params: Option<&ActionParams>,
) -> Result<Vec<(i64, i64)>> {
    let tx = conn.transaction()?;
    let ids = apply_thread_action_tx(&tx, thread_id, kind, params)?;
    tx.commit()?;
    Ok(ids)
}

fn apply_thread_action_tx(
    tx: &rusqlite::Transaction<'_>,
    thread_id: i64,
    kind: ActionKind,
    params: Option<&ActionParams>,
) -> Result<Vec<(i64, i64)>> {
    trash::ensure_not_deleting(tx, thread_id)?;
    let mut out: Vec<(i64, i64)> = Vec::new();

    let account_id: i64 = tx.query_row(
        "SELECT account_id FROM threads WHERE id = ?1",
        rusqlite::params![thread_id],
        |r| r.get(0),
    )?;

    // Deleting a scheduled email cancels its send, so the draft below goes
    // to the Bin with the rest (#219). A reply still in its Undo Send window
    // (at most 30 seconds) keeps going: deleting the conversation right
    // after replying must not take the reply back.
    if kind == ActionKind::Trash {
        let mut stmt = tx.prepare(
            "SELECT p.id FROM pending_actions p JOIN messages m ON m.id = p.message_id
             WHERE m.thread_id = ?1 AND m.is_draft = 1 AND p.kind = 'send'
               AND p.state = 'pending' AND p.send_phase IS NULL AND p.not_before > ?2",
        )?;
        let scheduled = stmt
            .query_map(rusqlite::params![thread_id, now_ms() + 60_000], |r| {
                r.get::<_, i64>(0)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        for id in scheduled {
            repo::actions::try_cancel(tx, id)?;
        }
    }

    // Most thread actions intentionally ignore drafts. Archive and Trash are
    // exceptions: users can file or discard a draft from the Drafts view, and
    // excluding it here made the optimistic removal snap back on reconciliation.
    let include_drafts = matches!(kind, ActionKind::Archive | ActionKind::Trash);
    let mut stmt = tx.prepare(
        "SELECT m.id, m.folder_id, m.uid, m.is_read, m.is_starred, COALESCE(f.role,'')
         FROM visible_messages m LEFT JOIN folders f ON f.id = m.folder_id
         WHERE m.thread_id = ?1 AND (m.is_draft = 0 OR ?2 = 1)
           AND NOT EXISTS(SELECT 1 FROM unverified_remote_mutations WHERE message_id=m.id)
           -- A draft already queued to send (Send + Archive) is on its way to
           -- Sent; moving it too failed once it was sent (#180).
           AND NOT (m.is_draft = 1 AND EXISTS(SELECT 1 FROM pending_actions p
                 WHERE p.message_id = m.id AND p.kind = 'send'
                   AND (p.state IN ('pending', 'inflight') OR p.send_phase IS NOT NULL)))",
    )?;
    #[allow(clippy::type_complexity)]
    let msgs: Vec<(i64, Option<i64>, Option<i64>, bool, bool, String)> = stmt
        .query_map(rusqlite::params![thread_id, include_drafts as i64], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get::<_, i64>(3)? != 0,
                r.get::<_, i64>(4)? != 0,
                r.get(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    if msgs.is_empty() && tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM unverified_remote_mutations u JOIN messages m ON m.id=u.message_id WHERE m.thread_id=?1)",
        [thread_id], |r| r.get::<_,bool>(0)
    )? {
        return Err(CoreError::ActionRejected("This saved message has no verified server location".into()).localized("move_location_unknown"));
    }

    fn folder_of(tx: &rusqlite::Transaction, account_id: i64, role: &str) -> Result<Option<i64>> {
        Ok(repo::folders::by_role(tx, account_id, role)?.map(|f| f.id))
    }

    match kind {
        ActionKind::DeletePermanently => {
            return Err(CoreError::DeleteRejected(
                "Use the atomic deletion batch".into(),
            ));
        }
        ActionKind::MarkRead | ActionKind::MarkUnread => {
            let target_read = kind == ActionKind::MarkRead;
            for (id, _f, _u, is_read, _s, _role) in &msgs {
                if *is_read != target_read {
                    repo::messages::set_read(tx, *id, target_read)?;
                    let payload = action_identity_payload(tx, *id)?;
                    let aid = repo::actions::enqueue(
                        tx,
                        account_id,
                        kind.as_str(),
                        Some(*id),
                        Some(thread_id),
                        &payload,
                        None,
                    )?;
                    out.push((aid, account_id));
                }
            }
        }
        ActionKind::Star => {
            // Star the latest message only (thread-level star).
            if let Some((id, _f, _u, _r, is_starred, _role)) = msgs.iter().max_by_key(|m| m.0) {
                if *is_starred {
                    repo::threads::recompute(tx, thread_id)?;
                    return Ok(out);
                }
                repo::messages::set_starred(tx, *id, true)?;
                let aid = repo::actions::enqueue(
                    tx,
                    account_id,
                    "star",
                    Some(*id),
                    Some(thread_id),
                    &action_identity_payload(tx, *id)?,
                    None,
                )?;
                out.push((aid, account_id));
            }
        }
        ActionKind::Unstar => {
            for (id, _f, _u, _r, is_starred, _role) in &msgs {
                if *is_starred {
                    repo::messages::set_starred(tx, *id, false)?;
                    let aid = repo::actions::enqueue(
                        tx,
                        account_id,
                        "unstar",
                        Some(*id),
                        Some(thread_id),
                        &action_identity_payload(tx, *id)?,
                        None,
                    )?;
                    out.push((aid, account_id));
                }
            }
        }
        ActionKind::Archive | ActionKind::Trash | ActionKind::Spam => {
            // "Mark as read when archiving or deleting" (#172). Queued before
            // the move, so the flag is set where the message still is.
            if matches!(kind, ActionKind::Archive | ActionKind::Trash)
                && repo::settings::get(tx)?.archive_marks_read
            {
                for (id, _f, _u, is_read, _s, _role) in &msgs {
                    if !*is_read {
                        repo::messages::set_read(tx, *id, true)?;
                        let payload = action_identity_payload(tx, *id)?;
                        let aid = repo::actions::enqueue(
                            tx,
                            account_id,
                            ActionKind::MarkRead.as_str(),
                            Some(*id),
                            Some(thread_id),
                            &payload,
                            None,
                        )?;
                        out.push((aid, account_id));
                    }
                }
            }
            // A thread shown only by a due follow-up has nothing in the inbox
            // to move: archiving it just dismisses the reminder (#188).
            if kind == ActionKind::Archive
                && !msgs
                    .iter()
                    .any(|m| m.5 == roles::INBOX || m.5 == roles::DRAFTS)
                && repo::follow_ups::clear_fired_in_thread(tx, thread_id)? > 0
            {
                repo::snoozes::clear(tx, thread_id)?;
                repo::threads::recompute(tx, thread_id)?;
                return Ok(out);
            }
            let (target_role, kind_str) = match kind {
                ActionKind::Archive => (roles::ARCHIVE, "archive"),
                ActionKind::Trash => (roles::TRASH, "trash"),
                _ => (roles::SPAM, "spam"),
            };
            // Gmail-style fallback: archiving with no Archive folder moves to All Mail.
            let target = folder_of(tx, account_id, target_role)?
                .or(if kind == ActionKind::Archive {
                    folder_of(tx, account_id, roles::ALL)?
                } else {
                    None
                })
                .ok_or_else(|| {
                    let error = CoreError::NotFound(format!("no {target_role} folder"));
                    // The app offers to create an Archive folder (see
                    // create_archive_folder), so name this cause apart.
                    if kind == ActionKind::Archive {
                        error.localized("no_archive_folder")
                    } else {
                        error
                    }
                })?;
            for (id, f, u, _r, _s, role) in &msgs {
                let movable = match kind {
                    ActionKind::Archive => role == roles::INBOX || role == roles::DRAFTS,
                    // Custom IMAP folders have no special-use role but are
                    // valid move sources too. Compare concrete folder ids.
                    _ => *f != Some(target),
                };
                if movable && f.is_some() {
                    if u.is_none() && move_local_draft(tx, *id, target, kind == ActionKind::Trash)?
                    {
                        continue;
                    }
                    let aid =
                        enqueue_move(tx, account_id, thread_id, *id, *f, *u, target, kind_str)?;
                    out.push((aid, account_id));
                }
            }
            // Archiving also clears snooze, and a follow-up that came due:
            // the thread is dealt with (#188). A reminder still waiting
            // survives archiving (Send & Done); trash and spam drop it.
            repo::snoozes::clear(tx, thread_id)?;
            if kind == ActionKind::Archive {
                repo::follow_ups::clear_fired_in_thread(tx, thread_id)?;
            } else {
                repo::follow_ups::clear_thread(tx, thread_id)?;
            }
        }
        ActionKind::Unarchive | ActionKind::NotSpam => {
            let target = folder_of(tx, account_id, roles::INBOX)?
                .ok_or_else(|| CoreError::NotFound("no inbox folder".into()))?;
            // Moving a snoozed or set-aside thread to the inbox shows it
            // there now (#212).
            if kind == ActionKind::Unarchive {
                repo::snoozes::clear(tx, thread_id)?;
            }
            let from_role = if kind == ActionKind::Unarchive {
                roles::ARCHIVE
            } else {
                roles::SPAM
            };
            for (id, f, u, _r, _s, role) in &msgs {
                // Move to Inbox brings mail back from wherever it was filed:
                // Archive, All Mail, a custom folder, the Trash or Spam (#243).
                // Sent mail and drafts stay where they are.
                let movable = if kind == ActionKind::Unarchive {
                    matches!(
                        role.as_str(),
                        roles::ARCHIVE | roles::ALL | roles::TRASH | roles::SPAM | ""
                    )
                } else {
                    role == from_role
                };
                if movable && f.is_some() {
                    if u.is_none() && move_local_draft(tx, *id, target, false)? {
                        continue;
                    }
                    let aid = enqueue_move(
                        tx,
                        account_id,
                        thread_id,
                        *id,
                        *f,
                        *u,
                        target,
                        kind.as_str(),
                    )?;
                    out.push((aid, account_id));
                }
            }
        }
        ActionKind::Move => {
            let target = params
                .and_then(|p| p.target_folder_id)
                .ok_or_else(|| CoreError::Other("move requires targetFolderId".into()))?;
            for (id, f, u, _r, _s, _role) in &msgs {
                if f.is_some() && *f != Some(target) {
                    if u.is_none() && move_local_draft(tx, *id, target, false)? {
                        continue;
                    }
                    let aid = enqueue_move(tx, account_id, thread_id, *id, *f, *u, target, "move")?;
                    out.push((aid, account_id));
                }
            }
        }
        ActionKind::Snooze => {
            let wake_at = params
                .and_then(|p| p.wake_at)
                .ok_or_else(|| CoreError::Other("snooze requires wakeAt".into()))?;
            let orig = msgs.iter().find_map(|(_, f, ..)| *f);
            repo::snoozes::set(tx, thread_id, account_id, wake_at, orig)?;
            let aid = repo::actions::enqueue(
                tx,
                account_id,
                "snooze",
                None,
                Some(thread_id),
                &serde_json::json!({ "wakeAt": wake_at }),
                None,
            )?;
            out.push((aid, account_id));
        }
        ActionKind::Unsnooze => {
            repo::snoozes::clear(tx, thread_id)?;
            let aid = repo::actions::enqueue(
                tx,
                account_id,
                "unsnooze",
                None,
                Some(thread_id),
                &serde_json::json!({}),
                None,
            )?;
            out.push((aid, account_id));
        }
        ActionKind::AddLabel | ActionKind::RemoveLabel => {
            let label_id = params
                .and_then(|p| p.label_id)
                .ok_or_else(|| CoreError::Other("label action requires labelId".into()))?;
            let label = repo::labels::get(tx, label_id)?
                .ok_or_else(|| CoreError::NotFound(format!("label {label_id}")))?;
            let add = kind == ActionKind::AddLabel;
            for (id, ..) in &msgs {
                let mut payload = action_identity_payload(tx, *id)?;
                payload["labelId"] = serde_json::json!(label_id);
                payload["keyword"] = serde_json::json!(label.keyword);
                if add {
                    repo::labels::add_to_message(tx, *id, label_id)?;
                } else {
                    repo::labels::remove_from_message(tx, *id, label_id)?;
                }
                // Auto labels are local-only: mutate membership but never push
                // their keyword to IMAP (server reconcile also skips them).
                if label.is_auto {
                    continue;
                }
                let aid = repo::actions::enqueue(
                    tx,
                    account_id,
                    kind.as_str(),
                    Some(*id),
                    Some(thread_id),
                    &payload,
                    None,
                )?;
                out.push((aid, account_id));
            }
            let settings = repo::settings::get(tx)?;
            let splits = repo::splits::list(tx)?;
            if label.is_auto && (settings.auto_labels_enabled || !add) {
                route::label_tab_changed(tx, &splits, thread_id, label.id, add)?;
            } else if !splits.is_empty() {
                let fallback = route::Fallback::from_settings(
                    settings.auto_labels_enabled,
                    settings.ai_categorize,
                );
                route::reroute_after_label_change(tx, &splits, fallback, thread_id)?;
            }
        }
        ActionKind::Send => {
            return Err(CoreError::Other("use queue_send for sending".into()));
        }
    }

    repo::threads::recompute(tx, thread_id)?;
    Ok(out)
}

/// Inverse of an action: cancel if pending, revert the local mutation, and
/// enqueue a compensating remote action when the original already ran.
/// Returns the affected thread id.
fn revert_action(
    conn: &mut rusqlite::Connection,
    action: &repo::actions::PendingAction,
) -> Result<Option<i64>> {
    if let Some(tid) = action.thread_id {
        trash::ensure_not_deleting(conn, tid)?;
    }
    let tx = conn.transaction()?;
    if let Some(mid) = action.message_id
        && repo::messages::remote_mutation_blocked(&tx, mid)?
    {
        return Err(CoreError::ActionRejected(
            "This saved message has no verified server location".into(),
        )
        .localized("move_location_unknown"));
    }
    let was_pending = repo::actions::try_cancel(&tx, action.id)?;
    let thread_id = action.thread_id;

    match action.kind.as_str() {
        "mark_read" | "mark_unread" => {
            if let Some(mid) = action.message_id {
                repo::messages::set_read(&tx, mid, action.kind == "mark_unread")?;
                if !was_pending {
                    let inverse = if action.kind == "mark_read" {
                        "mark_unread"
                    } else {
                        "mark_read"
                    };
                    repo::actions::enqueue(
                        &tx,
                        action.account_id,
                        inverse,
                        Some(mid),
                        thread_id,
                        &action_identity_payload(&tx, mid)?,
                        None,
                    )?;
                }
            }
        }
        "star" | "unstar" => {
            if let Some(mid) = action.message_id {
                repo::messages::set_starred(&tx, mid, action.kind == "unstar")?;
                if !was_pending {
                    let inverse = if action.kind == "star" {
                        "unstar"
                    } else {
                        "star"
                    };
                    repo::actions::enqueue(
                        &tx,
                        action.account_id,
                        inverse,
                        Some(mid),
                        thread_id,
                        &action_identity_payload(&tx, mid)?,
                        None,
                    )?;
                }
            }
        }
        "archive" | "trash" | "spam" | "move" | "unarchive" | "not_spam" => {
            if let Some(mid) = action.message_id {
                let src_folder = action.payload["srcFolderId"].as_i64();
                let src_uid = action.payload["srcUid"].as_i64();
                let cur_folder = action.payload["targetFolderId"].as_i64();
                if let Some(src) = src_folder {
                    if was_pending {
                        // Remote never changed; restore the original mapping.
                        let source = repo::folders::get(&tx, src)?
                            .ok_or_else(|| CoreError::NotFound("source folder".into()))?;
                        repo::messages::restore_unapplied_move(
                            &tx,
                            mid,
                            &source,
                            src_uid,
                            action.payload["srcUidValidity"].as_i64(),
                        )?;
                    } else {
                        // Remote moved; move it back.
                        repo::messages::set_uid_and_folder(&tx, mid, src, None)?;
                        let payload = move_identity_payload(&tx, mid, cur_folder, None, src)?;
                        repo::actions::enqueue(
                            &tx,
                            action.account_id,
                            "move",
                            Some(mid),
                            thread_id,
                            &payload,
                            None,
                        )?;
                    }
                }
            }
        }
        "add_label" | "remove_label" => {
            if let (Some(mid), Some(label_id)) =
                (action.message_id, action.payload["labelId"].as_i64())
            {
                let was_add = action.kind == "add_label";
                // Restore the local membership to its pre-action state.
                if was_add {
                    repo::labels::remove_from_message(&tx, mid, label_id)?;
                } else {
                    repo::labels::add_to_message(&tx, mid, label_id)?;
                }
                if !was_pending {
                    // Remote already got the keyword; enqueue the inverse push.
                    let inverse = if was_add { "remove_label" } else { "add_label" };
                    let mut payload = action_identity_payload(&tx, mid)?;
                    payload["labelId"] = action.payload["labelId"].clone();
                    payload["keyword"] = action.payload["keyword"].clone();
                    repo::actions::enqueue(
                        &tx,
                        action.account_id,
                        inverse,
                        Some(mid),
                        thread_id,
                        &payload,
                        None,
                    )?;
                }
            }
        }
        "snooze" => {
            if let Some(tid) = thread_id {
                repo::snoozes::clear(&tx, tid)?;
            }
        }
        "unsnooze" => { /* nothing sensible to restore */ }
        "send" => { /* cancel already handled if pending; sent mail can't be unsent */ }
        _ => {}
    }

    if let Some(tid) = thread_id {
        repo::threads::recompute(&tx, tid)?;
    }
    tx.commit()?;
    Ok(thread_id)
}

#[cfg(test)]
mod ai_model_routing_tests {
    use super::*;

    #[test]
    fn blank_tier_falls_back_to_legacy_model() {
        let s = Settings {
            ai_model: "legacy".into(),
            ..Default::default()
        };
        // Tiers default (ask/draft/translate=intelligent, summarize=instant,
        // voice=cheap) but no tier model is set, so every scenario uses the
        // legacy model.
        for sc in [
            Scenario::Ask,
            Scenario::Draft,
            Scenario::Summarize,
            Scenario::Voice,
            Scenario::Translate,
        ] {
            assert_eq!(resolve_ai_model(&s, sc), "legacy");
        }
    }

    #[test]
    fn each_scenario_uses_its_tier_model() {
        let s = Settings {
            ai_model: "legacy".into(),
            ai_model_instant: "fast".into(),
            ai_model_cheap: "mid".into(),
            ai_model_intelligent: "smart".into(),
            ..Default::default()
        };
        // Defaults: ask/draft/translate -> intelligent, summarize -> instant,
        // voice -> cheap.
        assert_eq!(resolve_ai_model(&s, Scenario::Translate), "smart");
        assert_eq!(resolve_ai_model(&s, Scenario::Ask), "smart");
        assert_eq!(resolve_ai_model(&s, Scenario::Draft), "smart");
        assert_eq!(resolve_ai_model(&s, Scenario::Summarize), "fast");
        assert_eq!(resolve_ai_model(&s, Scenario::Voice), "mid");
    }

    #[test]
    fn scenario_can_be_repointed_to_another_tier() {
        let s = Settings {
            ai_model: "legacy".into(),
            ai_model_instant: "fast".into(),
            ai_tier_ask: "instant".into(), // route Ask to the instant tier
            ai_tier_translate: "instant".into(), // and Translate
            ..Default::default()
        };
        assert_eq!(resolve_ai_model(&s, Scenario::Ask), "fast");
        assert_eq!(resolve_ai_model(&s, Scenario::Translate), "fast");
    }
}

#[cfg(test)]
mod attachment_ext_tests {
    use super::*;

    #[tokio::test]
    async fn mailbox_reset_cannot_publish_an_old_attachment() {
        let dir = tempfile::tempdir().unwrap();
        let db = super::db::Db::open(&dir.path().join("db")).unwrap();
        db.write(|conn| {
            conn.execute_batch(
                "INSERT INTO accounts (id,email,provider,auth_kind,username,imap_host,imap_port,smtp_host,smtp_port,created_at)
                 VALUES (1,'example@test.invalid','imap','password','user','imap',993,'smtp',465,0);
                 INSERT INTO folders (id,account_id,imap_name,uidvalidity) VALUES (1,1,'INBOX',22);
                 INSERT INTO messages (id,account_id,date,folder_id,uid) VALUES (1,1,0,1,7);
                 INSERT INTO attachments (id,message_id,imap_section) VALUES (1,1,'2');"
            )?;
            Ok(())
        }).await.unwrap();
        let destination = dir.path().join("item.bin");
        std::fs::write(&destination, b"current").unwrap();
        let old = super::AttachmentSource {
            attachment_id: 1,
            message_id: 1,
            section: Some("2".into()),
            part: None,
            account_id: 1,
            folder_id: Some(1),
            uid: Some(7),
            validity: Some(21),
            staged_id: None,
        };
        assert!(
            old.publish(&db, destination.clone(), b"stale")
                .await
                .is_err()
        );
        assert_eq!(std::fs::read(destination).unwrap(), b"current");
        assert!(
            db.read(|conn| Ok(conn.query_row(
                "SELECT file_path FROM attachments WHERE id=1",
                [],
                |row| row.get::<_, Option<String>>(0)
            )?))
            .await
            .unwrap()
            .is_none()
        );
    }

    #[test]
    fn calendar_mime_maps_to_ics() {
        assert_eq!(ext_for_mime("text/calendar"), Some("ics"));
        // MIME parameters (e.g. method=REQUEST) and casing are tolerated.
        assert_eq!(ext_for_mime("text/calendar; method=REQUEST"), Some("ics"));
        assert_eq!(ext_for_mime("TEXT/CALENDAR"), Some("ics"));
    }

    #[test]
    fn unknown_mime_has_no_extension() {
        assert_eq!(ext_for_mime("application/x-unknown"), None);
    }

    #[test]
    fn safe_filename_strips_bidi_controls() {
        // Right-to-left override disguising an app as a PDF.
        assert_eq!(safe_filename("invoice\u{202E}fdp.app"), "invoicefdp.app");
        let every = "a\u{061C}\u{200E}\u{200F}\u{202A}\u{202B}\u{202C}\u{202D}\u{202E}\
                     \u{2066}\u{2067}\u{2068}\u{2069}b.txt";
        assert_eq!(safe_filename(every), "ab.txt");
        // Removing them can't expose a leading dot or leave an empty name.
        assert_eq!(safe_filename("\u{202E}.hidden"), "hidden");
        assert_eq!(safe_filename("\u{202E}\u{2066}"), "attachment");
    }

    #[test]
    fn safe_filename_blocks_traversal_and_controls() {
        assert_eq!(safe_filename("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(safe_filename("a\\b\0c\nd.pdf"), "a_b_c_d.pdf");
        assert_eq!(safe_filename(" .. "), "attachment");
        assert_eq!(safe_filename("résumé 2026.pdf"), "résumé 2026.pdf");
        assert_eq!(safe_filename(&"x".repeat(300)).chars().count(), 200);
    }

    #[test]
    fn safe_filename_stays_inside_the_attachment_dir_on_windows() {
        // Drive-relative names would replace the base directory on join.
        assert_eq!(safe_filename("C:evil.dll"), "C_evil.dll");
        assert_eq!(safe_filename("a:b.txt"), "a_b.txt");
        assert_eq!(safe_filename("x<y>z|w?v*u\"t.pdf"), "x_y_z_w_v_u_t.pdf");
        let dir = std::path::Path::new("attachments").join("42");
        for name in ["C:evil.dll", "D:", "\\\\server\\share\\x", "/etc/passwd"] {
            let path = dir.join(safe_filename(name));
            assert_eq!(path.parent(), Some(dir.as_path()), "{name}");
        }
    }

    #[test]
    fn safe_filename_avoids_windows_device_names() {
        assert_eq!(safe_filename("CON"), "_CON");
        assert_eq!(safe_filename("con.pdf"), "_con.pdf");
        assert_eq!(safe_filename("LPT1.txt"), "_LPT1.txt");
        assert_eq!(safe_filename("COM¹.txt"), "_COM¹.txt");
        assert_eq!(safe_filename("CONTRACT.pdf"), "CONTRACT.pdf");
        assert_eq!(safe_filename("COM10.txt"), "COM10.txt");
        // Truncation can't leave a trailing dot or space behind.
        let long = format!("{}. tail", "x".repeat(199));
        assert_eq!(safe_filename(&long), "x".repeat(199));
    }

    #[test]
    fn display_filename_strips_bidi_controls() {
        assert_eq!(display_filename("invoice\u{202E}fdp.app"), "invoicefdp.app");
        assert_eq!(display_filename("résumé.pdf"), "résumé.pdf");
    }
}
