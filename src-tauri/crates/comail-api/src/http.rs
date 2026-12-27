//! [`Transport`] over HTTPS and a WebSocket.
//!
//! The certificate is judged during the TLS handshake, before a request is
//! written, so a stranger never sees a token, a password or a letter.

use crate::OpenUrl;
use crate::connection::Introduce;
use crate::moving::MoveTransport;
use crate::replica::{Transport, TransportError};
use async_trait::async_trait;
use comail_core::oauth::loopback::RedirectListener;
use comail_protocol::blob::BlobId;
use comail_protocol::connect::Fingerprint;
use comail_protocol::error::{ApiError, ErrorCode};
use comail_protocol::info::ServerInfo;
use comail_protocol::moving::{MoveBegin, MoveBundle, MoveCommit, MoveSecrets, MoveStatus};
use comail_protocol::ops::{OpsReply, OpsRequest};
use comail_protocol::prove::{Proof, ProofRequest};
use comail_protocol::secret::Secret;
use comail_protocol::signin::{REDIRECT_HEADER, Redirect, SignInPending};
use comail_protocol::sync::{Event, SyncPage};
use comail_protocol::{PROTOCOL, PROTOCOL_HEADER, SERVER_HEADER};
use futures_util::StreamExt;
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, DigitallySignedStruct, SignatureScheme};
use serde::Serialize;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use url::{Host, Url};

type Result<T> = std::result::Result<T, TransportError>;

const CONNECT: Duration = Duration::from_secs(15);
const QUICK: Duration = Duration::from_secs(60);
/// Files, and commands that ask a mail provider or an AI.
const LONG: Duration = Duration::from_secs(600);
/// A server that says nothing for this long is gone. It pings more often.
const SILENCE: Duration = Duration::from_secs(90);
/// The person has this long at the provider's page.
const SIGN_IN: Duration = Duration::from_secs(300);
const MAX_REPLY: usize = 256 * 1024 * 1024;

/// Commands that may send the person to a sign-in page.
const MAY_SIGN_IN: &[&str] = &[
    "start_oauth",
    "reauth_account",
    "connect_calendar",
    "allow_org_photos",
    "connect_zoom",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressError {
    Bad,
    /// Plain `http` to another computer.
    Insecure,
}

/// Read a server's address. Without a scheme it means `https`.
pub fn parse_address(text: &str) -> std::result::Result<Url, AddressError> {
    let text = text.trim();
    let text = match text.contains("://") {
        true => text.to_owned(),
        false => format!("https://{text}"),
    };
    let url = Url::parse(&text).map_err(|_| AddressError::Bad)?;
    let clean = url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none();
    let here = match url.host() {
        Some(Host::Domain(name)) => name == "localhost",
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => return Err(AddressError::Bad),
    };
    match url.scheme() {
        _ if !clean => Err(AddressError::Bad),
        "https" => Ok(url),
        "http" if here => Ok(url),
        "http" => Err(AddressError::Insecure),
        _ => Err(AddressError::Bad),
    }
}

/// Decides about certificates and remembers what it saw.
#[derive(Debug)]
struct Judge {
    /// Accept exactly this one. `None`: accept what a public authority signed.
    pin: Option<Fingerprint>,
    public: Arc<WebPkiServerVerifier>,
    provider: Arc<CryptoProvider>,
    refused: Mutex<Option<Fingerprint>>,
}

fn fingerprint(certificate: &CertificateDer<'_>) -> Fingerprint {
    Fingerprint::from_digest(&Sha256::digest(certificate.as_ref()).into())
}

impl ServerCertVerifier for Judge {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        let seen = fingerprint(certificate);
        let verdict = match &self.pin {
            Some(pin) if *pin == seen => Ok(ServerCertVerified::assertion()),
            Some(_) => Err(rustls::Error::InvalidCertificate(
                CertificateError::ApplicationVerificationFailure,
            )),
            None => self
                .public
                .verify_server_cert(certificate, chain, name, ocsp, now),
        };
        *self.refused.lock().unwrap() = verdict.is_err().then_some(seen);
        verdict
    }

    // The server also has to prove that it holds the certificate's key.
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            message,
            certificate,
            signature,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            certificate,
            signature,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// A server's address and how to trust it. Enough to look at it and to log in.
#[derive(Clone)]
pub struct Server {
    url: Url,
    http: reqwest::Client,
    tls: Arc<rustls::ClientConfig>,
    judge: Arc<Judge>,
}

impl Server {
    pub fn new(url: Url, pin: Option<Fingerprint>) -> Self {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let public = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
            .build()
            .expect("the built-in authorities are valid");
        let judge = Arc::new(Judge {
            pin,
            public,
            provider: provider.clone(),
            refused: Mutex::new(None),
        });
        let tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("ring knows the default versions")
            .dangerous()
            .with_custom_certificate_verifier(judge.clone())
            .with_no_client_auth();
        let http = reqwest::Client::builder()
            .use_preconfigured_tls(tls.clone())
            .http1_only()
            // A redirect would carry the token to an address nobody checked.
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT)
            .pool_idle_timeout(Duration::from_secs(60))
            .build()
            .expect("the HTTP client's settings are valid");
        Server {
            url,
            http,
            tls: Arc::new(tls),
            judge,
        }
    }

    pub fn url(&self) -> &str {
        self.url.as_str().trim_end_matches('/')
    }

    /// The certificate that made the last connection fail.
    pub fn refused_fingerprint(&self) -> Option<Fingerprint> {
        self.judge.refused.lock().unwrap().clone()
    }

    fn address(&self, path: &str) -> Url {
        // Ids come from this app or the server and hold no reserved characters.
        Url::parse(&format!("{}{path}", self.url())).unwrap_or_else(|_| self.url.clone())
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, self.address(path))
            .header(PROTOCOL_HEADER, PROTOCOL.to_string())
            .timeout(QUICK)
    }

    /// Send, and turn a refusal into an error.
    async fn send(&self, request: reqwest::RequestBuilder) -> Result<reqwest::Response> {
        *self.judge.refused.lock().unwrap() = None;
        let response = request.send().await.map_err(|_| self.lost())?;
        let status = response.status().as_u16();
        if (200..300).contains(&status) {
            return Ok(response);
        }
        Err(refusal(response).await)
    }

    fn lost(&self) -> TransportError {
        match self.refused_fingerprint() {
            Some(_) if self.judge.pin.is_some() => TransportError::CertificateChanged,
            Some(_) => TransportError::UntrustedCertificate,
            None => TransportError::Unreachable,
        }
    }

    /// `POST` before there is a token: set up, log in, claim a pairing code.
    pub async fn post<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T> {
        let request = self.request(reqwest::Method::POST, path).json(body);
        json(self.send(request).await?).await
    }
}

#[async_trait]
impl Introduce for Server {
    async fn info(&self) -> Result<ServerInfo> {
        json(
            self.send(self.request(reqwest::Method::GET, "/v1/info"))
                .await?,
        )
        .await
    }

    async fn prove(&self, request: &ProofRequest) -> Result<Proof> {
        self.post("/v1/prove", request).await
    }
}

/// Look at the certificate a server shows, without sending it anything.
/// `None`: a public authority vouches for it, or the address is this computer.
pub async fn look(url: &Url) -> Result<Option<Fingerprint>> {
    let server = Server::new(url.clone(), None);
    match server.info().await {
        Err(TransportError::UntrustedCertificate) => Ok(server.refused_fingerprint()),
        Ok(_) | Err(TransportError::Refused(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Read a 4xx or 5xx reply.
async fn refusal(response: reqwest::Response) -> TransportError {
    let status = response.status().as_u16();
    let body = match read(response, 64 * 1024).await {
        Ok(body) => body,
        Err(e) => return e,
    };
    match serde_json::from_slice::<ApiError>(&body) {
        Ok(e) if e.code == ErrorCode::OtherServer => TransportError::OtherServer,
        Ok(e) => TransportError::Refused(e),
        Err(_) if status == 413 => {
            TransportError::Refused(ApiError::new(ErrorCode::TooLarge, "too large"))
        }
        // A proxy in front of a stopped server, a hotel's login page, …
        Err(_) => TransportError::Unreachable,
    }
}

async fn read(response: reqwest::Response, limit: usize) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| TransportError::Unreachable)?;
        if body.len() + chunk.len() > limit {
            return Err(TransportError::Refused(ApiError::new(
                ErrorCode::TooLarge,
                "the reply is too large",
            )));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

async fn json<T: DeserializeOwned>(response: reqwest::Response) -> Result<T> {
    let body = read(response, MAX_REPLY).await?;
    // Something else answers there, or the connection was cut.
    serde_json::from_slice(&body).map_err(|_| TransportError::Unreachable)
}

/// A device's connection to its server.
pub struct Client {
    server: Server,
    server_id: String,
    token: Secret,
    redirects: Arc<dyn RedirectListener>,
}

impl Client {
    pub fn new(
        server: Server,
        server_id: String,
        token: Secret,
        redirects: Arc<dyn RedirectListener>,
    ) -> Self {
        Client {
            server,
            server_id,
            token,
            redirects,
        }
    }

    pub fn server(&self) -> &Server {
        &self.server
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.server
            .request(method, path)
            .header(SERVER_HEADER, &self.server_id)
            .bearer_auth(self.token.expose())
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        json(
            self.server
                .send(self.request(reqwest::Method::GET, path))
                .await?,
        )
        .await
    }

    /// Any request with a JSON body and a JSON reply.
    pub async fn call<T: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: &impl Serialize,
    ) -> Result<T> {
        let request = self.request(method, path).timeout(LONG).json(body);
        json(self.server.send(request).await?).await
    }

    /// A request whose reply is empty.
    pub async fn tell(&self, method: reqwest::Method, path: &str) -> Result<()> {
        self.server.send(self.request(method, path)).await?;
        Ok(())
    }

    /// Any request, with a body or without. An empty reply is `null`.
    pub async fn ask(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value> {
        let mut request = self.request(method, path);
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = self.server.send(request).await?;
        if response.status() == reqwest::StatusCode::NO_CONTENT {
            return Ok(serde_json::Value::Null);
        }
        json(response).await
    }

    /// Hear the server's events until the connection ends.
    pub async fn listen(&self, mut hear: impl FnMut(Event) + Send) -> TransportError {
        use tokio_tungstenite::tungstenite;
        use tungstenite::client::IntoClientRequest;
        let mut url = self.server.address("/v1/events");
        let scheme = if url.scheme() == "http" { "ws" } else { "wss" };
        if url.set_scheme(scheme).is_err() {
            return TransportError::Unreachable;
        }
        let Ok(mut request) = url.as_str().into_client_request() else {
            return TransportError::Unreachable;
        };
        for (name, value) in [
            (PROTOCOL_HEADER, PROTOCOL.to_string()),
            (SERVER_HEADER, self.server_id.clone()),
            ("authorization", format!("Bearer {}", self.token.expose())),
        ] {
            let Ok(mut value) = tungstenite::http::HeaderValue::from_str(&value) else {
                return TransportError::Unreachable;
            };
            value.set_sensitive(true);
            request.headers_mut().insert(name, value);
        }
        *self.server.judge.refused.lock().unwrap() = None;
        let connecting = tokio_tungstenite::connect_async_tls_with_config(
            request,
            None,
            true,
            Some(tokio_tungstenite::Connector::Rustls(
                self.server.tls.clone(),
            )),
        );
        let mut socket = match tokio::time::timeout(CONNECT, connecting).await {
            Ok(Ok((socket, _))) => socket,
            Ok(Err(tungstenite::Error::Http(response))) => {
                return match response
                    .body()
                    .as_deref()
                    .and_then(|b| serde_json::from_slice::<ApiError>(b).ok())
                {
                    Some(e) if e.code == ErrorCode::OtherServer => TransportError::OtherServer,
                    Some(e) => TransportError::Refused(e),
                    None => TransportError::Unreachable,
                };
            }
            _ => return self.server.lost(),
        };
        // Pings are answered while reading.
        while let Ok(Some(Ok(message))) = tokio::time::timeout(SILENCE, socket.next()).await {
            if let tungstenite::Message::Text(text) = message
                && let Ok(event) = serde_json::from_str(&text)
            {
                hear(event);
            }
        }
        TransportError::Unreachable
    }

    /// The server needs the person at a provider's page. Show it, and pass on
    /// where the provider sends them afterwards.
    async fn sign_in(
        &self,
        pending: SignInPending,
        catching: Option<Box<dyn comail_core::oauth::loopback::PendingRedirect>>,
        open_url: OpenUrl,
    ) -> Result<std::result::Result<String, String>> {
        let sign_in = pending.sign_in;
        let path = format!("/v1/sign-ins/{}", sign_in.id);
        let state = Url::parse(&sign_in.url)
            .ok()
            .filter(|u| u.scheme() == "https")
            .and_then(|u| {
                u.query_pairs()
                    .find(|(k, _)| k == "state")
                    .map(|(_, v)| v.into_owned())
            });
        let (Some(catching), Some(state)) = (catching, state) else {
            return Err(TransportError::Unreachable);
        };
        open_url(sign_in.url);
        let answer = catching.wait_for_code(SIGN_IN).await;
        let refused = match &answer {
            Ok(answer) if answer.state.as_deref() == Some(&state) => None,
            Ok(_) => Some(
                serde_json::json!({
                    "code": "auth",
                    "message": "the sign-in page answered another request",
                })
                .to_string(),
            ),
            Err(e) => Some(e.to_ipc_json()),
        };
        let redirect = Redirect {
            state: Secret::new(state),
            code: match (answer, &refused) {
                (Ok(answer), None) => Some(Secret::new(answer.code)),
                _ => None,
            },
            // Also frees the command that waits on the server.
            error: refused.as_ref().map(|_| "access_denied".into()),
        };
        let request = self
            .request(reqwest::Method::POST, "/v1/sign-ins/redirect")
            .json(&redirect);
        self.server.send(request).await?;
        if let Some(error) = refused {
            return Ok(Err(error));
        }
        for _ in 0..120 {
            let request = self.request(reqwest::Method::GET, &path);
            match self.server.run(request).await? {
                Ran::Done(reply) => return Ok(reply),
                Ran::Waiting(_) => tokio::time::sleep(Duration::from_secs(1)).await,
            }
        }
        Err(TransportError::Unreachable)
    }
}

enum Ran {
    Done(std::result::Result<String, String>),
    /// 202, with its body.
    Waiting(Vec<u8>),
}

impl Server {
    /// A request that runs a command, whose own failure is a 422.
    async fn run(&self, request: reqwest::RequestBuilder) -> Result<Ran> {
        *self.judge.refused.lock().unwrap() = None;
        let response = request.send().await.map_err(|_| self.lost())?;
        let status = response.status().as_u16();
        if !matches!(status, 200 | 202 | 204 | 422) {
            return Err(refusal(response).await);
        }
        let body = read(response, MAX_REPLY).await?;
        if status == 202 {
            return Ok(Ran::Waiting(body));
        }
        let text = String::from_utf8(body).map_err(|_| TransportError::Unreachable)?;
        Ok(Ran::Done(match status {
            422 => Err(text),
            _ if text.is_empty() => Ok("null".into()),
            _ => Ok(text),
        }))
    }
}

#[async_trait]
impl Transport for Client {
    async fn info(&self) -> Result<ServerInfo> {
        self.server.info().await
    }

    async fn sync(
        &self,
        epoch: Option<&str>,
        cursor: Option<i64>,
        body_days: Option<i64>,
    ) -> Result<SyncPage> {
        let mut query = Vec::new();
        if let (Some(epoch), Some(cursor)) = (epoch, cursor) {
            query.push(("epoch", epoch.to_owned()));
            query.push(("cursor", cursor.to_string()));
        }
        if let Some(days) = body_days {
            query.push(("bodies", days.to_string()));
        }
        let request = self.request(reqwest::Method::GET, "/v1/sync").query(&query);
        json(self.server.send(request).await?).await
    }

    async fn ops(&self, request: &OpsRequest) -> Result<OpsReply> {
        self.call(reqwest::Method::POST, "/v1/ops", request).await
    }

    async fn put_blob(&self, id: &BlobId, bytes: Vec<u8>) -> Result<()> {
        let request = self
            .request(reqwest::Method::PUT, &format!("/v1/blobs/{id}"))
            .timeout(LONG)
            .body(bytes);
        self.server.send(request).await?;
        Ok(())
    }

    async fn get_blob(&self, id: &BlobId) -> Result<Vec<u8>> {
        let request = self
            .request(reqwest::Method::GET, &format!("/v1/blobs/{id}"))
            .timeout(LONG);
        read(self.server.send(request).await?, MAX_REPLY).await
    }

    async fn attachment(&self, id: i64) -> Result<Vec<u8>> {
        let request = self
            .request(reqwest::Method::GET, &format!("/v1/attachments/{id}"))
            .timeout(LONG);
        read(self.server.send(request).await?, MAX_REPLY).await
    }

    async fn rpc(
        &self,
        command: &str,
        args: &serde_json::Value,
        open_url: OpenUrl,
    ) -> Result<std::result::Result<String, String>> {
        let mut request = self
            .request(reqwest::Method::POST, &format!("/v1/rpc/{command}"))
            .timeout(LONG)
            .json(args);
        let mut catching = None;
        if MAY_SIGN_IN.contains(&command) {
            // The server names the sign-in; this only reserves the address.
            let ready = match command {
                "connect_zoom" => {
                    let port = comail_core::zoom::REDIRECT_PORT;
                    self.redirects.listen_on("", port).await
                }
                _ => self.redirects.listen("").await,
            };
            let ready = match ready {
                Ok(ready) => ready,
                Err(e) => return Ok(Err(e.to_ipc_json())),
            };
            request = request.header(REDIRECT_HEADER, ready.redirect_uri());
            catching = Some(ready);
        }
        match self.server.run(request).await? {
            Ran::Done(reply) => Ok(reply),
            Ran::Waiting(body) => {
                let pending =
                    serde_json::from_slice(&body).map_err(|_| TransportError::Unreachable)?;
                self.sign_in(pending, catching, open_url).await
            }
        }
    }
}

/// `/v1/move/{id}…`
#[async_trait]
impl MoveTransport for Client {
    async fn begin(&self, begin: &MoveBegin) -> Result<MoveStatus> {
        self.call(reqwest::Method::POST, "/v1/move", begin).await
    }

    async fn status(&self, id: &str) -> Result<MoveStatus> {
        self.get(&format!("/v1/move/{id}")).await
    }

    async fn bundle(&self, id: &str, bundle: &MoveBundle) -> Result<MoveStatus> {
        self.call(
            reqwest::Method::PUT,
            &format!("/v1/move/{id}/bundle"),
            bundle,
        )
        .await
    }

    async fn secrets(&self, id: &str, secrets: &MoveSecrets) -> Result<MoveStatus> {
        self.call(
            reqwest::Method::PUT,
            &format!("/v1/move/{id}/secrets"),
            secrets,
        )
        .await
    }

    async fn commit(&self, id: &str, commit: &MoveCommit) -> Result<MoveStatus> {
        self.call(
            reqwest::Method::POST,
            &format!("/v1/move/{id}/commit"),
            commit,
        )
        .await
    }

    async fn cancel(&self, id: &str) -> Result<MoveStatus> {
        self.call(reqwest::Method::POST, &format!("/v1/move/{id}/cancel"), &())
            .await
    }

    async fn abandon(&self, id: &str) -> Result<MoveStatus> {
        self.call(
            reqwest::Method::POST,
            &format!("/v1/move/{id}/abandon"),
            &(),
        )
        .await
    }

    async fn put_file(&self, id: &BlobId, bytes: Vec<u8>) -> Result<()> {
        self.put_blob(id, bytes).await
    }
}
