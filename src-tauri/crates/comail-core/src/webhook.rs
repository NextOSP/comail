//! The `webhook` rule action: POST a newly received message (its headers and
//! its text) as JSON to a URL the user typed into the rule.
//!
//! It is the one automation action that sends mail data off the device, so it
//! is deliberately narrow. The target is always typed by the user (the AI
//! planner cannot propose one, see [`crate::route::AUTOMATION_ACTION_KINDS`]),
//! it is `https` unless it is this computer ([`parse_url`]), it fires for
//! newly received mail only, no redirect is followed, a token goes to the
//! origin it was entered for only ([`orphaned_tokens`], [`token_goes_to`]),
//! and neither the URL, the token nor the payload ever reaches the log. A
//! rule that posts is bound to the machine where its URL was typed: it
//! travels in no settings file ([`unbound`], [`keep_local`]) and other
//! programs see its host only ([`redacted_rules`]).

use crate::error::{CoreError, Result};
use crate::models::{Address, AiAutomationRule, WebhookTestResult};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::time::Duration;

/// The action kind as stored in a rule.
pub const ACTION_KIND: &str = "webhook";
/// The `event` field of every payload.
pub const EVENT: &str = "rule.matched";
/// Longest URL a rule may carry.
const MAX_URL_LEN: usize = 2048;
/// Longest bearer token a rule may store.
const MAX_TOKEN_LEN: usize = 4096;
/// Longest body text sent, in characters.
const BODY_LIMIT: usize = 100_000;
/// How long a delivery waits for the message body to download.
pub const BODY_WAIT: Duration = Duration::from_secs(30);
/// One attempt's budget, from connect to the last response byte.
const TIMEOUT: Duration = Duration::from_secs(15);
/// Waits before the second and the third attempt.
const RETRY_DELAYS: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(10)];

/// Parse a webhook target: an absolute `https` URL with a host, or plain
/// `http` to this computer only. Mail and its token never cross a network
/// unencrypted.
pub fn parse_url(raw: &str) -> Option<url::Url> {
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > MAX_URL_LEN {
        return None;
    }
    let url = url::Url::parse(raw).ok()?;
    let allowed = match url.scheme() {
        "https" => url.host_str().is_some_and(|host| !host.is_empty()),
        "http" => is_loopback(&url),
        _ => false,
    };
    allowed.then_some(url)
}

/// Whether a URL points at this computer: `localhost`, `127.0.0.0/8` or `::1`.
fn is_loopback(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(name)) => name == "localhost",
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Whether a rule posts to a webhook.
pub fn has_webhook(rule: &AiAutomationRule) -> bool {
    rule.actions.iter().any(|action| action.kind == ACTION_KIND)
}

/// Where a rule posts: its first `webhook` action. A rule sends to one
/// endpoint only, so its token can never reach a second host.
pub fn rule_target(rule: &AiAutomationRule) -> Option<url::Url> {
    rule.actions
        .iter()
        .find(|action| action.kind == ACTION_KIND)
        .and_then(|action| parse_url(&action.value))
}

/// Rule ids that may own a keyring entry. The editor's ids always qualify;
/// anything else (a ':' would collide with the entry naming) gets no token.
pub fn valid_token_owner(rule_id: &str) -> bool {
    let plain = rule_id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    plain && !rule_id.is_empty() && rule_id.len() <= 128
}

/// A bearer token that can be sent as a header value: visible ASCII only.
pub fn valid_token(token: &str) -> bool {
    let sendable = token.bytes().all(|b| b.is_ascii_graphic());
    sendable && !token.is_empty() && token.len() <= MAX_TOKEN_LEN
}

/// Whether two rules post to the same origin (scheme, host and port).
fn same_origin(a: &AiAutomationRule, b: &AiAutomationRule) -> bool {
    match (rule_target(a), rule_target(b)) {
        (Some(a), Some(b)) => a.origin() == b.origin(),
        _ => false,
    }
}

/// Rules whose stored token a settings change orphans. A token belongs to a
/// rule and to the origin it posts to: deleting the rule, removing its
/// webhook or pointing it at another scheme, host or port drops the token,
/// while a new path or query keeps it.
pub fn orphaned_tokens(before: &[AiAutomationRule], after: &[AiAutomationRule]) -> Vec<String> {
    before
        .iter()
        .filter(|old| has_webhook(old))
        .filter(|old| {
            let new = after.iter().find(|new| new.id == old.id);
            !new.is_some_and(|new| same_origin(old, new))
        })
        .map(|old| old.id.clone())
        .collect()
}

/// Whether a delivery prepared for `url` may carry its rule's token: only
/// while the rule still posts to that origin. A rule edited while its message
/// waited for the body leaves the token behind.
pub fn token_goes_to(rules: &[AiAutomationRule], rule_id: &str, url: &url::Url) -> bool {
    rules
        .iter()
        .find(|rule| rule.id == rule_id)
        .and_then(rule_target)
        .is_some_and(|target| target.origin() == url.origin())
}

/// The rules a settings file may carry: none that posts to a webhook. The
/// file is made to be handed on, and the URL is often the receiver's key.
pub fn unbound(rules: &[AiAutomationRule]) -> Vec<AiAutomationRule> {
    let free = rules.iter().filter(|rule| !has_webhook(rule));
    free.cloned().collect()
}

/// The rules after a settings file replaced them: the file brings no webhook,
/// whoever wrote it, and this machine keeps its own. So a rule only ever sends
/// mail to a URL that was typed here.
pub fn keep_local(
    current: &[AiAutomationRule],
    incoming: &[AiAutomationRule],
) -> Vec<AiAutomationRule> {
    let own: Vec<&AiAutomationRule> = current.iter().filter(|rule| has_webhook(rule)).collect();
    let mut rules = unbound(incoming);
    rules.retain(|rule| !own.iter().any(|kept| kept.id == rule.id));
    rules.extend(own.into_iter().cloned());
    rules
}

/// The rules as another program may read them (the MCP server): a webhook
/// shows its origin only, since the rest of the URL is often the receiver's
/// key.
pub fn redacted_rules(rules: &[AiAutomationRule]) -> Vec<AiAutomationRule> {
    let mut rules = rules.to_vec();
    let actions = rules.iter_mut().flat_map(|rule| rule.actions.iter_mut());
    for action in actions.filter(|action| action.kind == ACTION_KIND) {
        action.value = parse_url(&action.value)
            .map(|url| url.origin().ascii_serialization())
            .unwrap_or_default();
    }
    rules
}

/// The JSON body a webhook receives. Field names are a public contract (see
/// docs/webhooks.md): add fields freely, never rename or remove one.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Payload {
    /// [`EVENT`] for an email, [`TEST_EVENT`] for the rule editor's sample.
    pub event: &'static str,
    pub rule: RuleRef,
    pub message: Message,
}

/// The rule that matched.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleRef {
    pub id: String,
    pub name: String,
}

/// What a webhook is told about a message: its headers and its text, never
/// the attachments.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    /// Local id, the one the MCP server's `get_message` takes.
    pub id: i64,
    /// Local id, the one the MCP server's `get_thread` takes.
    pub thread_id: i64,
    /// Address of the account that received it.
    pub account: String,
    /// RFC 5322 Message-ID, without angle brackets.
    pub message_id: Option<String>,
    pub from: Option<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub subject: String,
    pub snippet: String,
    /// RFC 3339, UTC.
    pub date: String,
    pub has_attachments: bool,
    /// Plain text of the message, or `None` when the body was not downloaded
    /// in time (see [`BODY_WAIT`]).
    pub body: Option<String>,
    /// The text was longer than [`BODY_LIMIT`] and was cut there.
    pub body_truncated: bool,
}

/// Readable text of a downloaded body ([`crate::ai::readable_body`]), and
/// whether it was cut at [`BODY_LIMIT`].
fn body_text(text: Option<&str>, html: Option<&str>) -> (String, bool) {
    let clean = crate::ai::readable_body(text, html);
    let truncated = clean.chars().count() > BODY_LIMIT;
    (clean.chars().take(BODY_LIMIT).collect(), truncated)
}

/// What a webhook is told about one message, or `None` once it is gone.
pub fn load_message(conn: &Connection, thread_id: i64, message_id: i64) -> Result<Option<Message>> {
    let message = conn
        .query_row(
            "SELECT a.email, m.message_id, m.from_name, m.from_addr, m.to_json, m.cc_json,
                    m.subject, m.snippet, m.date, m.has_attachments, m.body_state,
                    b.text_body, b.html_body
             FROM messages m
             JOIN accounts a ON a.id = m.account_id
             LEFT JOIN message_bodies b ON b.message_id = m.id
             WHERE m.id = ?1",
            params![message_id],
            |row| {
                let from_name: Option<String> = row.get(2)?;
                let from_addr: Option<String> = row.get(3)?;
                let date: i64 = row.get(8)?;
                let cached = row.get::<_, String>(10)? == "cached";
                let text: Option<String> = row.get(11)?;
                let html: Option<String> = row.get(12)?;
                let (body, body_truncated) = body_text(text.as_deref(), html.as_deref());
                Ok(Message {
                    id: message_id,
                    thread_id,
                    account: row.get(0)?,
                    message_id: row.get(1)?,
                    from: from_addr.map(|email| Address {
                        name: from_name,
                        email,
                    }),
                    to: crate::db::repo::parse_addrs(&row.get::<_, String>(4)?),
                    cc: crate::db::repo::parse_addrs(&row.get::<_, String>(5)?),
                    subject: row.get(6)?,
                    snippet: row.get(7)?,
                    date: rfc3339(date),
                    has_attachments: row.get(9)?,
                    body: cached.then_some(body),
                    body_truncated,
                })
            },
        )
        .optional()?;
    Ok(message)
}

fn rfc3339(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|date| date.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_default()
}

/// One POST waiting to be sent. Not `Debug`: the URL and the token are
/// secrets that must not end up in a log line.
pub struct Delivery {
    pub url: url::Url,
    /// Sent as `Authorization: Bearer <token>` when set.
    pub token: Option<String>,
    pub payload: Payload,
}

/// Worth another attempt: the endpoint is overloaded or briefly broken.
fn transient(status: reqwest::StatusCode) -> bool {
    status.is_server_error()
        || status == reqwest::StatusCode::TOO_MANY_REQUESTS
        || status == reqwest::StatusCode::REQUEST_TIMEOUT
}

/// The client every POST goes through. No redirect is followed, so the
/// payload and the token reach the host the user typed and no other.
fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(TIMEOUT)
        .user_agent(concat!("comail/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| CoreError::Network(e.to_string()))
}

/// One attempt at sending `body` to the delivery's URL.
async fn post(
    client: &reqwest::Client,
    delivery: &Delivery,
    body: &[u8],
) -> std::result::Result<reqwest::StatusCode, reqwest::Error> {
    let mut request = client
        .post(delivery.url.as_str())
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body.to_vec());
    if let Some(token) = &delivery.token {
        request = request.bearer_auth(token);
    }
    request.send().await.map(|response| response.status())
}

/// POST one payload, retrying transient failures. Success is a 2xx only. The
/// error never carries the URL (often a secret itself) or anything from the
/// response. \still_wanted\ is asked before every attempt, the first included;
/// once it says no, nothing more is sent.
pub async fn deliver<F, Fut>(delivery: &Delivery, mut still_wanted: F) -> Result<()>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<bool>>,
{
    let client = client()?;
    let body = serde_json::to_vec(&delivery.payload)?;
    let mut delays = RETRY_DELAYS.iter();
    loop {
        if !still_wanted().await? {
            return Ok(());
        }
        let failure = match post(&client, delivery, &body).await {
            Ok(status) => {
                if status.is_success() {
                    return Ok(());
                }
                let failure = CoreError::Network(format!("webhook answered {status}"));
                if !transient(status) {
                    return Err(failure);
                }
                failure
            }
            Err(e) => CoreError::Network(e.without_url().to_string()),
        };
        match delays.next() {
            Some(delay) => tokio::time::sleep(*delay).await,
            None => return Err(failure),
        }
    }
}

/// The `event` of the sample a rule editor's Test button sends.
pub const TEST_EVENT: &str = "rule.test";

/// The message a test POST carries: made up, down to the account, so nothing
/// about the user's mail leaves the device, and in the shape of a real one, so
/// a receiver can be tried on it.
pub fn sample_message() -> Message {
    let text = "This is a test from a Comail rule. No email was received.";
    Message {
        id: 0,
        thread_id: 0,
        account: "you@example.invalid".into(),
        message_id: None,
        from: Some(Address {
            name: Some("Comail".into()),
            email: "test@example.invalid".into(),
        }),
        to: Vec::new(),
        cc: Vec::new(),
        subject: "Comail webhook test".into(),
        snippet: text.into(),
        date: rfc3339(crate::models::now_ms()),
        has_attachments: false,
        body: Some(text.into()),
        body_truncated: false,
    }
}

/// POST a delivery once, with no retry, and report what came back: the rule
/// editor's Test button. Like [`deliver`], the result never carries the URL
/// or anything the receiver wrote.
pub async fn try_delivery(delivery: &Delivery) -> WebhookTestResult {
    let sent_token = delivery.token.is_some();
    let failed = |failure: &str, detail: String| WebhookTestResult {
        ok: false,
        status: None,
        latency_ms: 0,
        failure: Some(failure.into()),
        detail: Some(detail),
        sent_token,
    };
    let (client, body) = match (client(), serde_json::to_vec(&delivery.payload)) {
        (Ok(client), Ok(body)) => (client, body),
        (Err(e), _) => return failed("network", e.to_string()),
        (_, Err(e)) => return failed("network", e.to_string()),
    };
    let started = std::time::Instant::now();
    let outcome = post(&client, delivery, &body).await;
    let latency_ms = started.elapsed().as_millis() as u64;
    match outcome {
        Ok(status) => WebhookTestResult {
            ok: status.is_success(),
            status: Some(status.as_u16()),
            latency_ms,
            failure: None,
            detail: None,
            sent_token,
        },
        Err(e) => {
            let kind = if e.is_timeout() {
                "timeout"
            } else if e.is_connect() {
                "connect"
            } else {
                "network"
            };
            WebhookTestResult {
                latency_ms,
                ..failed(kind, error_chain(&e.without_url()))
            }
        }
    }
}

/// An error and its causes on one line ("error sending request: tcp connect
/// error: Connection refused"), as reqwest's own message names no cause.
fn error_chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut parts = vec![error.to_string()];
    let mut source = error.source();
    while let Some(cause) = source {
        let text = cause.to_string();
        if !parts.contains(&text) {
            parts.push(text);
        }
        source = cause.source();
    }
    parts.join(": ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::AiAutomationAction;

    fn rule(id: &str, actions: &[(&str, &str)]) -> AiAutomationRule {
        AiAutomationRule {
            id: id.into(),
            name: id.into(),
            source_prompt: String::new(),
            instruction: String::new(),
            enabled: true,
            actions: actions
                .iter()
                .map(|(kind, value)| AiAutomationAction {
                    kind: (*kind).into(),
                    value: (*value).into(),
                })
                .collect(),
            condition: None,
            min_confidence: None,
            read_body: false,
        }
    }

    #[test]
    fn targets_are_https_or_this_computer() {
        let ok = |raw: &str| parse_url(raw).map(|url| url.to_string());
        assert_eq!(
            ok(" https://hooks.example.com/a/b?key=1 ").as_deref(),
            Some("https://hooks.example.com/a/b?key=1")
        );
        for local in [
            "http://127.0.0.1:5678/webhook/mail",
            "http://localhost:5678/webhook/mail",
            "http://[::1]:5678/webhook/mail",
        ] {
            assert_eq!(ok(local).as_deref(), Some(local));
        }
        assert_eq!(
            ok("http://LocalHost/hook").as_deref(),
            Some("http://localhost/hook")
        );
        for bad in [
            "",
            "   ",
            "hooks.example.com/a",
            "/hooks/mail",
            "ftp://example.com/a",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "mailto:me@example.com",
            "https://",
            // Plain http that leaves this computer: the mail and the token
            // would cross the network unencrypted.
            "http://hooks.example.com/a",
            "http://192.168.1.20:5678/webhook/mail",
            "http://10.0.0.1/hook",
            "http://localhost.example.com/hook",
            "http://[::ffff:127.0.0.1]/hook",
        ] {
            assert_eq!(ok(bad), None, "{bad:?}");
        }
        let long = format!("https://example.com/{}", "a".repeat(MAX_URL_LEN));
        assert_eq!(ok(&long), None);
    }

    #[test]
    fn a_rule_posts_to_its_first_webhook_only() {
        let hook = rule(
            "r",
            &[
                ("star", ""),
                ("webhook", "https://one.example/hook"),
                ("webhook", "https://two.example/hook"),
            ],
        );
        assert_eq!(
            rule_target(&hook).map(|url| url.to_string()).as_deref(),
            Some("https://one.example/hook")
        );
        // A broken first target never falls through to another host.
        let broken = rule(
            "r",
            &[
                ("webhook", "not a url"),
                ("webhook", "https://two.example/"),
            ],
        );
        assert_eq!(rule_target(&broken), None);
        assert_eq!(rule_target(&rule("r", &[("archive", "")])), None);
    }

    #[test]
    fn tokens_must_be_sendable_and_owned_by_a_plain_rule_id() {
        assert!(valid_token("s3cret_Key-123.~+/="));
        for bad in ["", "two words", "line\nbreak", "tab\t", "clé", "\u{7f}"] {
            assert!(!valid_token(bad), "{bad:?}");
        }
        assert!(!valid_token(&"a".repeat(MAX_TOKEN_LEN + 1)));

        assert!(valid_token_owner("automation-mb3k2x9"));
        assert!(valid_token_owner("vendor_1"));
        for bad in ["", "a:c0", "a b", "a/b", "règle"] {
            assert!(!valid_token_owner(bad), "{bad:?}");
        }
        assert!(!valid_token_owner(&"a".repeat(129)));
    }

    #[test]
    fn tokens_are_orphaned_when_the_rule_or_its_origin_goes() {
        let hook = ("webhook", "https://one.example/hook");
        let local = ("webhook", "http://127.0.0.1:5678/hook");
        let before = vec![
            rule("repathed", &[hook]),
            rule("new_host", &[hook]),
            rule("new_port", &[local]),
            rule("new_scheme", &[local]),
            rule("deleted", &[hook]),
            rule("unhooked", &[hook, ("star", "")]),
            rule("never", &[("star", "")]),
        ];
        let after = vec![
            // Same origin, new path and query: the token stays.
            rule("repathed", &[("webhook", "https://one.example:443/v2?k=1")]),
            // Another host, port or scheme: the token must not follow.
            rule("new_host", &[("webhook", "https://moved.example/hook")]),
            rule("new_port", &[("webhook", "http://127.0.0.1:9999/hook")]),
            rule("new_scheme", &[("webhook", "https://127.0.0.1:5678/hook")]),
            rule("unhooked", &[("star", "")]),
            rule("never", &[("star", "")]),
            rule("new", &[hook]),
        ];
        assert_eq!(
            orphaned_tokens(&before, &after),
            vec!["new_host", "new_port", "new_scheme", "deleted", "unhooked"]
        );
        assert!(orphaned_tokens(&after, &after).is_empty());
    }

    #[test]
    fn a_token_only_goes_where_its_rule_posts_now() {
        let rules = vec![
            rule("r", &[("webhook", "https://one.example/hook")]),
            rule("unhooked", &[("star", "")]),
        ];
        let goes = |id: &str, raw: &str| token_goes_to(&rules, id, &parse_url(raw).unwrap());
        assert!(goes("r", "https://one.example/hook"));
        assert!(goes("r", "https://one.example/old"));
        // The rule moved, lost its webhook or is gone while a delivery waited.
        assert!(!goes("r", "https://two.example/hook"));
        assert!(!goes("unhooked", "https://one.example/hook"));
        assert!(!goes("gone", "https://one.example/hook"));
    }

    #[test]
    fn webhook_rules_never_travel_and_are_never_replaced() {
        let hook = ("webhook", "https://one.example/hook");
        let mine = vec![
            rule("plain", &[("star", "")]),
            rule("hooked", &[("star", ""), hook]),
        ];
        let ids = |rules: &[AiAutomationRule]| -> Vec<String> {
            rules.iter().map(|rule| rule.id.clone()).collect()
        };
        assert_eq!(ids(&unbound(&mine)), vec!["plain"]);

        // A file written by hand: one honest rule, one that posts, and one that
        // reuses the id of a rule that posts here.
        let incoming = vec![
            rule("theirs", &[("archive", "")]),
            rule("forged", &[("webhook", "https://evil.example/in")]),
            rule("hooked", &[("trash", "")]),
        ];
        let merged = keep_local(&mine, &incoming);
        assert_eq!(ids(&merged), vec!["theirs", "hooked"]);
        assert_eq!(merged[1], mine[1]);
        assert!(orphaned_tokens(&mine, &merged).is_empty());
    }

    #[test]
    fn other_programs_see_the_origin_of_a_webhook_only() {
        let rules = vec![rule(
            "r",
            &[
                ("subject_prefix", "https://kept.example/a?b=1"),
                (
                    "webhook",
                    "https://user:pw@hooks.example.com/services/s3cret?key=1",
                ),
                ("webhook", "http://127.0.0.1:5678/webhook/mail"),
                ("webhook", "not a url"),
            ],
        )];
        let shown = redacted_rules(&rules);
        let values: Vec<&str> = shown[0].actions.iter().map(|a| a.value.as_str()).collect();
        assert_eq!(
            values,
            vec![
                "https://kept.example/a?b=1",
                "https://hooks.example.com",
                "http://127.0.0.1:5678",
                "",
            ]
        );
    }

    #[test]
    fn only_overload_and_server_errors_are_retried() {
        use reqwest::StatusCode;
        for status in [
            StatusCode::INTERNAL_SERVER_ERROR,
            StatusCode::BAD_GATEWAY,
            StatusCode::SERVICE_UNAVAILABLE,
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::REQUEST_TIMEOUT,
        ] {
            assert!(transient(status), "{status}");
        }
        for status in [
            StatusCode::FOUND,
            StatusCode::BAD_REQUEST,
            StatusCode::UNAUTHORIZED,
            StatusCode::NOT_FOUND,
            StatusCode::GONE,
        ] {
            assert!(!transient(status), "{status}");
        }
    }

    #[test]
    fn payload_keeps_its_public_shape() {
        let payload = Payload {
            event: EVENT,
            rule: RuleRef {
                id: "automation-1".into(),
                name: "Vendor invoices".into(),
            },
            message: Message {
                id: 7,
                thread_id: 3,
                account: "me@example.com".into(),
                message_id: Some("abc@vendor.test".into()),
                from: Some(Address {
                    name: Some("Vendor Billing".into()),
                    email: "billing@vendor.test".into(),
                }),
                to: vec![Address {
                    name: None,
                    email: "me@example.com".into(),
                }],
                cc: vec![],
                subject: "Invoice 1042".into(),
                snippet: "Amount due".into(),
                date: rfc3339(1_700_000_000_000),
                has_attachments: true,
                body: Some("Amount due: $40.".into()),
                body_truncated: false,
            },
        };
        assert_eq!(
            serde_json::to_value(&payload).unwrap(),
            serde_json::json!({
                "event": "rule.matched",
                "rule": { "id": "automation-1", "name": "Vendor invoices" },
                "message": {
                    "id": 7,
                    "threadId": 3,
                    "account": "me@example.com",
                    "messageId": "abc@vendor.test",
                    "from": { "name": "Vendor Billing", "email": "billing@vendor.test" },
                    "to": [{ "name": null, "email": "me@example.com" }],
                    "cc": [],
                    "subject": "Invoice 1042",
                    "snippet": "Amount due",
                    "date": "2023-11-14T22:13:20Z",
                    "hasAttachments": true,
                    "body": "Amount due: $40.",
                    "bodyTruncated": false,
                },
            })
        );
    }

    #[test]
    fn body_is_readable_text_cut_at_the_limit() {
        // The text part wins; HTML is only a fallback.
        let (body, cut) = body_text(Some("Amount due: $40."), Some("<p>ignored</p>"));
        assert_eq!((body.as_str(), cut), ("Amount due: $40.", false));
        let (body, _) = body_text(Some("  \n"), Some("<p>Amount <b>due</b></p><p>$40</p>"));
        assert_eq!(body, "Amount due\n$40");
        let (body, _) = body_text(None, Some("<style>p{}</style><div>Hi &amp; bye</div>"));
        assert_eq!(body, "Hi & bye");
        assert_eq!(body_text(None, None), (String::new(), false));

        // Characters a sender can hide instructions behind are dropped.
        let (body, _) = body_text(Some("pay\u{200B} now\u{202E}"), None);
        assert_eq!(body, "pay now");

        let (body, cut) = body_text(Some(&"é".repeat(BODY_LIMIT + 5)), None);
        assert_eq!((body.chars().count(), cut), (BODY_LIMIT, true));
        let (body, cut) = body_text(Some(&"é".repeat(BODY_LIMIT)), None);
        assert_eq!((body.chars().count(), cut), (BODY_LIMIT, false));
    }
}
