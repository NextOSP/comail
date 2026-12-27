//! The connection itself: whom the app trusts, and what it sends to whom.
#![cfg(feature = "client")]

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use comail_api::connection::Introduce;
use comail_api::http::{AddressError, Client, Server, look, parse_address};
use comail_api::replica::TransportError;
use comail_core::oauth::loopback::Loopback;
use comail_protocol::connect::{Device, Fingerprint};
use comail_protocol::error::{ApiError, ErrorCode};
use comail_protocol::info::ServerInfo;
use comail_protocol::secret::Secret;
use comail_protocol::{PROTOCOL_HEADER, SERVER_HEADER};
use futures_util::SinkExt;
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio_rustls::rustls::{ServerConfig, crypto};
use tokio_rustls::server::TlsStream;

struct Tls {
    tcp: TcpListener,
    acceptor: TlsAcceptor,
}

impl axum::serve::Listener for Tls {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let Ok((tcp, from)) = self.tcp.accept().await else {
                continue;
            };
            // A client that doesn't trust the certificate hangs up here.
            if let Ok(tls) = self.acceptor.accept(tcp).await {
                return (tls, from);
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.tcp.local_addr()
    }
}

/// A listener with a certificate nobody vouches for.
async fn listener() -> (Tls, String, Fingerprint) {
    let made = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let certificate = made.cert.der().clone();
    let fingerprint = Fingerprint::from_digest(&Sha256::digest(certificate.as_ref()).into());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()));
    let config = ServerConfig::builder_with_provider(Arc::new(crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate], key)
        .unwrap();
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("https://localhost:{}", tcp.local_addr().unwrap().port());
    let acceptor = TlsAcceptor::from(Arc::new(config));
    (Tls { tcp, acceptor }, url, fingerprint)
}

type Seen = Arc<Mutex<Vec<(String, HeaderMap)>>>;

async fn answer(State(seen): State<Seen>, uri: Uri, headers: HeaderMap) -> Response {
    let path = uri.path().to_owned();
    seen.lock().unwrap().push((path.clone(), headers));
    match path.as_str() {
        "/v1/info" => axum::Json(ServerInfo {
            server_id: "home".into(),
            protocol_min: 1,
            protocol_max: 1,
            version: "test".into(),
            needs_setup: false,
            now: 0,
        })
        .into_response(),
        "/v1/devices" => (
            StatusCode::MISDIRECTED_REQUEST,
            axum::Json(ApiError::new(ErrorCode::OtherServer, "")),
        )
            .into_response(),
        "/v1/moved" => (
            StatusCode::TEMPORARY_REDIRECT,
            [("location", "/v1/elsewhere")],
        )
            .into_response(),
        _ => (StatusCode::OK, "<html>Welcome to the hotel</html>").into_response(),
    }
}

async fn serve() -> (String, Fingerprint, Seen) {
    let (tls, url, fingerprint) = listener().await;
    let seen = Seen::default();
    let app = axum::Router::new()
        .fallback(answer)
        .with_state(seen.clone());
    tokio::spawn(async move { axum::serve(tls, app).await });
    (url, fingerprint, seen)
}

fn server(url: &str, pin: Option<Fingerprint>) -> Server {
    Server::new(parse_address(url).unwrap(), pin)
}

fn client(url: &str, pin: Option<Fingerprint>) -> Client {
    let token = Secret::new("the token");
    Client::new(server(url, pin), "home".into(), token, Arc::new(Loopback))
}

fn another() -> Fingerprint {
    Fingerprint::parse(&"ab".repeat(32)).unwrap()
}

#[tokio::test]
async fn the_pinned_certificate_is_accepted_and_gets_the_token() {
    let (url, fingerprint, seen) = serve().await;
    let client = client(&url, Some(fingerprint));
    assert_eq!(client.server().info().await.unwrap().server_id, "home");
    let refused = client.get::<Vec<Device>>("/v1/devices").await;
    assert_eq!(refused.unwrap_err(), TransportError::OtherServer);
    let seen = seen.lock().unwrap();
    assert!(!seen[0].1.contains_key("authorization"), "before the login");
    assert_eq!(seen[1].1["authorization"], "Bearer the token");
    assert_eq!(seen[1].1[SERVER_HEADER], "home");
    assert_eq!(seen[1].1[PROTOCOL_HEADER], "1");
}

#[tokio::test]
async fn another_certificate_gets_nothing() {
    let (url, fingerprint, seen) = serve().await;
    let client = client(&url, Some(another()));
    let refused = client.get::<Vec<Device>>("/v1/devices").await;
    assert_eq!(refused.unwrap_err(), TransportError::CertificateChanged);
    assert_eq!(client.server().refused_fingerprint(), Some(fingerprint));
    let refused = client.listen(|_| panic!("heard something")).await;
    assert_eq!(refused, TransportError::CertificateChanged);
    assert!(seen.lock().unwrap().is_empty(), "a request was sent");
}

#[tokio::test]
async fn without_a_fingerprint_only_public_certificates_count() {
    let (url, fingerprint, seen) = serve().await;
    let refused = server(&url, None).info().await;
    assert_eq!(refused.unwrap_err(), TransportError::UntrustedCertificate);
    assert!(seen.lock().unwrap().is_empty());
    let found = look(&parse_address(&url).unwrap()).await.unwrap();
    assert_eq!(found, Some(fingerprint));
}

#[tokio::test]
async fn other_answers_are_no_server() {
    let (url, fingerprint, seen) = serve().await;
    let client = client(&url, Some(fingerprint));
    for path in ["/v1/moved", "/v1/anything"] {
        let refused = client.get::<Vec<Device>>(path).await;
        assert_eq!(refused.unwrap_err(), TransportError::Unreachable, "{path}");
    }
    // The token doesn't follow a redirect.
    let paths: Vec<String> = seen.lock().unwrap().iter().map(|s| s.0.clone()).collect();
    assert_eq!(paths, ["/v1/moved", "/v1/anything"]);
    let nobody = server("http://127.0.0.1:1", None).info().await;
    assert_eq!(nobody.unwrap_err(), TransportError::Unreachable);
}

#[tokio::test]
async fn events_arrive_over_the_pinned_connection() {
    let (tls, url, fingerprint) = listener().await;
    let served = tokio::spawn(async move {
        let (tcp, _) = tls.tcp.accept().await.unwrap();
        let stream = tls.acceptor.accept(tcp).await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        for text in [
            "not json",
            r#"{"event":"sync","payload":{"epoch":"e","seq":4}}"#,
        ] {
            socket.send(text.to_owned().into()).await.unwrap();
        }
        socket.close(None).await.unwrap();
    });
    let mut heard = Vec::new();
    let client = client(&url, Some(fingerprint));
    let end = client.listen(|event| heard.push(event)).await;
    assert_eq!(end, TransportError::Unreachable);
    served.await.unwrap();
    assert_eq!(heard.len(), 1);
    assert_eq!(heard[0].event, "sync");
    assert_eq!(heard[0].payload["seq"], 4);
}

#[test]
fn plain_http_is_for_this_computer_only() {
    for good in [
        "mail.example",
        "https://mail.example:8787",
        "http://localhost:8787",
        "http://127.0.0.1:8787",
        "http://[::1]:8787",
    ] {
        assert!(parse_address(good).is_ok(), "{good}");
    }
    assert_eq!(parse_address("mail.example").unwrap().scheme(), "https");
    for insecure in [
        "http://mail.example",
        "http://192.168.1.2:8787",
        "http://localhost.evil.example",
        "http://127.0.0.1.evil.example",
    ] {
        assert_eq!(
            parse_address(insecure),
            Err(AddressError::Insecure),
            "{insecure}"
        );
    }
    for bad in [
        "",
        "ftp://mail.example",
        "https://me:pw@mail.example",
        "https://a/?x=1",
    ] {
        assert_eq!(parse_address(bad), Err(AddressError::Bad), "{bad}");
    }
}
