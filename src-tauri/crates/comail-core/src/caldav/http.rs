//! Thin HTTP layer for WebDAV verbs. The `Transport` trait is the seam that
//! makes discovery/sync/push unit-testable against canned responses.

use url::Url;

use crate::error::{CoreError, Result};

#[derive(Debug, Clone)]
pub enum DavAuth {
    Bearer(String),
    Basic(String, String),
}

#[derive(Debug, Clone, Default)]
pub struct DavResponse {
    pub status: u16,
    pub etag: Option<String>,
    pub body: String,
    pub effective_url: Option<Url>,
}

impl DavResponse {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// One WebDAV request. `depth` adds a Depth header when Some; `extra` carries
/// conditional headers (If-Match / If-None-Match).
#[async_trait::async_trait]
pub trait Transport: Send + Sync {
    async fn request(
        &self,
        method: &str,
        url: &str,
        depth: Option<&str>,
        extra: &[(&str, &str)],
        body: Option<String>,
    ) -> Result<DavResponse>;
}

pub(crate) fn parse_dav_url(input: &str) -> Option<Url> {
    let url = Url::parse(input).ok()?;
    is_dav_url(&url).then_some(url)
}

/// https, or plain http to this computer only.
fn encrypted_or_local(url: &Url) -> bool {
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

fn is_dav_url(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
}

fn provider(host: &str) -> Option<&'static str> {
    match host {
        "caldav.fastmail.com" | "carddav.fastmail.com" => Some("fastmail"),
        "caldav.icloud.com" | "contacts.icloud.com" => Some("icloud"),
        _ => {
            let (shard, service) = host.split_once('-')?;
            let number = shard.strip_prefix('p')?;
            (!number.is_empty()
                && number.bytes().all(|ch| ch.is_ascii_digit())
                && matches!(service, "caldav.icloud.com" | "contacts.icloud.com"))
            .then_some("icloud")
        }
    }
}

pub(crate) fn trusted_destination(base: &Url, target: &Url, provider_handoffs: bool) -> bool {
    if !is_dav_url(target) {
        return false;
    }
    if base.origin() == target.origin() {
        return true;
    }
    provider_handoffs
        && [base, target]
            .iter()
            .all(|url| url.scheme() == "https" && url.port_or_known_default() == Some(443))
        && base
            .host_str()
            .and_then(provider)
            .is_some_and(|known| target.host_str().and_then(provider) == Some(known))
}

pub struct HttpTransport {
    client: reqwest::Client,
    auth: DavAuth,
    base: Url,
}

impl HttpTransport {
    pub fn new(auth: DavAuth, base_url: &str) -> Result<Self> {
        let base = parse_dav_url(base_url)
            .ok_or_else(|| CoreError::CalDav("invalid DAV server URL".into()))?;
        let client = reqwest::Client::builder()
            .user_agent("comail-caldav/0.1")
            .timeout(std::time::Duration::from_secs(45))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| CoreError::CalDav(format!("http client: {e}")))?;
        Ok(Self { client, auth, base })
    }
}

impl HttpTransport {
    async fn send(
        &self,
        method: &str,
        url: &str,
        depth: Option<&str>,
        extra: &[(&str, &str)],
        body: Option<String>,
    ) -> Result<(reqwest::Response, Url)> {
        let mut method = reqwest::Method::from_bytes(method.as_bytes())
            .map_err(|_| CoreError::CalDav(format!("bad method {method}")))?;
        let mut target = parse_dav_url(url)
            .ok_or_else(|| CoreError::CalDav("invalid DAV request URL".into()))?;
        let mut body = body;
        let mut redirects = 0;
        let resp = loop {
            if !trusted_destination(&self.base, &target, matches!(self.auth, DavAuth::Basic(..))) {
                return Err(CoreError::CalDav(format!(
                    "DAV destination {} differs from the configured server {}. To trust that destination, enter its address in settings.",
                    target.origin().ascii_serialization(),
                    self.base.origin().ascii_serialization()
                )));
            }
            // A password in plain http can be read by anyone on the network.
            if matches!(self.auth, DavAuth::Basic(..)) && !encrypted_or_local(&target) {
                return Err(CoreError::CalDav(format!(
                    "{} uses plain http, which would send your password unencrypted. Use the server's https:// address.",
                    target.origin().ascii_serialization()
                )));
            }
            let mut req = self.client.request(method.clone(), target.clone());
            req = match &self.auth {
                DavAuth::Bearer(token) => req.bearer_auth(token),
                DavAuth::Basic(user, pass) => req.basic_auth(user, Some(pass)),
            };
            if let Some(d) = depth {
                req = req.header("Depth", d);
            }
            for (k, v) in extra {
                req = req.header(*k, *v);
            }
            if let Some(b) = &body {
                if !extra
                    .iter()
                    .any(|(key, _)| key.eq_ignore_ascii_case("content-type"))
                {
                    req = req.header("Content-Type", "application/xml; charset=utf-8");
                }
                req = req.body(b.clone());
            }
            let resp = req.send().await.map_err(|e| {
                if e.is_connect() || e.is_timeout() {
                    CoreError::Offline
                } else {
                    CoreError::CalDav(format!("request: {}", e.without_url()))
                }
            })?;
            let status = resp.status().as_u16();
            if !matches!(status, 301 | 302 | 303 | 307 | 308) {
                break resp;
            }
            let Some(location) = resp.headers().get(reqwest::header::LOCATION) else {
                break resp;
            };
            if redirects == 5 {
                return Err(CoreError::CalDav("too many DAV redirects".into()));
            }
            target = location
                .to_str()
                .ok()
                .and_then(|location| target.join(location).ok())
                .ok_or_else(|| CoreError::CalDav("invalid DAV redirect URL".into()))?;
            if status == 303 || (matches!(status, 301 | 302) && method == reqwest::Method::POST) {
                if method != reqwest::Method::HEAD {
                    method = reqwest::Method::GET;
                }
                body = None;
            }
            redirects += 1;
        };
        let status = resp.status().as_u16();
        if status == 401 {
            return Err(CoreError::NeedsReauth);
        }
        Ok((resp, target))
    }

    pub(crate) async fn auto_schedules(&self, url: &str) -> Result<bool> {
        let (resp, _) = self.send("OPTIONS", url, None, &[], None).await?;
        let capabilities: Vec<&str> = resp
            .headers()
            .get_all("dav")
            .iter()
            .filter_map(|header| header.to_str().ok())
            .flat_map(|value| value.split(',').map(str::trim))
            .collect();
        if !resp.status().is_success() || !capabilities.contains(&"calendar-access") {
            return Err(super::err(
                "Could not verify who sends guest notices. Open this meeting in your calendar provider to finish the change.",
            ));
        }
        Ok(capabilities.contains(&"calendar-auto-schedule"))
    }
}

#[async_trait::async_trait]
impl Transport for HttpTransport {
    async fn request(
        &self,
        method: &str,
        url: &str,
        depth: Option<&str>,
        extra: &[(&str, &str)],
        body: Option<String>,
    ) -> Result<DavResponse> {
        let (resp, target) = self.send(method, url, depth, extra, body).await?;
        let status = resp.status().as_u16();
        let etag = resp
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let body = resp
            .text()
            .await
            .map_err(|e| CoreError::CalDav(format!("body: {e}")))?;
        Ok(DavResponse {
            status,
            etag,
            body,
            effective_url: Some(target),
        })
    }
}

/// Canned-response transport for tests: pops responses in order and records
/// every request it saw.
#[cfg(test)]
use std::collections::HashMap;

#[cfg(test)]
pub struct MockTransport {
    pub responses: std::sync::Mutex<std::collections::VecDeque<DavResponse>>,
    pub seen: std::sync::Mutex<Vec<(String, String, Option<String>)>>, // (method, url, body)
    pub headers_seen: std::sync::Mutex<Vec<HashMap<String, String>>>,
}

#[cfg(test)]
impl MockTransport {
    pub fn new(responses: Vec<DavResponse>) -> Self {
        Self {
            responses: std::sync::Mutex::new(responses.into()),
            seen: std::sync::Mutex::new(Vec::new()),
            headers_seen: std::sync::Mutex::new(Vec::new()),
        }
    }
}

#[cfg(test)]
#[async_trait::async_trait]
impl Transport for MockTransport {
    async fn request(
        &self,
        method: &str,
        url: &str,
        depth: Option<&str>,
        extra: &[(&str, &str)],
        body: Option<String>,
    ) -> Result<DavResponse> {
        self.seen
            .lock()
            .unwrap()
            .push((method.to_string(), url.to_string(), body));
        let mut headers: HashMap<String, String> = extra
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        if let Some(d) = depth {
            headers.insert("Depth".into(), d.to_string());
        }
        self.headers_seen.lock().unwrap().push(headers);
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| CoreError::CalDav("mock transport exhausted".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destination_policy_pins_the_configured_origin() {
        let base = parse_dav_url("https://dav.example.org/setup").unwrap();
        for (href, expected) in [
            ("/cal/me", true),
            ("https://dav.example.org:443/contacts", true),
            ("https://dav.example.org:8443/contacts", false),
            ("http://dav.example.org/cal", false),
            ("//other.example.org/cal", false),
            ("https://name@dav.example.org/cal", false),
        ] {
            let target = base.join(href).unwrap();
            assert_eq!(
                trusted_destination(&base, &target, true),
                expected,
                "{href}"
            );
        }
    }

    #[test]
    fn provider_handoffs_require_basic_auth_and_default_tls() {
        for (base, target, allowed) in [
            (
                "https://caldav.fastmail.com",
                "https://carddav.fastmail.com",
                true,
            ),
            (
                "https://caldav.icloud.com",
                "https://p42-caldav.icloud.com",
                true,
            ),
            (
                "https://p42-caldav.icloud.com",
                "https://contacts.icloud.com",
                true,
            ),
            (
                "https://contacts.icloud.com",
                "https://p42-contacts.icloud.com",
                true,
            ),
            (
                "https://contacts.icloud.com",
                "https://example.icloud.com",
                false,
            ),
            (
                "https://contacts.icloud.com",
                "https://p42-contacts.icloud.com:8443",
                false,
            ),
            (
                "https://caldav.fastmail.com",
                "http://carddav.fastmail.com",
                false,
            ),
        ] {
            let base = parse_dav_url(base).unwrap();
            let target = parse_dav_url(target).unwrap();
            assert_eq!(trusted_destination(&base, &target, true), allowed);
            assert!(!trusted_destination(&base, &target, false));
        }
    }
}
