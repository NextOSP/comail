//! The app's side of having a server: connecting, moving there, leaving, and
//! which engine the interface talks to meanwhile. Desktop and phone share it;
//! what differs between them is in [`Host`].

use crate::connection::{Connection, Found, Introduce};
use crate::http::{AddressError, Client, Server, parse_address};
use crate::moving::{
    BACKUP, End, Mover, Phase, Problem, Progress, StartCopy, Starting, Still, Wish, build_copy,
    discard_given_up, remember, remembered, restore_device_settings, switch,
};
use crate::replica::{Outcome, Replica, SyncError, TransportError};
use crate::{OpenUrl, Policy, SERVER_COMMANDS, dispatch, policy};
use comail_core::accounts::credentials::{Credentials, Slot};
use comail_core::config::Paths;
use comail_core::db::{Db, DbOptions};
use comail_core::error::{CoreError, Result};
use comail_core::events::CoreEvent;
use comail_core::models::now_ms;
use comail_core::moving::local::Stage;
use comail_core::oauth::loopback::RedirectListener;
use comail_core::replication::copy;
use comail_core::replication::schema::{Role, role as schema_role};
use comail_core::{Core, SyncRole, data_location};
use comail_protocol::PROTOCOL;
use comail_protocol::connect::{
    ClaimRequest, ConnectLink, Device, DeviceLogin, Fingerprint, LinkKind, LoginRequest,
    PairingReply, RecoveryKeyReply, SetupReply, SetupRequest,
};
use comail_protocol::error::ErrorCode;
use comail_protocol::opens::OpensCheck;
use comail_protocol::secret::Secret;
use comail_protocol::sync::Event;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use url::Url;

type Reply = std::result::Result<Value, String>;

/// Installs a server on another Linux machine and shows its link.
const INSTALL_WITH_DOCKER: &str = "curl -fsSL https://github.com/DeanOpen/slim-email-server/releases/latest/download/install.sh | sh";
const STOP: Duration = Duration::from_secs(20);
/// Between looks at a server this computer hasn't moved to.
const LOOK_EVERY: Duration = Duration::from_secs(180);
const LOOK_AGAIN: Duration = Duration::from_secs(15);
/// A new install waits this long for its accounts to arrive.
const FIRST_ROWS: Duration = Duration::from_secs(120);
/// Scheduled messages due this soon are named before a move.
const SOON_MS: i64 = 10 * 60 * 1000;

/// Whether a server's event means there may be something to pull. Progress says
/// nothing of the mail itself. Everything else does, and not every server sends
/// a hint of its own (`sync`) with it.
fn is_news(event: &str) -> bool {
    !event.starts_with("ai:") && !event.starts_with("sync:")
}

#[cfg(test)]
#[test]
fn a_servers_ordinary_events_lead_to_a_pull() {
    for event in ["sync", "mail:new", "mail:updated", "action:state"] {
        assert!(is_news(event), "{event}");
    }
    for event in ["ai:draft:token", "sync:progress", "sync:status"] {
        assert!(!is_news(event), "{event}");
    }
}

/// Events of the server's engine the interface wants as they are. Everything
/// about mail and calendars arrives through the copy instead.
const PASSED_ON: &[&str] = &[
    "ai:draft:token",
    "ai:translate:token",
    "ai:summary:token",
    "ai:chat",
    "mail:new",
    "sync:progress",
    "sync:status",
];

/// Follows an engine for as long as what it returns lives.
pub type Attach = Box<dyn Fn(&Core) -> Box<dyn Any + Send> + Send + Sync>;

/// What an app gives a [`Session`].
pub struct Host {
    /// Start an engine on a folder.
    pub start: Box<dyn Fn(Paths, SyncRole) -> Starting + Send + Sync>,
    /// The ones `start` uses.
    pub db: DbOptions,
    pub credentials: Credentials,
    pub redirects: Arc<dyn RedirectListener>,
    /// The machine's own name. It stays the same when the app is reinstalled.
    pub device_name: String,
    /// Follow an engine: its events, notifications and so on. What it returns is
    /// dropped before that engine stops, and must end all of it.
    pub attach: Attach,
    pub emit: Box<dyn Fn(&str, Value) + Send + Sync>,
    /// How many days back whole messages are kept in a copy. Older ones are
    /// asked for when they are opened. `None`: all of them.
    pub body_days: Option<i64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    #[default]
    Off,
    Connecting,
    Online,
    Offline,
    SignedOut,
    CertificateChanged,
    OtherServer,
}

/// What is known of the server at the moment.
#[derive(Debug, Clone, Default, PartialEq)]
struct Live {
    state: State,
    seen: Option<Fingerprint>,
    last_sync: Option<i64>,
    recovery_key: bool,
}

/// The connection to a server, with everything that keeps it going.
struct Link {
    connection: Connection,
    client: Arc<Client>,
    replica: Option<Arc<Replica>>,
    /// Listen again on a fresh connection.
    again: tokio::sync::Notify,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl Link {
    fn stop(&self) {
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
    }
}

/// What happens to the data between two engines.
enum Between {
    Nothing,
    /// The copy becomes this device's own data.
    Detach,
    Erase,
    /// The new copy takes the data's place, which goes to this folder.
    Switch(PathBuf),
}

struct Moving {
    wish: Arc<Wish>,
    /// The server has the data. Only the change-over here is left.
    handed_over: bool,
}

struct Engine {
    core: Core,
    link: Option<Link>,
}

pub struct Session {
    host: Host,
    data_dir: PathBuf,
    engine: RwLock<Arc<Engine>>,
    attached: Mutex<Option<Box<dyn Any + Send>>>,
    /// Held for writing while one engine takes another's place.
    gate: tokio::sync::RwLock<()>,
    /// See [`Mover::changes`].
    changes: tokio::sync::RwLock<()>,
    /// One command that changes the connection at a time.
    connecting: tokio::sync::Mutex<()>,
    live: Mutex<Live>,
    moving: Mutex<Option<Moving>>,
    mover: Mutex<Option<tokio::task::JoinHandle<()>>>,
    progress: Mutex<Progress>,
}

fn fail(code: &str, message: &str) -> String {
    json!({ "code": code, "message": message }).to_string()
}

fn ipc(e: CoreError) -> String {
    e.to_ipc_json()
}

fn refused(e: TransportError) -> String {
    match e {
        TransportError::Unreachable => fail("unreachable", "the server can't be reached"),
        TransportError::Refused(e) if e.code == ErrorCode::Unauthorized => fail(
            "signed_out",
            "the server doesn't accept this device any more",
        ),
        e => e.to_ipc_json(),
    }
}

fn state_after(e: &TransportError) -> State {
    match e {
        TransportError::CertificateChanged | TransportError::UntrustedCertificate => {
            State::CertificateChanged
        }
        TransportError::OtherServer => State::OtherServer,
        TransportError::Refused(e) if e.code == ErrorCode::Unauthorized => State::SignedOut,
        TransportError::Refused(e) if e.code == ErrorCode::OtherServer => State::OtherServer,
        TransportError::Refused(_) | TransportError::Unreachable => State::Offline,
    }
}

fn parse<T: for<'a> Deserialize<'a>>(args: &Value) -> std::result::Result<T, String> {
    // The arguments may hold a password, so they aren't quoted.
    serde_json::from_value(args.clone()).map_err(|_| fail("other", "invalid arguments"))
}

fn address(text: &str) -> std::result::Result<Url, String> {
    parse_address(text).map_err(|e| match e {
        AddressError::Bad => fail("bad_address", "this isn't a server's address"),
        AddressError::Insecure => fail("insecure_address", "the address has to begin with https"),
    })
}

fn link(text: &str) -> std::result::Result<ConnectLink, String> {
    ConnectLink::parse(text).map_err(|_| fail("bad_address", "this link can't be read"))
}

fn origin(url: &Url) -> String {
    url.as_str().trim_end_matches('/').to_owned()
}

/// How the person shows that they may use the server.
enum Login {
    Password {
        login: String,
        password: Secret,
    },
    Pair {
        code: Secret,
    },
    SetUp {
        code: Secret,
        login: String,
        password: Secret,
    },
}

impl Session {
    /// Start the engine that belongs to the data in `data_dir`, and go on with
    /// whatever was interrupted.
    pub async fn start(data_dir: PathBuf, host: Host) -> Result<Arc<Self>> {
        let core = start_engine(&host, &data_dir).await?;
        if core
            .db
            .read(|c| Ok(schema_role(c)? == Some(Role::Replica)))
            .await?
            && let Err(e) = restore_device_settings(&core, host.db).await
        {
            tracing::warn!("this device's own settings didn't come back: {e}");
        }
        let session = Arc::new(Session {
            host,
            data_dir,
            engine: RwLock::new(Arc::new(Engine {
                core: core.clone(),
                link: None,
            })),
            attached: Default::default(),
            gate: Default::default(),
            changes: Default::default(),
            connecting: Default::default(),
            live: Default::default(),
            moving: Default::default(),
            mover: Default::default(),
            progress: Default::default(),
        });
        session.install(core.clone()).await?;
        if session.is_copy() {
            // Passwords the server has now, noted before the switch.
            if let Err(e) = core.forget_noted().await {
                tracing::warn!("removing passwords this device no longer needs: {e}");
            }
        } else if let Some(open) = core.open_move().await? {
            match (session.engine().link.is_some(), open.stage) {
                (true, _) => session.begin_moving(true),
                (false, Stage::Preparing) => core.resume_sending().await?,
                // The server may have it, and there is no way to ask.
                (false, Stage::Committing) => {
                    core.give_up_move().await?;
                }
            }
        }
        Ok(session)
    }

    /// End everything. For tests, and for an app that closes.
    pub async fn stop(&self) -> bool {
        // As if the app had crashed: the next start settles it.
        if let Some(mover) = self.mover.lock().unwrap().take() {
            mover.abort();
        }
        let _gate = self.gate.write().await;
        let engine = self.engine();
        if let Some(link) = &engine.link {
            link.stop();
        }
        *self.attached.lock().unwrap() = None;
        engine.core.shutdown(STOP).await && engine.core.db.close().await.is_ok()
    }

    fn engine(&self) -> Arc<Engine> {
        self.engine.read().unwrap().clone()
    }

    /// The engine in use now. Don't keep it: another one may take its place.
    pub fn core(&self) -> Core {
        self.engine().core.clone()
    }

    fn is_copy(&self) -> bool {
        self.engine()
            .link
            .as_ref()
            .is_some_and(|l| l.replica.is_some())
    }

    /// Run a command as the interface asked for it.
    pub async fn dispatch(
        self: &Arc<Self>,
        command: &str,
        args: &Value,
        open_url: OpenUrl,
    ) -> std::result::Result<String, String> {
        if SERVER_COMMANDS.contains(&command) {
            // Boxed: these are large and rare.
            return Box::pin(self.server(command, args))
                .await
                .map(|reply| reply.to_string());
        }
        drop(self.gate.read().await);
        let mut still = None;
        if !self.is_copy() && policy(command) != Some(Policy::LocalRead) {
            // After the wait this device may have moved to the server.
            still = Some(self.changes.read().await);
            drop(self.gate.read().await);
        }
        let engine = self.engine();
        let Some(replica) = engine.link.as_ref().and_then(|l| l.replica.clone()) else {
            return dispatch(&engine.core, command, args, open_url).await;
        };
        drop(still);
        if command == "import_settings" {
            // It writes to the copy behind the server's back.
            return Err(fail(
                "not_on_copy",
                "Settings can't be imported while this device uses a server.",
            ));
        }
        let reply = replica.dispatch(command, args, open_url).await;
        if policy(command) == Some(Policy::OfflineOp) {
            self.tell_status().await;
        }
        reply
    }

    // ---------- engines ----------

    /// Make `core` the engine in use, connected if its database says so.
    async fn install(self: &Arc<Self>, core: Core) -> Result<()> {
        *self.attached.lock().unwrap() = None;
        *self.attached.lock().unwrap() = Some((self.host.attach)(&core));
        let link = match Connection::load(&core).await? {
            None => None,
            Some(connection) => Some(self.connected(&core, connection).await?),
        };
        *self.live.lock().unwrap() = Live {
            state: match link {
                Some(_) => State::Connecting,
                None => State::Off,
            },
            ..Live::default()
        };
        let engine = Arc::new(Engine { core, link });
        *self.engine.write().unwrap() = engine.clone();
        self.keep_going(&engine);
        self.tell_status().await;
        Ok(())
    }

    async fn connected(&self, core: &Core, connection: Connection) -> Result<Link> {
        let url = parse_address(&connection.url)
            .map_err(|_| CoreError::Other("the saved server address can't be read".into()))?;
        // Without it the server says that this device is signed out.
        let token = self
            .host
            .credentials
            .load_async(0, Slot::ServerToken)
            .await
            .unwrap_or_default();
        let client = Arc::new(Client::new(
            Server::new(url, connection.fingerprint.clone()),
            connection.server_id.clone(),
            Secret::new(token),
            self.host.redirects.clone(),
        ));
        let copy = Db::role(&Paths::at(self.data_dir.clone()).db_file(), self.host.db)?
            == Some(Role::Replica);
        let replica = copy.then(|| {
            Arc::new(Replica::new(
                core.clone(),
                client.clone(),
                self.host.body_days,
            ))
        });
        if let Some(replica) = &replica {
            replica.lend_files().await;
            if let Err(e) = replica.lend_commands().await {
                tracing::warn!("mcp: start failed: {e}");
            }
        }
        Ok(Link {
            connection,
            client,
            replica,
            again: Default::default(),
            tasks: Default::default(),
        })
    }

    fn keep_going(self: &Arc<Self>, engine: &Arc<Engine>) {
        let Some(link) = &engine.link else {
            return;
        };
        let mut tasks = link.tasks.lock().unwrap();
        let (session, client) = (self.clone(), link.client.clone());
        tasks.push(tokio::spawn(async move {
            session.ask_recovery_key(&client).await
        }));
        let (session, client) = (self.clone(), link.client.clone());
        let Some(replica) = link.replica.clone() else {
            tasks.push(tokio::spawn(async move { session.look(&client).await }));
            return;
        };
        let (listener, heard) = (self.clone(), engine.clone());
        tasks.push(tokio::spawn(async move { listener.listen(&heard).await }));
        tasks.push(tokio::spawn(async move {
            replica.run(|result| session.synced(result)).await;
        }));
    }

    /// Stop the engine, change the data while nothing has it open, and start the
    /// engine that belongs to what is there afterwards, also when that failed.
    /// `role`: what an ordinary database becomes.
    async fn replace_engine(
        self: &Arc<Self>,
        between: Between,
        role: Option<SyncRole>,
    ) -> Result<()> {
        let _gate = self.gate.write().await;
        let engine = self.engine();
        if let Some(link) = &engine.link {
            link.stop();
        }
        *self.attached.lock().unwrap() = None;
        let mut result = Ok(());
        if matches!(between, Between::Detach) {
            result = engine.core.db.write(copy::detach).await.map(|left| {
                tracing::info!(
                    not_sent = left.not_sent.len(),
                    unsure = left.unsure.len(),
                    at_server = left.at_server.len(),
                    "left the server"
                );
            });
        }
        if !engine.core.shutdown(STOP).await {
            tracing::warn!("the mail engine didn't end in time");
        }
        // Whoever still holds the engine gets errors from here on.
        let closed = engine.core.db.close().await;
        // Only then may its files be touched.
        if result.is_ok() {
            result = closed;
        }
        if result.is_ok() {
            let data_dir = self.data_dir.clone();
            result = tokio::task::spawn_blocking(move || match between {
                Between::Nothing | Between::Detach => Ok(()),
                Between::Erase => data_location::erase(&data_dir),
                Between::Switch(backup) => switch(&data_dir, &backup),
            })
            .await
            .unwrap_or_else(|e| Err(CoreError::Other(e.to_string())));
        }
        let mut started = None;
        if let Some(role) = role {
            match (self.host.start)(Paths::at(self.data_dir.clone()), role).await {
                Ok(core) => started = Some(core),
                Err(e) => result = Err(e),
            }
        }
        let core = match started {
            Some(core) => core,
            None => self.start_again().await?,
        };
        // The interface has been up for long.
        core.notify_ui_ready();
        self.install(core).await?;
        result
    }

    /// Without an engine the app is of no use, so this isn't given up quickly.
    async fn start_again(&self) -> Result<Core> {
        let mut wait = Duration::from_millis(200);
        loop {
            match start_engine(&self.host, &self.data_dir).await {
                Err(e) if wait < Duration::from_secs(20) => {
                    tracing::error!("starting the mail engine failed, trying again: {e}");
                    tokio::time::sleep(wait).await;
                    wait *= 2;
                }
                result => return result,
            }
        }
    }

    // ---------- while connected ----------

    fn set_live(self: &Arc<Self>, change: impl FnOnce(&mut Live)) {
        let changed = {
            let mut live = self.live.lock().unwrap();
            let before = live.clone();
            change(&mut live);
            *live != before
        };
        if changed {
            let session = self.clone();
            tokio::spawn(async move { session.tell_status().await });
        }
    }

    fn reached(
        self: &Arc<Self>,
        client: &Client,
        result: std::result::Result<(), &TransportError>,
    ) {
        let (state, seen) = match result {
            Ok(()) => (State::Online, None),
            Err(e) => {
                let state = state_after(e);
                let seen = (state == State::CertificateChanged)
                    .then(|| client.server().refused_fingerprint());
                (state, seen.flatten())
            }
        };
        self.set_live(|live| {
            live.state = state;
            live.seen = seen;
        });
    }

    fn synced(self: &Arc<Self>, result: &std::result::Result<Outcome, SyncError>) {
        let engine = self.engine();
        let Some(link) = &engine.link else {
            return;
        };
        match result {
            Ok(outcome) => {
                self.reached(&link.client, Ok(()));
                self.set_live(|live| live.last_sync = Some(now_ms()));
                for refused in &outcome.refused {
                    tracing::warn!(
                        command = refused.op.command,
                        code = refused.code,
                        "the server refused a change"
                    );
                    let (key, text) = match refused.op.command.as_str() {
                        "save_draft" if refused.kept => (
                            "server_refused_draft",
                            "Your server didn't accept this edit. It was kept as a new draft.",
                        ),
                        "queue_send" => (
                            "server_refused_send",
                            "Your server didn't accept this message, so it wasn't sent. Check the draft and send it again.",
                        ),
                        _ => (
                            "server_refused",
                            "Your server didn't accept this change, so it was undone.",
                        ),
                    };
                    engine.core.bus.emit(CoreEvent::ActionState {
                        action_id: 0,
                        kind: refused.op.command.clone(),
                        state: "failed".into(),
                        error: Some(text.into()),
                        message_key: Some(key),
                    });
                }
            }
            Err(SyncError::Transport(e)) => self.reached(&link.client, Err(e)),
            // It answered.
            Err(SyncError::Later) => self.reached(&link.client, Ok(())),
            Err(SyncError::Local(e)) => tracing::error!("syncing with the server: {e}"),
        }
    }

    /// Hear at once when there is something new.
    async fn listen(self: &Arc<Self>, engine: &Engine) {
        let Some((link, replica)) = engine
            .link
            .as_ref()
            .and_then(|l| Some((l, l.replica.as_ref()?)))
        else {
            return;
        };
        let mut wait = Duration::from_secs(2);
        loop {
            let began = std::time::Instant::now();
            let hearing = link.client.listen(|Event { event, payload }| {
                if is_news(&event) {
                    replica.wake();
                }
                if PASSED_ON.contains(&event.as_str()) {
                    (self.host.emit)(&event, payload);
                }
            });
            tokio::select! {
                _ = hearing => {}
                _ = link.again.notified() => {
                    wait = Duration::from_secs(2);
                    continue;
                }
            }
            // What was said while nobody listened.
            replica.wake();
            wait = match began.elapsed() > Duration::from_secs(60) {
                true => Duration::from_secs(2),
                false => (wait * 2).min(Duration::from_secs(120)),
            };
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = link.again.notified() => wait = Duration::from_secs(2),
            }
        }
    }

    /// The app is in front again after the system may have paused it, or the
    /// network changed. Connections from before can be dead without a sign of
    /// it, so this looks at once, on new ones.
    pub fn resumed(&self) {
        if let Some(link) = &self.engine().link
            && let Some(replica) = &link.replica
        {
            link.again.notify_one();
            replica.wake();
        }
    }

    /// Whether the server at the saved address still proves to be the known
    /// one. An error: there was no answer.
    pub async fn is_same_server(&self) -> std::result::Result<bool, String> {
        let engine = self.engine();
        let Some(link) = &engine.link else {
            return Err(fail(
                "signed_out",
                "this device isn't connected to a server",
            ));
        };
        let known = &link.connection;
        let found = known
            .recognise(link.client.server(), &known.url, known.fingerprint.clone())
            .await
            .map_err(refused)?;
        Ok(matches!(found, Found::Server(_)))
    }

    /// One signed-in request for a part of the app that talks to the server
    /// itself. The host decides which paths may be asked for: this one doesn't.
    /// An empty reply is `null`.
    pub async fn request(&self, method: &str, path: &str, body: Option<&Value>) -> Reply {
        let method = method
            .parse()
            .map_err(|_| fail("other", "no such method"))?;
        self.client()?
            .ask(method, path, body)
            .await
            .map_err(refused)
    }

    /// This computer still does everything itself, and only shows whether its
    /// server answers.
    async fn look(self: &Arc<Self>, client: &Client) {
        loop {
            let answer = client.get::<Vec<Device>>("/v1/devices").await;
            self.reached(client, answer.as_ref().map(|_| ()));
            if answer.is_ok()
                && let Err(e) = discard_given_up(&self.core(), client).await
            {
                tracing::warn!("discarding a move the person gave up: {e}");
            }
            let wait = if answer.is_ok() {
                LOOK_EVERY
            } else {
                LOOK_AGAIN
            };
            tokio::time::sleep(wait).await;
        }
    }

    async fn ask_recovery_key(self: &Arc<Self>, client: &Client) {
        loop {
            match client.get::<RecoveryKeyReply>("/v1/recovery-key").await {
                Ok(_) => return self.set_live(|live| live.recovery_key = true),
                Err(TransportError::Refused(e)) if !e.code.is_temporary() => return,
                Err(_) => tokio::time::sleep(LOOK_AGAIN * 4).await,
            }
        }
    }

    async fn tell_status(&self) {
        match self.status().await {
            Ok(status) => (self.host.emit)("server:status", status),
            Err(e) => tracing::warn!("the server's state: {e}"),
        }
    }

    async fn status(&self) -> Result<Value> {
        let engine = self.engine();
        let live = self.live.lock().unwrap().clone();
        let connection = engine.link.as_ref().map(|l| &l.connection);
        let copy = engine.link.as_ref().is_some_and(|l| l.replica.is_some());
        let waiting = match copy {
            true => engine.core.db.read(|c| copy::waiting(c)).await?,
            false => 0,
        };
        let backup = remembered(&engine.core, BACKUP)
            .await?
            .filter(|path| Path::new(path).is_dir());
        Ok(json!({
            "state": live.state,
            "url": connection.map(|c| &c.url),
            "serverId": connection.map(|c| &c.server_id),
            "serverKey": connection.map(|c| &c.server_key),
            "login": connection.map(|c| &c.login),
            "fingerprint": connection.and_then(|c| c.fingerprint.as_ref()),
            "seenFingerprint": live.seen,
            "hostedHere": false,
            "moved": copy,
            "lastSyncAt": live.last_sync,
            "waitingChanges": waiting,
            "recoveryKeyPending": live.recovery_key,
            "backupPath": backup,
        }))
    }

    // ---------- the interface's commands ----------

    async fn server(self: &Arc<Self>, command: &str, args: &Value) -> Reply {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct SignIn {
            url: String,
            fingerprint: Option<String>,
            login: String,
            password: Secret,
            #[serde(default)]
            setup_code: Option<Secret>,
        }
        let text = |name: &str| args[name].as_str().unwrap_or_default().to_owned();
        match command {
            "server_status" => self.status().await.map_err(ipc),
            "server_check" => self.check(&text("url")).await,
            "server_connect" | "server_set_up" => {
                let given: SignIn = parse(args)?;
                let fingerprint = match given.fingerprint.as_deref() {
                    None => None,
                    // Never go on without the protection that was asked for.
                    Some(text) => Some(
                        Fingerprint::parse(text)
                            .ok_or_else(|| fail("bad_address", "the fingerprint can't be read"))?,
                    ),
                };
                let (login, password) = (given.login, given.password);
                let how = match (command, given.setup_code) {
                    ("server_set_up", Some(code)) => Login::SetUp {
                        code,
                        login,
                        password,
                    },
                    ("server_set_up", None) => {
                        return Err(fail("wrong_code", "the setup code is missing"));
                    }
                    _ => Login::Password { login, password },
                };
                self.connect(address(&given.url)?, fingerprint, None, how)
                    .await
            }
            "server_connect_link" => {
                let link = link(&text("link"))?;
                if link.kind != LinkKind::Pair {
                    return Err(fail("bad_address", "this link sets up a new server"));
                }
                let how = Login::Pair { code: link.code };
                self.connect(address(&link.url)?, link.fingerprint, link.server_id, how)
                    .await
            }
            "server_recovery_key" => self.recovery_key().await.map(|key| json!(key)),
            "server_recovery_key_save" => {
                let Some(key) = self.recovery_key().await? else {
                    return Err(fail("other", "the recovery key was already kept"));
                };
                let path = PathBuf::from(text("path"));
                tokio::task::spawn_blocking(move || write_key(&path, &key))
                    .await
                    .map_err(|e| fail("io", &e.to_string()))?
                    .map_err(|e| fail("io", &e.to_string()))?;
                Ok(Value::Null)
            }
            "server_recovery_key_confirm" => {
                self.client()?
                    .tell(reqwest::Method::POST, "/v1/recovery-key/confirm")
                    .await
                    .map_err(refused)?;
                self.live.lock().unwrap().recovery_key = false;
                self.tell_status().await;
                self.status().await.map_err(ipc)
            }
            "server_opens_check" => {
                let check: std::result::Result<OpensCheck, TransportError> = self
                    .client()?
                    .call(reqwest::Method::POST, "/v1/opens/check", &json!({}))
                    .await;
                match check {
                    Ok(check) => Ok(json!(check)),
                    Err(TransportError::Refused(e)) if e.code == ErrorCode::NotFound => {
                        Err(fail("server_too_old", "the server doesn't know of this"))
                    }
                    Err(e) => Err(refused(e)),
                }
            }
            "server_pairing_code" => {
                let pairing: PairingReply = self
                    .client()?
                    .call(reqwest::Method::POST, "/v1/pairing", &json!({}))
                    .await
                    .map_err(refused)?;
                Ok(json!(pairing))
            }
            "server_devices" => {
                let devices: Vec<Device> =
                    self.client()?.get("/v1/devices").await.map_err(refused)?;
                Ok(json!(devices))
            }
            "server_revoke_device" => {
                let id = text("id");
                // It becomes part of an address.
                if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                    return Err(fail("not_found", "no such device"));
                }
                self.client()?
                    .tell(reqwest::Method::DELETE, &format!("/v1/devices/{id}"))
                    .await
                    .map_err(refused)?;
                Ok(Value::Null)
            }
            "server_move_preview" => self.preview().await.map_err(ipc),
            "server_move_start" => {
                let _one = self.connecting.try_lock().map_err(|_| busy())?;
                self.client()?;
                if self.is_copy() || self.moving.lock().unwrap().is_some() {
                    return Err(busy());
                }
                self.begin_moving(false);
                Ok(Value::Null)
            }
            "server_move_progress" => Ok(json!(*self.progress.lock().unwrap())),
            "server_move_cancel" => {
                let possible = self.progress.lock().unwrap().can_cancel;
                match &*self.moving.lock().unwrap() {
                    Some(moving) if possible => moving.wish.cancel(),
                    _ => return Err(busy()),
                }
                Ok(Value::Null)
            }
            "server_move_give_up" => {
                let lost = {
                    let progress = self.progress.lock().unwrap();
                    progress.phase == Phase::Switching && progress.error.is_some()
                };
                match &*self.moving.lock().unwrap() {
                    Some(moving) if lost && !moving.handed_over => moving.wish.give_up(),
                    _ => return Err(busy()),
                }
                Ok(Value::Null)
            }
            "server_disconnect" => {
                let keep = args["keepCopy"].as_bool().unwrap_or(true);
                self.disconnect(keep).await?;
                Ok(Value::Null)
            }
            "server_host_status" => Ok(json!({
                "supported": false,
                "state": "stopped",
                "error": null,
                "url": null,
                "startAtSignIn": false,
                "existing": false,
                "installCommands": [{ "method": "docker", "command": INSTALL_WITH_DOCKER }],
            })),
            _ => Err(fail("host_failed", "this build carries no server program")),
        }
    }

    fn client(&self) -> std::result::Result<Arc<Client>, String> {
        self.engine()
            .link
            .as_ref()
            .map(|l| l.client.clone())
            .ok_or_else(|| fail("signed_out", "this device isn't connected to a server"))
    }

    async fn recovery_key(&self) -> std::result::Result<Option<String>, String> {
        match self
            .client()?
            .get::<RecoveryKeyReply>("/v1/recovery-key")
            .await
        {
            Ok(reply) => Ok(Some(reply.recovery_key.to_text())),
            Err(TransportError::Refused(e)) if e.code == ErrorCode::NotFound => Ok(None),
            Err(e) => Err(refused(e)),
        }
    }

    async fn check(&self, text: &str) -> Reply {
        let link = match text.trim().starts_with("slimemail://") {
            true => Some(link(text)?),
            false => None,
        };
        let url = address(link.as_ref().map_or(text, |l| &l.url))?;
        let fingerprint = link.as_ref().and_then(|l| l.fingerprint.clone());
        let server = Server::new(url.clone(), fingerprint.clone());
        let info = server.info().await.map_err(refused)?;
        if link
            .as_ref()
            .and_then(|l| l.server_id.as_ref())
            .is_some_and(|id| *id != info.server_id)
        {
            return Err(refused(TransportError::OtherServer));
        }
        let kind = link.as_ref().map(|l| l.kind);
        Ok(json!({
            "url": origin(&url),
            "fingerprint": fingerprint,
            "needsSetup": info.needs_setup,
            "link": kind.map(|k| match k {
                LinkKind::Pair => "pair",
                LinkKind::Setup => "setup",
            }),
            "setupCode": link
                .filter(|l| l.kind == LinkKind::Setup)
                .map(|l| l.code.expose().to_owned()),
        }))
    }

    async fn connect(
        self: &Arc<Self>,
        url: Url,
        fingerprint: Option<Fingerprint>,
        server_id: Option<String>,
        how: Login,
    ) -> Reply {
        let _one = self.connecting.try_lock().map_err(|_| busy())?;
        if self.moving.lock().unwrap().is_some() {
            return Err(busy());
        }
        let known = self.engine().link.as_ref().map(|l| l.connection.clone());
        let other = || refused(TransportError::OtherServer);
        if let (Some(known), Some(id)) = (&known, &server_id)
            && known.server_id != *id
        {
            return Err(other());
        }
        let server = Server::new(url.clone(), fingerprint.clone());
        // Who is it? Nothing of the person's is sent before that is settled.
        let info = server.info().await.map_err(refused)?;
        if server_id.is_some_and(|id| id != info.server_id) {
            return Err(other());
        }
        if let Some(known) = &known {
            let found = known
                .recognise(&server, &origin(&url), fingerprint.clone())
                .await
                .map_err(refused)?;
            match found {
                Found::Server(_) => {}
                Found::OtherServer => return Err(other()),
                Found::Unproven => {
                    return Err(fail(
                        "server_unproven",
                        "this server can't prove that it is yours",
                    ));
                }
            }
        }
        if info.common_protocol(PROTOCOL, PROTOCOL).is_none() {
            return Err(fail(
                "protocol_unsupported",
                "the app and the server are too far apart in version",
            ));
        }
        let device_name = self.host.device_name.clone();
        let setting_up = matches!(how, Login::SetUp { .. });
        let login: DeviceLogin = match how {
            Login::Password { login, password } => {
                let request = LoginRequest {
                    login,
                    password,
                    device_name,
                };
                server.post("/v1/login", &request).await
            }
            Login::Pair { code } => {
                let request = ClaimRequest { code, device_name };
                server.post("/v1/pairing/claim", &request).await
            }
            Login::SetUp {
                code,
                login,
                password,
            } => {
                let request = SetupRequest {
                    code,
                    login,
                    password,
                    device_name,
                };
                // Its recovery key is asked for again when it is shown.
                server
                    .post::<SetupReply>("/v1/setup", &request)
                    .await
                    .map(|reply| reply.device)
            }
        }
        .map_err(refused)?;
        if login.server_id != info.server_id
            || known
                .as_ref()
                .is_some_and(|k| k.server_key != login.server_key)
        {
            return Err(other());
        }
        self.host
            .credentials
            .store_async(0, Slot::ServerToken, login.token.expose().to_owned())
            .await
            .map_err(ipc)?;
        let connection = Connection {
            url: origin(&url),
            fingerprint,
            server_id: login.server_id,
            server_key: login.server_key,
            device_id: login.device_id,
            login: login.login,
        };
        self.adopt(connection.clone()).await.map_err(ipc)?;
        self.set_live(|live| {
            if live.state == State::Connecting {
                live.state = State::Online;
            }
            live.recovery_key |= setting_up;
        });
        if let Some(old) = known.filter(|k| k.device_id != connection.device_id) {
            // Otherwise this device would be in the list twice.
            let path = format!("/v1/devices/{}", old.device_id);
            let _ = self.client()?.tell(reqwest::Method::DELETE, &path).await;
        }
        self.status().await.map_err(ipc)
    }

    async fn adopt(self: &Arc<Self>, connection: Connection) -> Result<()> {
        let core = self.core();
        let new_install = !self.is_copy() && core.list_accounts().await?.is_empty();
        connection.save(&core).await?;
        if !new_install {
            let _gate = self.gate.write().await;
            if let Some(link) = &self.engine().link {
                link.stop();
            }
            return self.install(core).await;
        }
        drop(core);
        // There is nothing to move: this becomes a copy right away.
        self.replace_engine(Between::Nothing, Some(SyncRole::Replica))
            .await?;
        let core = self.core();
        let arrived = async {
            loop {
                let rows: bool = core
                    .db
                    .read(|c| {
                        Ok(c.query_row(
                            "SELECT EXISTS (SELECT 1 FROM accounts)
                                AND EXISTS (SELECT 1 FROM app_settings WHERE key = 'settings')",
                            [],
                            |r| r.get(0),
                        )?)
                    })
                    .await
                    .unwrap_or(false);
                // A server without accounts is done after the first exchange.
                if rows || self.live.lock().unwrap().last_sync.is_some() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };
        // Later is fine too: they come by themselves.
        let _ = tokio::time::timeout(FIRST_ROWS, arrived).await;
        Ok(())
    }

    async fn disconnect(self: &Arc<Self>, keep_copy: bool) -> std::result::Result<(), String> {
        let _one = self.connecting.try_lock().map_err(|_| busy())?;
        if self.moving.lock().unwrap().is_some() {
            return Err(busy());
        }
        let engine = self.engine();
        let Some(link) = &engine.link else {
            return Ok(());
        };
        let copy = link.replica.clone();
        if let Some(replica) = copy.as_ref().filter(|_| keep_copy) {
            // What can still be had. Changes made here go up too, if they can.
            let _ = tokio::time::timeout(Duration::from_secs(60), replica.sync()).await;
        }
        let client = link.client.clone();
        let core = engine.core.clone();
        if copy.is_some() {
            let backup = remembered(&core, BACKUP).await.map_err(ipc)?;
            let between = match keep_copy {
                true => Between::Detach,
                false => Between::Erase,
            };
            self.replace_engine(between, None).await.map_err(ipc)?;
            if let Some(backup) = backup.filter(|_| !keep_copy)
                && let Err(e) = remember(&self.core(), BACKUP, backup).await
            {
                tracing::warn!("noting where the backup is: {e}");
            }
        } else {
            // Nothing was moved: all data here is this computer's own.
            Connection::forget(&core).await.map_err(ipc)?;
            let _gate = self.gate.write().await;
            link.stop();
            self.install(core).await.map_err(ipc)?;
        }
        // Without an answer the device stays in the list until it is removed.
        let leaving = client.tell(reqwest::Method::POST, "/v1/logout");
        let _ = tokio::time::timeout(Duration::from_secs(10), leaving).await;
        if let Err(e) = self
            .host
            .credentials
            .delete_async(0, Slot::ServerToken)
            .await
        {
            tracing::warn!("removing the server's token: {e}");
        }
        Ok(())
    }

    // ---------- moving ----------

    async fn preview(&self) -> Result<Value> {
        let core = self.core();
        let bundle = core.collect_move().await?.bundle;
        let settings = core.get_settings().await?;
        let marks = |kind: &str| {
            bundle
                .marks
                .iter()
                .filter(|m| {
                    use comail_protocol::moving::Mark;
                    match m.mark {
                        Mark::Snoozed { .. } => kind == "snoozed",
                        Mark::FollowUp { .. } => kind == "followUps",
                        _ => false,
                    }
                })
                .count()
        };
        let scheduled: Vec<_> = bundle
            .drafts
            .iter()
            .filter_map(|d| Some((d, d.scheduled.as_ref()?.send_at)))
            .collect();
        let counts = [
            ("accounts", bundle.accounts.len()),
            ("settings", bundle.settings.len()),
            ("labels", bundle.labels.len()),
            ("tabs", bundle.tabs.len()),
            ("snippets", bundle.snippets.len()),
            ("rules", settings.ai_automation_rules.len()),
            ("drafts", bundle.drafts.len() - scheduled.len()),
            ("scheduled", scheduled.len()),
            ("snoozed", marks("snoozed")),
            ("followUps", marks("followUps")),
        ];
        let mut soon: Vec<_> = scheduled
            .iter()
            .filter(|(_, at)| *at < now_ms() + SOON_MS)
            .map(|(draft, at)| {
                (
                    *at,
                    json!({
                        "draftId": draft.id,
                        "subject": draft.args.get("subject").and_then(Value::as_str).unwrap_or_default(),
                        "sendAt": at,
                    }),
                )
            })
            .collect();
        soon.sort_by_key(|(at, _)| *at);
        // Sign-ins move with their app registration, so only the ones that are
        // broken already have to be made again.
        let again: Vec<_> = core
            .list_accounts()
            .await?
            .into_iter()
            .map(|a| json!(a))
            .filter(|a| a["syncState"] == "needs_reauth")
            .map(
                |a| json!({ "accountId": a["id"], "email": a["email"], "provider": a["provider"] }),
            )
            .collect();
        let data_dir = self.data_dir.clone();
        let bytes = tokio::task::spawn_blocking(move || data_location::data_usage(&data_dir).bytes)
            .await
            .unwrap_or_default();
        Ok(json!({
            "counts": counts.map(|(kind, count)| json!({ "kind": kind, "count": count })),
            "signInAgain": again,
            "dueSoon": soon.into_iter().map(|(_, send)| send).collect::<Vec<_>>(),
            "backupPath": self.backup_dir(),
            "backupBytes": bytes,
        }))
    }

    /// Beside the data, so that nothing has to be copied.
    fn backup_dir(&self) -> PathBuf {
        let name = format!("Before server {}", chrono::Local::now().format("%Y-%m-%d"));
        let mut dir = self.data_dir.join(&name);
        let mut n = 2;
        while dir.exists() {
            dir = self.data_dir.join(format!("{name} ({n})"));
            n += 1;
        }
        dir
    }

    fn tell_progress(&self, progress: Progress) {
        *self.progress.lock().unwrap() = progress.clone();
        (self.host.emit)("server:move:progress", json!(progress));
    }

    fn begin_moving(self: &Arc<Self>, resume: bool) {
        let wish = Arc::new(Wish::default());
        *self.moving.lock().unwrap() = Some(Moving {
            wish: wish.clone(),
            handed_over: false,
        });
        *self.progress.lock().unwrap() = Progress {
            phase: match resume {
                true => Phase::Switching,
                false => Phase::Pausing,
            },
            can_cancel: !resume,
            ..Progress::default()
        };
        let session = self.clone();
        let mover = tokio::spawn(async move {
            let last = session.carry_out_move(&wish, resume).await;
            *session.moving.lock().unwrap() = None;
            if let Some(last) = last {
                session.tell_progress(last);
            }
            session.tell_status().await;
        });
        *self.mover.lock().unwrap() = Some(mover);
    }

    /// The last thing to tell the person, or `None` when there was no move.
    async fn carry_out_move(self: &Arc<Self>, wish: &Wish, resume: bool) -> Option<Progress> {
        let failed = |error: Problem| Progress {
            phase: Phase::Failed,
            error: Some(error),
            ..Progress::default()
        };
        let engine = self.engine();
        let client = engine.link.as_ref()?.client.clone();
        let core = engine.core.clone();
        drop(engine);
        let report = |progress| self.tell_progress(progress);
        let mover = Mover::new(
            &core,
            &*client,
            self.host.device_name.clone(),
            wish,
            &self.changes,
            &report,
        );
        let (end, still) = match resume {
            false => mover.run().await,
            true => match mover.resume().await {
                Ok(found) => found?,
                Err(e) => {
                    return Some(failed(Problem {
                        code: e.code().into(),
                        message: e.to_string(),
                    }));
                }
            },
        };
        match end {
            End::Failed(problem) => Some(failed(problem)),
            End::Cancelled => Some(Progress {
                phase: Phase::Cancelled,
                ..Progress::default()
            }),
            End::Moved => {
                if let Some(moving) = &mut *self.moving.lock().unwrap() {
                    moving.handed_over = true;
                }
                let backup = self.change_over(client.clone(), still).await;
                Some(Progress {
                    phase: Phase::Done,
                    backup_path: Some(backup.to_string_lossy().into_owned()),
                    ..Progress::default()
                })
            }
        }
    }

    /// The server owns the data and does the sending. This has to succeed in the
    /// end, also after a restart; until then this computer sends nothing.
    async fn change_over(
        self: &Arc<Self>,
        client: Arc<Client>,
        mut still: Option<Still<'_>>,
    ) -> PathBuf {
        let start = |paths| (self.host.start)(paths, SyncRole::Replica);
        let start: StartCopy<'_> = &start;
        let mut wait = Duration::from_secs(2);
        loop {
            let old = self.core();
            let backup = self.backup_dir();
            let built = match Connection::load(&old).await {
                Ok(Some(connection)) => {
                    let data_dir = &self.data_dir;
                    build_copy(&old, data_dir, &backup, &connection, client.clone(), start).await
                }
                Ok(None) => Err(CoreError::Other("the connection is gone".into()).into()),
                Err(e) => Err(e.into()),
            };
            drop(old);
            let changed = match built {
                Ok(()) => self
                    .replace_engine(Between::Switch(backup.clone()), None)
                    .await
                    .map_err(SyncError::from),
                Err(e) => Err(e),
            };
            if self.is_copy() {
                if let Err(e) = self.core().forget_noted().await {
                    tracing::warn!("removing passwords this device no longer needs: {e}");
                }
                return backup;
            }
            let why = match changed {
                Err(e) => e.to_ipc_json(),
                Ok(()) => String::new(),
            };
            tracing::warn!("changing over to the server has to be tried again: {why}");
            // The person can read and write meanwhile. New drafts come along.
            drop(still.take());
            self.tell_progress(Progress {
                phase: Phase::Switching,
                error: Some(Problem {
                    code: "unreachable".into(),
                    message: why,
                }),
                ..Progress::default()
            });
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(Duration::from_secs(60));
            still = Some(self.changes.write().await);
        }
    }
}

fn busy() -> String {
    fail("busy", "something else is still running")
}

/// Whatever was interrupted in the folder is finished first, then the engine
/// starts in the role its database has.
async fn start_engine(host: &Host, data_dir: &Path) -> Result<Core> {
    data_location::finish_swap(data_dir)?;
    let paths = Paths::at(data_dir.to_owned());
    let role = match Db::role(&paths.db_file(), host.db)? {
        Some(Role::Replica) => SyncRole::Replica,
        _ => SyncRole::Standalone,
    };
    (host.start)(paths, role).await
}

fn write_key(path: &Path, key: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    writeln!(file, "Slim Email recovery key\n\n{key}\n")?;
    file.sync_all()
}
