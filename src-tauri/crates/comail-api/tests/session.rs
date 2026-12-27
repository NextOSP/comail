//! An app and its server over real HTTP on this machine: connecting, moving,
//! finding the server again and leaving it.
#![cfg(feature = "client")]

mod support;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use comail_api::moving::MoveTransport;
use comail_api::replica::{Transport, TransportError};
use comail_api::session::{Host, Session};
use comail_core::accounts::credentials::Credentials;
use comail_core::oauth::loopback::Loopback;
use comail_core::{Core, SyncRole};
use comail_protocol::blob::BlobId;
use comail_protocol::connect::{ConnectLink, LinkKind, RecoveryKey};
use comail_protocol::error::{ApiError, ErrorCode};
use comail_protocol::prove::{Proof, ProofRequest, signed_bytes};
use comail_protocol::secret::Secret;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::*;

const PASSWORD: &str = "a good long password";

/// The HTTP side of a server, reduced to what an app asks for.
struct Web {
    near: Arc<Near>,
    url: String,
    /// Seed of the key it proves itself with.
    key: u8,
    down: AtomicBool,
    tokens: Mutex<Vec<String>>,
    recovery: AtomicBool,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Web {
    async fn start(near: Arc<Near>, key: u8) -> Arc<Web> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let web = Arc::new(Web {
            near,
            url: format!("http://{}", listener.local_addr().unwrap()),
            key,
            down: AtomicBool::new(false),
            tokens: Default::default(),
            recovery: AtomicBool::new(true),
        });
        let app = axum::Router::new().fallback(handle).with_state(web.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });
        web
    }

    fn signer(&self) -> Ed25519KeyPair {
        Ed25519KeyPair::from_seed_unchecked(&[self.key; 32]).unwrap()
    }

    fn device(&self) -> Value {
        let mut tokens = self.tokens.lock().unwrap();
        let token = format!("token-{}-{}", self.url, tokens.len());
        tokens.push(token.clone());
        json!({ "deviceId": format!("device-{}", tokens.len()), "serverId": self.near.id,
                "serverKey": hex(self.signer().public_key().as_ref()), "login": "me",
                "token": token })
    }

    fn link(&self) -> String {
        ConnectLink {
            kind: LinkKind::Pair,
            url: self.url.clone(),
            server_id: Some(self.near.id.clone()),
            code: Secret::new("pair-code"),
            fingerprint: None,
        }
        .to_link()
    }
}

fn no(code: ErrorCode) -> Response {
    let status = StatusCode::from_u16(code.status()).unwrap();
    (status, axum::Json(ApiError::new(code, "no"))).into_response()
}

fn yes(value: impl Serialize) -> Response {
    axum::Json(value).into_response()
}

fn told<T: Serialize>(result: Result<T, TransportError>) -> Response {
    match result {
        Ok(value) => yes(value),
        Err(TransportError::Refused(e)) => no(e.code),
        // As a proxy says it whose server is gone.
        Err(_) => StatusCode::BAD_GATEWAY.into_response(),
    }
}

async fn handle(
    State(web): State<Arc<Web>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if web.down.load(Ordering::SeqCst) {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    let near = &web.near;
    let json: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let path: Vec<&str> = uri.path().split('/').skip(2).collect();
    match path[..] {
        ["info"] => return yes(info(&near.id, false)),
        ["prove"] => {
            let request: ProofRequest = serde_json::from_value(json).unwrap();
            let signed = signed_bytes(&request.challenge, &near.id, None, &web.url);
            return yes(Proof {
                server_id: near.id.clone(),
                fingerprint: None,
                url: web.url.clone(),
                signature: hex(web.signer().sign(&signed).as_ref()),
            });
        }
        ["login"] if json["password"] == PASSWORD => return yes(web.device()),
        ["login"] => return no(ErrorCode::WrongLogin),
        ["pairing", "claim"] if json["code"] == "pair-code" => return yes(web.device()),
        ["pairing", "claim"] => return no(ErrorCode::WrongCode),
        _ => {}
    }
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default()
        .to_owned();
    if !web.tokens.lock().unwrap().contains(&token) {
        return no(ErrorCode::Unauthorized);
    }
    if headers[comail_protocol::SERVER_HEADER] != near.id.as_str() {
        return no(ErrorCode::OtherServer);
    }
    let query = |name: &str| {
        uri.query().unwrap_or_default().split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            (key == name).then(|| value.to_owned())
        })
    };
    match (method.as_str(), &path[..]) {
        ("GET", ["devices"]) => yes(json!([{ "id": "device-1", "name": "Desk", "createdAt": 1,
                                             "lastSeen": 1, "current": true }])),
        ("DELETE", ["devices", _]) => StatusCode::NO_CONTENT.into_response(),
        ("POST", ["logout"]) => {
            web.tokens.lock().unwrap().retain(|t| *t != token);
            StatusCode::NO_CONTENT.into_response()
        }
        ("GET", ["recovery-key"]) if web.recovery.load(Ordering::SeqCst) => {
            yes(json!({ "recoveryKey": RecoveryKey::from_bytes([3; 32]) }))
        }
        ("GET", ["recovery-key"]) => no(ErrorCode::NotFound),
        ("POST", ["recovery-key", "confirm"]) => {
            web.recovery.store(false, Ordering::SeqCst);
            StatusCode::NO_CONTENT.into_response()
        }
        ("GET", ["sync"]) => {
            let cursor = query("cursor").and_then(|c| c.parse().ok());
            told(near.sync(query("epoch").as_deref(), cursor, None).await)
        }
        ("POST", ["ops"]) => told(near.ops(&serde_json::from_value(json).unwrap()).await),
        ("PUT", ["blobs", id]) => {
            let id = BlobId::parse(id).unwrap();
            match near.put_file(&id, body.to_vec()).await {
                Ok(()) => StatusCode::NO_CONTENT.into_response(),
                Err(e) => told::<()>(Err(e)),
            }
        }
        ("GET", ["blobs", id]) => {
            let bytes = near.get_blob(&BlobId::parse(id).unwrap()).await;
            bytes.unwrap().into_response()
        }
        ("POST", ["move"]) => told(near.begin(&serde_json::from_value(json).unwrap()).await),
        ("GET", ["move", id]) => told(near.status(id).await),
        ("PUT", ["move", id, "bundle"]) => told(
            near.bundle(id, &serde_json::from_value(json).unwrap())
                .await,
        ),
        ("PUT", ["move", id, "secrets"]) => told(
            near.secrets(id, &serde_json::from_value(json).unwrap())
                .await,
        ),
        ("POST", ["move", id, "commit"]) => told(
            near.commit(id, &serde_json::from_value(json).unwrap())
                .await,
        ),
        ("POST", ["move", id, "cancel"]) => told(near.cancel(id).await),
        ("POST", ["move", id, "abandon"]) => told(near.abandon(id).await),
        _ => no(ErrorCode::NotFound),
    }
}

/// The app on one computer.
struct App {
    session: Arc<Session>,
    events: Arc<Mutex<Vec<(String, Value)>>>,
}

impl App {
    async fn start(dir: &Path, keychain: &Keychain) -> App {
        let events: Arc<Mutex<Vec<(String, Value)>>> = Default::default();
        let (heard, used) = (events.clone(), keychain.clone());
        let host = Host {
            start: Box::new(move |paths, role| {
                Box::pin(Core::start_with(paths, options(&used, role)))
            }),
            db: Default::default(),
            credentials: Credentials::new(keychain.clone()),
            redirects: Arc::new(Loopback),
            device_name: "Desk".into(),
            attach: Box::new(|_| Box::new(())),
            emit: Box::new(move |name, value| heard.lock().unwrap().push((name.into(), value))),
            body_days: None,
        };
        App {
            session: Session::start(PathBuf::from(dir), host).await.unwrap(),
            events,
        }
    }

    async fn call(&self, command: &str, args: Value) -> Result<Value, String> {
        self.session
            .dispatch(command, &args, Box::new(|_| {}))
            .await
            .map(|text| serde_json::from_str(&text).unwrap())
            .map_err(|text| {
                let error: Value = serde_json::from_str(&text).unwrap();
                assert!(!text.contains(PASSWORD));
                error["code"].as_str().unwrap().to_owned()
            })
    }

    async fn sign_in(&self, web: &Web) -> Result<Value, String> {
        let args = json!({ "url": web.url, "fingerprint": null, "login": "me",
                           "password": PASSWORD });
        self.call("server_connect", args).await
    }

    async fn status(&self) -> Value {
        self.call("server_status", json!({})).await.unwrap()
    }

    /// Ask until the answer is as wanted.
    async fn until(&self, command: &str, wanted: impl Fn(&Value) -> bool) -> Value {
        let mut last = Value::Null;
        for _ in 0..600 {
            last = self.call(command, json!({})).await.unwrap();
            if wanted(&last) {
                return last;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{command} stays {last}");
    }

    async fn move_there(&self) {
        self.call("server_move_start", json!({})).await.unwrap();
        self.until("server_move_progress", |p| p["phase"] == "done")
            .await;
    }

    async fn queue(&self, subject: &str) {
        let saved = self
            .call("save_draft", draft(subject, json!([])))
            .await
            .unwrap();
        let at = comail_core::models::now_ms() + DAY;
        let args = json!({ "args": { "draftId": saved["draftId"], "sendAt": at } });
        self.call("queue_send", args).await.unwrap();
    }
}

struct World {
    dir: tempfile::TempDir,
    keychain: Keychain,
    web: Arc<Web>,
}

impl World {
    fn data(&self) -> PathBuf {
        self.dir.path().join("computer")
    }
}

/// A server, and a computer with its own mail that isn't running yet.
async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let keychain = Keychain::default();
    stop(computer(&dir.path().join("computer"), &keychain).await).await;
    let near = Near::new(&dir.path().join("server"), &Keychain::default()).await;
    World {
        web: Web::start(near, 1).await,
        dir,
        keychain,
    }
}

/// The same with the computer's mail moved.
async fn moved() -> (World, App) {
    let w = world().await;
    let app = App::start(&w.data(), &w.keychain).await;
    app.sign_in(&w.web).await.unwrap();
    app.move_there().await;
    (w, app)
}

#[tokio::test(flavor = "multi_thread")]
async fn connecting_leaves_the_computer_sending_until_it_moves() {
    let w = world().await;
    let app = App::start(&w.data(), &w.keychain).await;
    assert_eq!(app.status().await["state"], "off");
    let status = app.sign_in(&w.web).await.unwrap();
    assert_eq!(
        (&status["state"], &status["moved"]),
        (&json!("online"), &json!(false))
    );
    assert_eq!(will_send(&app.session.core()).await, ["scheduled"]);
    let preview = app.call("server_move_preview", json!({})).await.unwrap();
    let count = |kind: &str| {
        let counts = preview["counts"].as_array().unwrap();
        counts.iter().find(|c| c["kind"] == kind).unwrap()["count"].clone()
    };
    assert_eq!((count("drafts"), count("scheduled")), (json!(1), json!(1)));

    app.move_there().await;
    let status = app.status().await;
    assert_eq!(status["moved"], true);
    let backup = PathBuf::from(status["backupPath"].as_str().unwrap());
    assert!(backup.join("comail.db").is_file());
    assert_eq!(will_send(w.web.near.core()).await, ["scheduled"]);
    assert!(!w.keychain.holds("mail password"));
    let progress: Vec<Value> = app
        .events
        .lock()
        .unwrap()
        .iter()
        .filter(|(name, _)| name == "server:move:progress")
        .map(|(_, value)| value["phase"].clone())
        .collect();
    assert_eq!(progress.last().unwrap(), "done");
    assert_eq!(
        app.call("server_move_start", json!({})).await.unwrap_err(),
        "busy"
    );

    // From now on changes made here reach the server, also after a restart.
    app.queue("from the copy").await;
    app.until("server_status", |s| s["waitingChanges"] == 0)
        .await;
    app.session.stop().await;
    let app = App::start(&w.data(), &w.keychain).await;
    assert_eq!(app.status().await["moved"], true);
    app.until("server_status", |s| s["state"] == "online").await;
    assert_eq!(
        will_send(w.web.near.core()).await,
        ["from the copy", "scheduled"]
    );
    app.session.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_keeps_how_this_computer_looks_and_what_ai_clients_may_do() {
    let w = world().await;
    let app = App::start(&w.data(), &w.keychain).await;
    let mut settings = app.call("get_settings", json!({})).await.unwrap();
    settings["inboxUi"] = json!("avatar");
    settings["zoomPercent"] = json!(110);
    settings["mcpAllowSend"] = json!(true);
    settings["voiceProfile"] = json!("short and warm");
    app.call("set_settings", json!({ "settings": settings }))
        .await
        .unwrap();
    app.sign_in(&w.web).await.unwrap();
    app.move_there().await;
    let own = |s: &Value| json!([s["inboxUi"], s["zoomPercent"], s["mcpAllowSend"]]);
    let now = app.call("get_settings", json!({})).await.unwrap();
    assert_eq!(own(&now), json!(["avatar", 110, true]));
    assert_eq!(now["voiceProfile"], "short and warm");

    // As 0.2.72 left it: the settings only in the backup, one chosen again since.
    app.session
        .core()
        .db
        .write(|c| {
            c.execute_batch(
                "DELETE FROM app_settings WHERE key = 'device_settings_kept';
                 UPDATE app_settings SET value = json_set(json_remove(value, '$.mcpAllowSend'),
                     '$.inboxUi', 'classic', '$.zoomPercent', 125) WHERE key = 'settings';",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    app.session.stop().await;
    let app = App::start(&w.data(), &w.keychain).await;
    let now = app.call("get_settings", json!({})).await.unwrap();
    assert_eq!(own(&now), json!(["avatar", 125, true]));
    app.session.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_install_needs_no_move() {
    let (w, first) = moved().await;
    let keychain = Keychain::default();
    let dir = w.dir.path().join("new computer");
    let app = App::start(&dir, &keychain).await;
    let link = json!({ "link": w.web.link() });
    let status = app.call("server_connect_link", link).await.unwrap();
    assert_eq!(status["moved"], true);
    let accounts = app.call("list_accounts", json!({})).await.unwrap();
    assert_eq!(accounts[0]["email"], "me@test.dev");
    // Only the login of this device, no mail password.
    assert_eq!(keychain.names(), ["0:server_token"]);
    // The other computer is still connected.
    first.queue("from the first").await;
    first
        .until("server_status", |s| {
            s["waitingChanges"] == 0 && s["state"] == "online"
        })
        .await;
    app.session.stop().await;
    first.session.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_kept_of_a_refused_connection() {
    let w = world().await;
    let app = App::start(&w.data(), &w.keychain).await;
    let before = w.keychain.names();
    let try_with = async |url: &str, password: &str| {
        let args = json!({ "url": url, "fingerprint": null, "login": "me", "password": password });
        app.call("server_connect", args).await.unwrap_err()
    };
    assert_eq!(try_with(&w.web.url, "wrong").await, "wrong_login");
    assert_eq!(
        try_with("http://mail.example", PASSWORD).await,
        "insecure_address"
    );
    assert_eq!(try_with("::", PASSWORD).await, "bad_address");
    // A fingerprint that can't be read must not mean "no fingerprint".
    let args = json!({ "url": w.web.url, "fingerprint": "12", "login": "me",
                       "password": PASSWORD });
    assert_eq!(
        app.call("server_connect", args).await.unwrap_err(),
        "bad_address"
    );
    w.web.down.store(true, Ordering::SeqCst);
    assert_eq!(try_with(&w.web.url, PASSWORD).await, "unreachable");
    assert_eq!(app.status().await["state"], "off");
    assert_eq!(w.keychain.names(), before);
    assert_eq!(will_send(&app.session.core()).await, ["scheduled"]);
    app.session.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_move_leaves_the_app_as_it_was() {
    let w = world().await;
    let app = App::start(&w.data(), &w.keychain).await;
    app.sign_in(&w.web).await.unwrap();
    w.web
        .near
        .fail("bundle", Fault::Refused(ErrorCode::StorageFull));
    app.call("server_move_start", json!({})).await.unwrap();
    let end = app
        .until("server_move_progress", |p| p["phase"] == "failed")
        .await;
    assert_eq!(end["error"]["code"], "storage_full");
    assert_eq!(will_send(&app.session.core()).await, ["scheduled"]);
    assert_eq!(app.status().await["moved"], false);
    app.move_there().await;
    app.session.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_confirmation_is_settled_after_a_restart() {
    let w = world().await;
    let app = App::start(&w.data(), &w.keychain).await;
    app.sign_in(&w.web).await.unwrap();
    for _ in 0..1000 {
        w.web.near.fail("commit", Fault::AnswerLost);
    }
    app.call("server_move_start", json!({})).await.unwrap();
    let waiting = |p: &Value| p["phase"] == "switching" && p["error"]["code"] == "unreachable";
    let progress = app.until("server_move_progress", waiting).await;
    assert_eq!(progress["held"][0]["subject"], "scheduled");
    for command in ["server_move_cancel", "server_move_start"] {
        assert_eq!(app.call(command, json!({})).await.unwrap_err(), "busy");
    }
    let leave = json!({ "keepCopy": true });
    assert_eq!(
        app.call("server_disconnect", leave).await.unwrap_err(),
        "busy"
    );
    app.session.stop().await;

    let app = App::start(&w.data(), &w.keychain).await;
    app.until("server_move_progress", waiting).await;
    assert!(will_send(&app.session.core()).await.is_empty());
    w.web.near.faults.lock().unwrap().clear();
    app.until("server_move_progress", |p| p["phase"] == "done")
        .await;
    assert_eq!(will_send(w.web.near.core()).await, ["scheduled"]);
    app.session.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn giving_up_works_only_while_the_answer_is_missing() {
    let w = world().await;
    let app = App::start(&w.data(), &w.keychain).await;
    app.sign_in(&w.web).await.unwrap();
    assert_eq!(
        app.call("server_move_give_up", json!({}))
            .await
            .unwrap_err(),
        "busy"
    );
    for _ in 0..1000 {
        w.web.near.fail("commit", Fault::AnswerLost);
    }
    app.call("server_move_start", json!({})).await.unwrap();
    app.until("server_move_progress", |p| !p["error"].is_null())
        .await;
    app.call("server_move_give_up", json!({})).await.unwrap();
    let end = app
        .until("server_move_progress", |p| p["phase"] == "failed")
        .await;
    assert_eq!(end["error"]["code"], "gave_up");
    assert!(will_send(&app.session.core()).await.is_empty());
    assert_eq!(app.status().await["moved"], false);
    app.session.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_is_found_again_at_a_new_address() {
    let (w, app) = moved().await;
    w.web.down.store(true, Ordering::SeqCst);
    app.queue("written offline").await;
    app.until("server_status", |s| s["state"] == "offline")
        .await;
    assert!(app.status().await["waitingChanges"].as_i64().unwrap() > 0);

    // A different server, and one with the right id that can't prove it.
    let other = Near::new(&w.dir.path().join("other"), &Keychain::default()).await;
    let mut other = Arc::into_inner(other).unwrap();
    other.id = "someone else's".into();
    let other = Web::start(Arc::new(other), 1).await;
    assert_eq!(app.sign_in(&other).await.unwrap_err(), "other_server");
    let rebuilt = Web::start(w.web.near.clone(), 2).await;
    assert_eq!(app.sign_in(&rebuilt).await.unwrap_err(), "server_unproven");
    for wrong in [&other, &rebuilt] {
        assert!(wrong.tokens.lock().unwrap().is_empty(), "it got a login");
    }
    let status = app.status().await;
    assert_eq!(status["url"], w.web.url);
    assert!(status["waitingChanges"].as_i64().unwrap() > 0);

    let again = Web::start(w.web.near.clone(), 1).await;
    app.sign_in(&again).await.unwrap();
    app.until("server_status", |s| s["waitingChanges"] == 0)
        .await;
    assert_eq!(app.status().await["url"], again.url);
    assert_eq!(
        will_send(w.web.near.core()).await,
        ["scheduled", "written offline"]
    );
    app.session.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_device_keeps_its_changes_and_signs_in_again() {
    let (w, app) = moved().await;
    w.web.tokens.lock().unwrap().clear();
    app.queue("written meanwhile").await;
    app.until("server_status", |s| s["state"] == "signed_out")
        .await;
    assert_eq!(
        app.call("server_devices", json!({})).await.unwrap_err(),
        "signed_out"
    );
    app.sign_in(&w.web).await.unwrap();
    app.until("server_status", |s| s["waitingChanges"] == 0)
        .await;
    assert_eq!(
        will_send(w.web.near.core()).await,
        ["scheduled", "written meanwhile"]
    );
    app.session.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn leaving_with_a_waiting_message_shows_it_as_not_sent() {
    let (w, app) = moved().await;
    w.web.down.store(true, Ordering::SeqCst);
    app.queue("never left").await;
    app.call("server_disconnect", json!({ "keepCopy": true }))
        .await
        .unwrap();
    for restarted in [false, true] {
        let core = app.session.core();
        if restarted {
            app.session.stop().await;
        }
        let app = match restarted {
            true => App::start(&w.data(), &w.keychain).await,
            false => App {
                session: app.session.clone(),
                events: app.events.clone(),
            },
        };
        drop(core);
        let core = app.session.core();
        let status = app.status().await;
        assert_eq!(
            (&status["state"], &status["moved"]),
            (&json!("off"), &json!(false))
        );
        assert!(status["backupPath"].is_string());
        assert!(
            will_send(&core).await.is_empty(),
            "nothing goes out by itself"
        );
        assert_eq!(
            subjects(&core).await,
            ["never left", "scheduled", "with a file"]
        );
        let why: Vec<(String, String)> = core
            .db
            .read(|c| {
                Ok(c.prepare(
                    "SELECT m.subject, a.left_as FROM pending_actions a
                     JOIN messages m ON m.id = a.message_id ORDER BY 1",
                )?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?)
            })
            .await
            .unwrap();
        let expected = [("never left", "not_sent"), ("scheduled", "server")];
        assert_eq!(why, expected.map(|(a, b)| (a.to_owned(), b.to_owned())));
        // The draft's file is here too, though the server is gone.
        assert_eq!(core.missing_draft_files().await.unwrap(), []);
        let accounts = app.call("list_accounts", json!({})).await.unwrap();
        assert_eq!(accounts[0]["syncState"], "needs_reauth");
        assert!(w.keychain.names().is_empty());
        if restarted {
            app.session.stop().await;
        }
    }
    // The server still has what it accepted.
    assert_eq!(will_send(w.web.near.core()).await, ["scheduled"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn leaving_without_a_copy_keeps_only_the_backup() {
    let (w, app) = moved().await;
    let backup = app.status().await["backupPath"].clone();
    app.call("server_disconnect", json!({ "keepCopy": false }))
        .await
        .unwrap();
    assert_eq!(
        app.call("list_accounts", json!({})).await.unwrap(),
        json!([])
    );
    assert_eq!(app.status().await["backupPath"], backup);
    assert!(
        Path::new(backup.as_str().unwrap())
            .join("comail.db")
            .is_file()
    );
    assert!(w.web.tokens.lock().unwrap().is_empty(), "still signed in");
    app.session.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn leaving_before_a_move_never_deletes_the_computers_own_mail() {
    let w = world().await;
    let app = App::start(&w.data(), &w.keychain).await;
    app.sign_in(&w.web).await.unwrap();
    app.call("server_disconnect", json!({ "keepCopy": false }))
        .await
        .unwrap();
    assert_eq!(will_send(&app.session.core()).await, ["scheduled"]);
    assert!(w.keychain.holds("mail password"));
    assert_eq!(app.status().await["state"], "off");
    app.session.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_recovery_key_is_shown_until_it_is_kept() {
    let w = world().await;
    let app = App::start(&w.data(), &w.keychain).await;
    app.sign_in(&w.web).await.unwrap();
    app.until("server_status", |s| s["recoveryKeyPending"] == true)
        .await;
    let key = app.call("server_recovery_key", json!({})).await.unwrap();
    let file = w.dir.path().join("key.txt");
    app.call("server_recovery_key_save", json!({ "path": file }))
        .await
        .unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains(key.as_str().unwrap()));
    let status = app.call("server_recovery_key_confirm", json!({})).await;
    assert_eq!(status.unwrap()["recoveryKeyPending"], false);
    let gone = app.call("server_recovery_key", json!({})).await.unwrap();
    assert_eq!(gone, Value::Null);
    // An id that would lead somewhere else.
    let odd = json!({ "id": "../move" });
    assert_eq!(
        app.call("server_revoke_device", odd).await.unwrap_err(),
        "not_found"
    );
    let host = app.call("server_host_status", json!({})).await.unwrap();
    assert_eq!(host["supported"], false);
    assert_eq!(host["installCommands"][0]["method"], "docker");
    app.session.stop().await;
}

/// What a copy must refuse, since the server would never hear of it.
#[tokio::test(flavor = "multi_thread")]
async fn settings_are_not_imported_into_a_copy() {
    let (_w, app) = moved().await;
    let args = json!({ "path": "/none", "password": null, "includeSecrets": false });
    assert_eq!(
        app.call("import_settings", args).await.unwrap_err(),
        "not_on_copy"
    );
    assert_eq!(
        comail_core::db::Db::role(
            &comail_core::config::Paths::at(_w.data()).db_file(),
            Default::default()
        )
        .unwrap()
        .map(|_| SyncRole::Replica),
        Some(SyncRole::Replica)
    );
    app.session.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_choice_to_track_moves_along_and_an_old_server_is_named() {
    let w = world().await;
    let app = App::start(&w.data(), &w.keychain).await;
    let status = app.call("open_tracking_status", json!({})).await.unwrap();
    assert_eq!(status["reason"], "no_server");
    let mut args = draft("tracked", json!([]));
    args["args"]["trackOpens"] = json!(true);
    app.call("save_draft", args).await.unwrap();
    app.sign_in(&w.web).await.unwrap();
    app.move_there().await;
    let chosen = "SELECT COUNT(*) FROM drafts_meta d JOIN messages m ON m.id = d.message_id
                  WHERE d.track_opens = 1 AND m.subject = 'tracked'";
    assert_eq!(number(w.web.near.core(), chosen).await, 1);
    // This one was started without an address and doesn't answer the check.
    let status = app.call("open_tracking_status", json!({})).await.unwrap();
    assert_eq!(status["reason"], "no_address");
    assert_eq!(
        app.call("server_opens_check", json!({})).await.unwrap_err(),
        "server_too_old"
    );
    app.session.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn coming_back_reaches_the_server_without_waiting() {
    let (w, app) = moved().await;
    app.until("server_status", |s| s["state"] == "online").await;
    w.web.down.store(true, Ordering::SeqCst);
    app.queue("while away").await;
    app.until("server_status", |s| s["state"] == "offline")
        .await;
    // By now it only tries again every 16 seconds or less often.
    tokio::time::sleep(Duration::from_secs(15)).await;
    w.web.down.store(false, Ordering::SeqCst);
    app.session.resumed();
    let began = std::time::Instant::now();
    app.until("server_status", |s| s["waitingChanges"] == 0)
        .await;
    assert!(began.elapsed() < Duration::from_secs(8));
    app.session.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn other_parts_of_the_app_ask_with_its_sign_in() {
    let (w, app) = moved().await;
    let session = &app.session;
    let status = app.status().await;
    assert_eq!(status["serverId"], w.web.near.id.as_str());
    // The key it proves itself with, as the login gave it.
    assert!(status["serverKey"].as_str().is_some_and(|k| k.len() == 64));
    assert_eq!(session.is_same_server().await, Ok(true));
    let devices = session.request("GET", "/v1/devices", None).await.unwrap();
    assert_eq!(devices[0]["current"], true);
    let body = json!({});
    assert_eq!(
        session
            .request("POST", "/v1/recovery-key/confirm", Some(&body))
            .await,
        Ok(Value::Null)
    );
    let refused = session.request("GET", "/v1/nothing", None).await;
    assert!(refused.unwrap_err().contains("not_found"));
    app.call("server_disconnect", json!({ "keepCopy": false }))
        .await
        .unwrap();
    let status = app.status().await;
    assert_eq!(status["serverId"], Value::Null);
    assert_eq!(status["serverKey"], Value::Null);
    let after = session.request("GET", "/v1/devices", None).await;
    assert!(after.unwrap_err().contains("signed_out"));
    app.session.stop().await;
}
