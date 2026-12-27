//! Minimal localhost loopback server for the OAuth authorization-code
//! redirect. Binds an ephemeral port on both IPv4 (127.0.0.1) and IPv6 (::1)
//! loopback so it is reachable however the browser resolves `localhost`, waits
//! for exactly one GET /?code=...&state=..., and replies with a close-this-tab
//! page.

use crate::error::{CoreError, Result};
use std::net::{Ipv4Addr, Ipv6Addr};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub struct LoopbackServer {
    v4: TcpListener,
    v6: Option<TcpListener>,
    pub port: u16,
}

pub struct AuthCode {
    pub code: String,
    pub state: Option<String>,
}

/// How a sign-in's redirect reaches the app. Desktop listens on localhost; a
/// server or a phone receives it at its own address.
#[async_trait::async_trait]
pub trait RedirectListener: Send + Sync {
    /// Get ready for the redirect carrying `state`, before the browser opens.
    async fn listen(&self, state: &str) -> Result<Box<dyn PendingRedirect>>;

    /// As [`Self::listen`], for a provider that knows only one address of this
    /// computer: `http://127.0.0.1:{port}/`. A listener that isn't on this
    /// computer has one address anyway.
    async fn listen_on(&self, state: &str, _port: u16) -> Result<Box<dyn PendingRedirect>> {
        self.listen(state).await
    }
}

/// One sign-in waiting for its redirect. Dropping it gives up.
#[async_trait::async_trait]
pub trait PendingRedirect: Send {
    fn redirect_uri(&self) -> String;
    async fn wait_for_code(self: Box<Self>, timeout: std::time::Duration) -> Result<AuthCode>;
}

/// The desktop's [`RedirectListener`]: a fresh localhost port per sign-in.
pub struct Loopback;

#[async_trait::async_trait]
impl RedirectListener for Loopback {
    async fn listen(&self, _state: &str) -> Result<Box<dyn PendingRedirect>> {
        Ok(Box::new(LoopbackServer::bind().await?))
    }

    async fn listen_on(&self, _state: &str, port: u16) -> Result<Box<dyn PendingRedirect>> {
        Ok(Box::new(OnPort(LoopbackServer::bind_port(port).await?)))
    }
}

/// Named by number: the provider compares the whole address.
struct OnPort(LoopbackServer);

#[async_trait::async_trait]
impl PendingRedirect for OnPort {
    fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}/", self.0.port)
    }
    async fn wait_for_code(self: Box<Self>, timeout: std::time::Duration) -> Result<AuthCode> {
        self.0.wait_for_code(timeout).await
    }
}

#[async_trait::async_trait]
impl PendingRedirect for LoopbackServer {
    fn redirect_uri(&self) -> String {
        LoopbackServer::redirect_uri(self)
    }
    async fn wait_for_code(self: Box<Self>, timeout: std::time::Duration) -> Result<AuthCode> {
        LoopbackServer::wait_for_code(*self, timeout).await
    }
}

impl LoopbackServer {
    pub async fn bind() -> Result<Self> {
        Self::bind_port(0).await
    }

    /// Like `bind` on one given port, for providers that compare the whole
    /// redirect address.
    pub async fn bind_port(port: u16) -> Result<Self> {
        // Bind IPv4 loopback on an ephemeral port first, then try to grab the
        // same port on IPv6 loopback. `localhost` may resolve to either 127.0.0.1
        // or ::1 depending on the OS/browser, so we must listen on both to
        // reliably catch the redirect. IPv6 is best-effort: if it (or the port)
        // is unavailable we fall back to IPv4-only.
        let v4 = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
        let port = v4.local_addr()?.port();
        let v6 = TcpListener::bind((Ipv6Addr::LOCALHOST, port)).await.ok();
        tracing::debug!(
            port,
            ipv6 = v6.is_some(),
            "oauth: loopback redirect server listening"
        );
        Ok(LoopbackServer { v4, v6, port })
    }

    pub fn redirect_uri(&self) -> String {
        // `localhost` (not the 127.0.0.1 literal) matches the redirect URI
        // registered for desktop OAuth clients and is what Microsoft requires
        // to ignore the ephemeral port. We listen on both loopback stacks so
        // whichever address `localhost` resolves to reaches us.
        format!("http://localhost:{}/", self.port)
    }

    /// Wait (with timeout) for the browser redirect carrying ?code=.
    pub async fn wait_for_code(self, timeout: std::time::Duration) -> Result<AuthCode> {
        let fut = async {
            loop {
                let (mut stream, _) = match &self.v6 {
                    Some(v6) => tokio::select! {
                        r = self.v4.accept() => r?,
                        r = v6.accept() => r?,
                    },
                    None => self.v4.accept().await?,
                };
                if let Some(result) = handle_connection(&mut stream).await? {
                    return Ok(result);
                }
                // Ignore stray/speculative requests (favicon etc.) and keep
                // listening.
            }
        };
        tokio::time::timeout(timeout, fut)
            .await
            .map_err(|_| CoreError::Auth("sign-in timed out".into()))?
    }
}

/// Parse one loopback request. Returns `Ok(Some(code))` on a callback carrying
/// a code, `Err` if the provider redirected back with an error, and `Ok(None)`
/// for connections we should ignore (dropped/speculative/stray requests).
async fn handle_connection(stream: &mut TcpStream) -> Result<Option<AuthCode>> {
    let mut buf = vec![0u8; 8192];
    // Browsers open speculative connections to localhost and drop them without
    // sending anything; a reset or empty read must not abort the whole sign-in
    // (it used to surface as a bogus "File system error" toast).
    let n = match stream.read(&mut buf).await {
        Ok(0) => return Ok(None),
        Ok(n) => n,
        Err(e) => {
            tracing::debug!(error = %e, "oauth: ignoring dropped loopback connection");
            return Ok(None);
        }
    };
    let req = String::from_utf8_lossy(&buf[..n]);
    let first_line = req.lines().next().unwrap_or("");
    // GET /?code=...&state=... HTTP/1.1
    let path = first_line.split_whitespace().nth(1).unwrap_or("");
    let query = path.split_once('?').map(|x| x.1).unwrap_or("");
    let mut code = None;
    let mut state = None;
    let mut error = None;
    for pair in query.split('&') {
        let mut it = pair.splitn(2, '=');
        let k = it.next().unwrap_or("");
        let v = it.next().unwrap_or("");
        let v = urldecode(v);
        match k {
            "code" => code = Some(v),
            "state" => state = Some(v),
            "error" => error = Some(v),
            _ => {}
        }
    }
    let body = if code.is_some() {
        "<html><body style=\"font-family:sans-serif;padding:4rem;text-align:center\">\
         <h2>Slim Email is connected.</h2><p>You can close this tab.</p></body></html>"
    } else {
        "<html><body style=\"font-family:sans-serif;padding:4rem;text-align:center\">\
         <h2>Sign-in failed.</h2><p>Return to Slim Email and try again.</p></body></html>"
    };
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = stream.write_all(resp.as_bytes()).await;
    let _ = stream.shutdown().await;

    if let Some(e) = error {
        tracing::warn!(error = %e, "oauth: provider redirected back with an error");
        return Err(CoreError::Auth(format!("oauth error: {e}")));
    }
    if let Some(code) = code {
        return Ok(Some(AuthCode { code, state }));
    }
    Ok(None)
}

fn urldecode(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    out.push(b);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
