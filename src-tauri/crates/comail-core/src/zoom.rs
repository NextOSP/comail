//! Zoom meetings: create, change and delete them on the person's own Zoom
//! account. Sign-in goes through the official Slim Email app once it is
//! registered, or through an app the person registered (see
//! docs/oauth-setup.md). Tokens belong to the app that asked for them.
//!
//! The host's `start_url` signs whoever opens it in as the host. It is never
//! read, stored or logged; only the guests' `join_url` leaves this module.

use std::sync::Arc;

use base64::Engine;
use rusqlite::OptionalExtension;
use sha2::Digest;
use tokio::sync::Mutex;

use crate::accounts::credentials::{Credentials, Slot};
use crate::db::Db;
use crate::error::{CoreError, Result};
use crate::models::{ZoomStatus, now_ms};
use crate::oauth::loopback::{PendingRedirect, RedirectListener};

/// Zoom compares redirect addresses with the ones entered in the app, so this
/// one is fixed for people to copy.
pub const REDIRECT_PORT: u16 = 47823;
/// Holds the client ID of the app the saved sign-in belongs to.
const CONNECTED_KEY: &str = "zoom_connected";
/// The public client ID of the official Slim Email app on Zoom, for the
/// one-click connection. Never add a client secret: nothing in a desktop app
/// stays secret. This is the development ID, which only works for the Zoom
/// account that registered the app: put the production one here once Zoom has
/// approved it. `COMAIL_ZOOM_CLIENT_ID` overrides it for testing.
const DEFAULT_CLIENT_ID: Option<&str> = Some("fYSXMxW1SwKGXLYK8BEj0g");
const MAX_MINUTES: i64 = 24 * 60;

pub fn redirect_uri() -> String {
    format!("http://127.0.0.1:{REDIRECT_PORT}/")
}

#[derive(Clone)]
struct Endpoints {
    authorize: String,
    token: String,
    api: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            authorize: "https://zoom.us/oauth/authorize".into(),
            token: "https://zoom.us/oauth/token".into(),
            api: "https://api.zoom.us/v2".into(),
        }
    }
}

/// Where the refresh token lives.
#[derive(Clone)]
enum Vault {
    Store(Credentials),
    #[cfg(test)]
    Memory(Arc<std::sync::Mutex<Option<String>>>),
}

impl Vault {
    async fn load(&self) -> Result<String> {
        match self {
            Vault::Store(store) => store.load_async(0, Slot::ZoomRefreshToken).await,
            #[cfg(test)]
            Vault::Memory(m) => m
                .lock()
                .unwrap()
                .clone()
                .ok_or_else(|| CoreError::Auth("no stored credential".into())),
        }
    }
    async fn store(&self, token: String) -> Result<()> {
        match self {
            Vault::Store(store) => store.store_async(0, Slot::ZoomRefreshToken, token).await,
            #[cfg(test)]
            Vault::Memory(m) => {
                *m.lock().unwrap() = Some(token);
                Ok(())
            }
        }
    }
    async fn clear(&self) -> Result<()> {
        match self {
            Vault::Store(store) => store.delete_async(0, Slot::ZoomRefreshToken).await,
            #[cfg(test)]
            Vault::Memory(m) => {
                *m.lock().unwrap() = None;
                Ok(())
            }
        }
    }
}

struct Access {
    app_id: String,
    token: String,
    expires_at_ms: i64,
}

#[derive(Clone)]
pub struct Zoom {
    db: Db,
    endpoints: Endpoints,
    vault: Vault,
    redirects: Arc<dyn RedirectListener>,
    /// The official app's client ID, if there is one.
    built_in: Option<String>,
    /// Held across a refresh: Zoom replaces the refresh token each time, so
    /// two refreshes at once would leave the older one saved.
    access: Arc<Mutex<Option<Access>>>,
}

/// The app the saved sign-in belongs to.
pub(crate) fn signed_in_app(conn: &rusqlite::Connection) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            [CONNECTED_KEY],
            |r| r.get(0),
        )
        .optional()?)
}

pub(crate) fn set_signed_in_app(conn: &rusqlite::Connection, app: Option<&str>) -> Result<()> {
    match app {
        Some(app) => conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [CONNECTED_KEY, app],
        )?,
        None => conn.execute("DELETE FROM app_settings WHERE key = ?1", [CONNECTED_KEY])?,
    };
    Ok(())
}

pub struct MeetingDetails<'a> {
    pub topic: &'a str,
    pub agenda: Option<&'a str>,
    pub start_ms: i64,
    pub end_ms: i64,
}

#[derive(Debug, Clone)]
pub struct Meeting {
    pub id: String,
    pub join_url: String,
}

#[derive(serde::Deserialize)]
struct TokenAnswer {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<i64>,
}

fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent("slim-email/1")
        .timeout(std::time::Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| CoreError::Network(format!("zoom http client: {e}")))
}

/// Why no meeting came back from [`Zoom::create_meeting_once`].
#[derive(Debug)]
pub enum NoMeeting {
    /// Zoom made none.
    NotMade(CoreError),
    /// It may have made one.
    Unknown(CoreError),
}

async fn send(req: reqwest::RequestBuilder) -> Result<(u16, String)> {
    let failed =
        |e: reqwest::Error| CoreError::Network(format!("couldn't reach Zoom: {}", e.without_url()));
    let resp = req.send().await.map_err(failed)?;
    let status = resp.status().as_u16();
    Ok((status, resp.text().await.map_err(failed)?))
}

/// Zoom's own explanation, cut to a readable length.
fn refusal(status: u16, body: &str) -> CoreError {
    if status >= 500 || status == 429 {
        return CoreError::Network(format!("Zoom is unavailable right now ({status})"));
    }
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let reason: String = ["message", "reason", "error_description", "error"]
        .iter()
        .find_map(|k| v[*k].as_str())
        .unwrap_or("no reason given")
        .chars()
        .take(200)
        .collect();
    CoreError::Other(format!("Zoom refused the request ({status}): {reason}"))
}

fn signed_out() -> CoreError {
    CoreError::Other("Zoom isn't connected. Connect it in Settings and try again.".into())
}

fn filled(s: String) -> Option<String> {
    Some(s.trim().to_owned()).filter(|s| !s.is_empty())
}

fn encode(form: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(form)
        .finish()
}

impl Zoom {
    pub fn new(db: Db, credentials: Credentials, redirects: Arc<dyn RedirectListener>) -> Self {
        Self {
            db,
            endpoints: Endpoints::default(),
            vault: Vault::Store(credentials),
            redirects,
            built_in: std::env::var("COMAIL_ZOOM_CLIENT_ID")
                .ok()
                .and_then(filled)
                .or_else(|| DEFAULT_CLIENT_ID.map(str::to_owned)),
            access: Arc::default(),
        }
    }

    /// A Zoom that talks to a local fake server and keeps tokens in memory.
    #[cfg(test)]
    pub(crate) fn for_tests(db: Db, base: &str, refresh_token: Option<&str>) -> Self {
        Self {
            db,
            endpoints: Endpoints {
                authorize: format!("{base}/oauth/authorize"),
                token: format!("{base}/oauth/token"),
                api: format!("{base}/v2"),
            },
            vault: Vault::Memory(Arc::new(std::sync::Mutex::new(
                refresh_token.map(str::to_owned),
            ))),
            redirects: Arc::new(crate::oauth::loopback::Loopback),
            built_in: None,
            access: Arc::default(),
        }
    }

    /// (client id, secret): the person's own app when filled in, otherwise
    /// the official one, which never has a secret.
    async fn app(&self) -> Result<Option<(String, Option<String>)>> {
        let settings = self
            .db
            .read(|conn| crate::db::repo::settings::get(conn))
            .await?;
        Ok(match filled(settings.zoom_client_id) {
            Some(id) => Some((id, filled(settings.zoom_client_secret))),
            None => self.built_in.clone().map(|id| (id, None)),
        })
    }

    async fn require_app(&self) -> Result<(String, Option<String>)> {
        self.app().await?.ok_or_else(|| {
            CoreError::Other("Add your Zoom app's client ID in Settings first.".into())
        })
    }

    /// `app_id`: the app the sign-in belongs to, None once it is over.
    async fn set_connected(&self, app_id: Option<&str>) -> Result<()> {
        let app_id = app_id.map(str::to_owned);
        self.db
            .write(move |conn| set_signed_in_app(conn, app_id.as_deref()))
            .await
    }

    /// Answered from the database, so looking at it never prompts for the
    /// system keychain.
    pub async fn status(&self) -> Result<ZoomStatus> {
        let app = self.app().await?;
        let signed_in: Option<String> = self.db.read(|conn| signed_in_app(conn)).await?;
        Ok(ZoomStatus {
            built_in: self.built_in.is_some(),
            configured: app.is_some(),
            connected: app.is_some_and(|(id, _)| Some(id) == signed_in),
            redirect_uri: redirect_uri(),
        })
    }

    /// Sign in through the browser (authorization code with PKCE).
    pub async fn connect(&self, open_url: impl FnOnce(String) + Send) -> Result<()> {
        let app = self.require_app().await?;
        let state = crate::oauth::flow::random_string(32);
        let back = self
            .redirects
            .listen_on(&state, REDIRECT_PORT)
            .await
            .map_err(|_| {
                CoreError::Other(format!(
                    "Port {REDIRECT_PORT} is in use, so Zoom can't return to Slim Email. Close the other app using it and try again."
                ))
            })?;
        self.authorize(&app, state, back, open_url).await
    }

    async fn authorize(
        &self,
        app: &(String, Option<String>),
        state: String,
        back: Box<dyn PendingRedirect>,
        open_url: impl FnOnce(String) + Send,
    ) -> Result<()> {
        let verifier = crate::oauth::flow::random_string(64);
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(sha2::Sha256::digest(verifier.as_bytes()));
        let redirect = back.redirect_uri();
        open_url(format!(
            "{}?{}",
            self.endpoints.authorize,
            encode(&[
                ("response_type", "code"),
                ("client_id", &app.0),
                ("redirect_uri", &redirect),
                ("state", &state),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
            ])
        ));
        let code = back
            .wait_for_code(std::time::Duration::from_secs(300))
            .await?;
        if code.state.as_deref() != Some(state.as_str()) {
            return Err(CoreError::Auth("oauth state mismatch".into()));
        }
        let mut access = self.access.lock().await;
        let form = [
            ("grant_type", "authorization_code"),
            ("code", code.code.as_str()),
            ("redirect_uri", redirect.as_str()),
            ("code_verifier", verifier.as_str()),
        ];
        *access = Some(self.grant(app, &form).await?);
        self.set_connected(Some(&app.0)).await
    }

    pub async fn disconnect(&self) -> Result<()> {
        let mut access = self.access.lock().await;
        *access = None;
        self.vault.clear().await?;
        self.set_connected(None).await
    }

    /// Trade a code or refresh token for an access token. The new refresh
    /// token is saved before the access token is handed out: Zoom expects the
    /// latest one next time.
    async fn grant(
        &self,
        (id, secret): &(String, Option<String>),
        form: &[(&str, &str)],
    ) -> Result<Access> {
        let mut form = form.to_vec();
        let mut req = client()?
            .post(&self.endpoints.token)
            .header("Content-Type", "application/x-www-form-urlencoded");
        match secret {
            Some(secret) => req = req.basic_auth(id, Some(secret)),
            None => form.push(("client_id", id)),
        }
        let (status, body) = send(req.body(encode(&form))).await?;
        if status != 200 {
            return Err(refusal(status, &body));
        }
        let answer: TokenAnswer = serde_json::from_str(&body)
            .map_err(|_| CoreError::Auth("Zoom's sign-in answer was incomplete".into()))?;
        if let Some(refresh) = answer.refresh_token {
            self.vault.store(refresh).await?;
        }
        Ok(Access {
            app_id: id.clone(),
            token: answer.access_token,
            expires_at_ms: now_ms() + answer.expires_in.unwrap_or(3600) * 1000,
        })
    }

    /// `stale`: the token Zoom just turned down, if any.
    async fn token(&self, stale: Option<&str>) -> Result<String> {
        let mut access = self.access.lock().await;
        let app = self.app().await?.ok_or_else(signed_out)?;
        if let Some(a) = access.as_ref()
            && a.expires_at_ms - now_ms() > 60_000
            && a.app_id == app.0
            && stale != Some(a.token.as_str())
        {
            return Ok(a.token.clone());
        }
        if !self.status().await?.connected {
            return Err(signed_out());
        }
        let refresh = self.vault.load().await?;
        let form = [
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh.as_str()),
        ];
        match self.grant(&app, &form).await {
            Ok(fresh) => {
                let token = fresh.token.clone();
                *access = Some(fresh);
                Ok(token)
            }
            // An answer from Zoom, not a network failure: the sign-in is over.
            Err(CoreError::Other(reason)) => {
                tracing::warn!("zoom: refresh refused: {reason}");
                *access = None;
                self.set_connected(None).await?;
                Err(signed_out())
            }
            Err(e) => Err(e),
        }
    }

    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<(u16, String)> {
        let mut stale: Option<String> = None;
        loop {
            let token = self.token(stale.as_deref()).await?;
            let mut req = client()?
                .request(method.clone(), format!("{}{path}", self.endpoints.api))
                .bearer_auth(&token);
            if let Some(body) = body {
                req = req
                    .header("Content-Type", "application/json")
                    .body(body.to_string());
            }
            let answer = send(req).await?;
            // 401 means Zoom did nothing, so asking again is safe.
            if answer.0 != 401 || stale.is_some() {
                return Ok(answer);
            }
            stale = Some(token);
        }
    }

    pub async fn create_meeting(&self, m: &MeetingDetails<'_>) -> Result<Meeting> {
        let mut body = details(m)?;
        body["type"] = serde_json::json!(2);
        let (status, text) = self
            .call(reqwest::Method::POST, "/users/me/meetings", Some(&body))
            .await?;
        Self::made(status, &text)
    }

    /// As [`Self::create_meeting`], and tells whether a failure can have left
    /// a meeting behind.
    pub async fn create_meeting_once(
        &self,
        m: &MeetingDetails<'_>,
    ) -> std::result::Result<Meeting, NoMeeting> {
        let mut body = details(m).map_err(NoMeeting::NotMade)?;
        body["type"] = serde_json::json!(2);
        // Without a sign-in nothing is asked.
        self.token(None).await.map_err(NoMeeting::NotMade)?;
        let (status, text) = self
            .call(reqwest::Method::POST, "/users/me/meetings", Some(&body))
            .await
            .map_err(NoMeeting::Unknown)?;
        Self::made(status, &text).map_err(|e| match status {
            400..=499 => NoMeeting::NotMade(e),
            _ => NoMeeting::Unknown(e),
        })
    }

    fn made(status: u16, text: &str) -> Result<Meeting> {
        if status != 201 && status != 200 {
            return Err(refusal(status, text));
        }
        let v: serde_json::Value = serde_json::from_str(text)
            .map_err(|_| CoreError::Other("Zoom's answer was incomplete".into()))?;
        let id = v["id"]
            .as_i64()
            .map(|n| n.to_string())
            .or_else(|| v["id"].as_str().map(str::to_owned))
            .filter(|id| valid_id(id));
        let join_url = v["join_url"]
            .as_str()
            .filter(|u| u.starts_with("https://"))
            .map(str::to_owned);
        match (id, join_url) {
            (Some(id), Some(join_url)) => Ok(Meeting { id, join_url }),
            _ => Err(CoreError::Other("Zoom's answer had no meeting link".into())),
        }
    }

    pub async fn update_meeting(&self, id: &str, m: &MeetingDetails<'_>) -> Result<()> {
        let path = meeting_path(id)?;
        let (status, text) = self
            .call(reqwest::Method::PATCH, &path, Some(&details(m)?))
            .await?;
        if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(refusal(status, &text))
        }
    }

    /// A meeting that is already gone counts as deleted.
    pub async fn delete_meeting(&self, id: &str) -> Result<()> {
        let path = meeting_path(id)?;
        let (status, text) = self.call(reqwest::Method::DELETE, &path, None).await?;
        if (200..300).contains(&status) || status == 404 {
            Ok(())
        } else {
            Err(refusal(status, &text))
        }
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit())
}

fn meeting_path(id: &str) -> Result<String> {
    if !valid_id(id) {
        return Err(CoreError::Other("invalid Zoom meeting number".into()));
    }
    Ok(format!("/meetings/{id}"))
}

fn details(m: &MeetingDetails<'_>) -> Result<serde_json::Value> {
    let minutes = (m.end_ms - m.start_ms + 59_999) / 60_000;
    if !(1..=MAX_MINUTES).contains(&minutes) {
        return Err(CoreError::Other(
            "A Zoom meeting can last at most 24 hours.".into(),
        ));
    }
    let start = chrono::DateTime::from_timestamp_millis(m.start_ms)
        .ok_or_else(|| CoreError::Other("invalid timestamp".into()))?
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();
    let cut = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    Ok(serde_json::json!({
        "topic": cut(m.topic, 200),
        "agenda": cut(m.agenda.unwrap_or(""), 2000),
        "start_time": start,
        "timezone": "UTC",
        "duration": minutes,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Bytes;
    use axum::http::{HeaderMap, StatusCode, Uri};
    use std::sync::Mutex as StdMutex;

    type Log = Arc<StdMutex<Vec<(String, String, Option<String>)>>>;

    /// Accepts only the latest refresh token, like Zoom.
    async fn fake() -> (Log, String) {
        let log: Log = Arc::default();
        let seen = log.clone();
        let latest = Arc::new(StdMutex::new(0u32));
        let app = axum::Router::new().fallback(move |uri: Uri, headers: HeaderMap, body: Bytes| {
            let (seen, latest) = (seen.clone(), latest.clone());
            async move {
                let auth = headers
                    .get("authorization")
                    .map(|v| v.to_str().unwrap().to_owned());
                let body = String::from_utf8_lossy(&body).into_owned();
                seen.lock()
                    .unwrap()
                    .push((uri.path().to_owned(), body.clone(), auth.clone()));
                if uri.path() == "/oauth/token" {
                    let mut n = latest.lock().unwrap();
                    if body.contains("grant_type=refresh_token")
                        && !body.contains(&format!("refresh_token=refresh-{n}&"))
                        && !body.ends_with(&format!("refresh_token=refresh-{n}"))
                    {
                        return (StatusCode::BAD_REQUEST, r#"{"reason":"Invalid Token!"}"#.into());
                    }
                    *n += 1;
                    return (
                        StatusCode::OK,
                        format!(r#"{{"access_token":"access-{n}","refresh_token":"refresh-{n}","expires_in":3600}}"#),
                    );
                }
                // The first access token has been revoked.
                if auth.as_deref() == Some("Bearer access-1") {
                    return (StatusCode::UNAUTHORIZED, "{}".into());
                }
                (StatusCode::NO_CONTENT, String::new())
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (log, base)
    }

    async fn zoom(base: &str, refresh: Option<&str>, secret: &str) -> (tempfile::TempDir, Zoom) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("zoom.db")).unwrap();
        let secret = secret.to_owned();
        db.write(move |conn| {
            let mut s = crate::db::repo::settings::get(conn)?;
            s.zoom_client_id = "app".into();
            s.zoom_client_secret = secret;
            crate::db::repo::settings::set(conn, &s)
        })
        .await
        .unwrap();
        let z = Zoom::for_tests(db, base, refresh);
        z.set_connected(refresh.map(|_| "app")).await.unwrap();
        (dir, z)
    }

    #[tokio::test]
    async fn rotated_refresh_tokens_are_saved_and_never_used_twice() {
        let (log, base) = fake().await;
        let (_dir, z) = zoom(&base, Some("refresh-0"), "").await;
        let calls = futures::future::join_all((0..4).map(|_| z.delete_meeting("123"))).await;
        assert!(calls.iter().all(|r| r.is_ok()), "{calls:?}");
        let grants = log
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.0 == "/oauth/token")
            .count();
        assert_eq!(grants, 2, "one at the start, one for the revoked token");
        assert_eq!(z.vault.load().await.unwrap(), "refresh-2");
    }

    #[tokio::test]
    async fn a_refused_refresh_ends_the_connection() {
        let (_log, base) = fake().await;
        let (_dir, z) = zoom(&base, Some("outdated"), "").await;
        let why = z.delete_meeting("123").await.unwrap_err();
        assert!(why.to_string().contains("isn't connected"));
        assert!(!z.status().await.unwrap().connected);
    }

    #[tokio::test]
    async fn sign_in_uses_pkce_with_or_without_a_secret() {
        for secret in ["", "s3cret"] {
            let (log, base) = fake().await;
            let (_dir, z) = zoom(&base, None, secret).await;
            let app = z.require_app().await.unwrap();
            let server = LoopbackServer::bind().await.unwrap();
            let redirect = format!("http://127.0.0.1:{}/", server.port);
            let (tx, rx) = tokio::sync::oneshot::channel::<String>();
            let browser = tokio::spawn(async move {
                let url = url::Url::parse(&rx.await.unwrap()).unwrap();
                let q: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
                assert_eq!(q["code_challenge_method"], "S256");
                let back = format!("{}?code=abc&state={}", q["redirect_uri"], q["state"]);
                reqwest::get(back).await.unwrap();
                q["code_challenge"].clone()
            });
            z.authorize(&app, server, &redirect, |url| tx.send(url).unwrap())
                .await
                .unwrap();
            let challenge = browser.await.unwrap();
            let (_, body, auth) = log.lock().unwrap()[0].clone();
            let form: std::collections::HashMap<_, _> =
                url::form_urlencoded::parse(body.as_bytes())
                    .into_owned()
                    .collect();
            let hashed = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(sha2::Sha256::digest(form["code_verifier"].as_bytes()));
            assert_eq!(hashed, challenge);
            assert_eq!(form.contains_key("client_id"), secret.is_empty());
            assert_eq!(auth.is_some(), !secret.is_empty());
            assert!(z.status().await.unwrap().connected);
            z.disconnect().await.unwrap();
            assert!(!z.status().await.unwrap().connected && z.vault.load().await.is_err());
        }
    }

    async fn set_own_app(z: &Zoom, id: &'static str) {
        z.db.write(move |conn| {
            let mut s = crate::db::repo::settings::get(conn)?;
            s.zoom_client_id = id.into();
            crate::db::repo::settings::set(conn, &s)
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn without_any_app_there_is_nothing_to_connect() {
        assert!(DEFAULT_CLIENT_ID.is_none_or(|id| !id.is_empty()));
        let (_log, base) = fake().await;
        let (_dir, z) = zoom(&base, None, "").await;
        set_own_app(&z, "").await;
        let status = z.status().await.unwrap();
        assert!(!status.built_in && !status.configured && !status.connected);
        let mut opened = false;
        let refused = z.connect(|_| opened = true).await.unwrap_err();
        assert!(refused.to_string().contains("client ID"));
        assert!(!opened);
        assert!(z.delete_meeting("123").await.is_err());
    }

    #[tokio::test]
    async fn your_own_app_wins_and_each_app_needs_its_own_sign_in() {
        let (log, base) = fake().await;
        // A secret left in Settings never goes out with the official app.
        let (_dir, mut z) = zoom(&base, Some("refresh-0"), "s3cret").await;
        z.built_in = Some("official".into());
        z.delete_meeting("123").await.unwrap();
        assert!(z.status().await.unwrap().connected);

        set_own_app(&z, "").await;
        let status = z.status().await.unwrap();
        assert!(status.built_in && status.configured && !status.connected);
        log.lock().unwrap().clear();
        // Neither the saved nor the cached sign-in is used for another app.
        assert!(z.delete_meeting("123").await.is_err());
        assert!(log.lock().unwrap().is_empty());

        let app = z.require_app().await.unwrap();
        assert_eq!(app, ("official".to_owned(), None));
        let back = z.redirects.listen_on("state", 0).await.unwrap();
        z.authorize(&app, "state".into(), back, |url| {
            assert!(url.contains("client_id=official"));
            let url = url::Url::parse(&url).unwrap();
            let q: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
            let back = format!("{}?code=abc&state={}", q["redirect_uri"], q["state"]);
            tokio::spawn(async move { reqwest::get(back).await });
        })
        .await
        .unwrap();
        assert!(z.status().await.unwrap().connected);
        let (_, body, auth) = log.lock().unwrap()[0].clone();
        assert!(body.contains("client_id=official") && !body.contains("s3cret"));
        assert!(auth.is_none());

        set_own_app(&z, "app").await;
        assert!(!z.status().await.unwrap().connected);
    }

    #[test]
    fn meeting_numbers_and_lengths_are_checked() {
        assert!(meeting_path("12/../users").is_err());
        let day = 86_400_000;
        let ask = |end_ms| {
            details(&MeetingDetails {
                topic: "T",
                agenda: None,
                start_ms: 0,
                end_ms,
            })
        };
        assert!(ask(day).is_ok() && ask(day + 60_000).is_err());
    }
}
