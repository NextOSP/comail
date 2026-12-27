//! Thin wrapper around async-imap. Everything the sync engine needs goes
//! through `ImapSession`, so async-imap API churn stays contained here.
//!
//! v1 keeps the protocol surface small: no CONDSTORE/QRESYNC - incremental
//! sync is done with new-UID fetches, windowed flag polls, and UID-set
//! reconciliation, which is correct on every server.

use crate::error::{CoreError, Result};
use crate::mime::{self, MimePlan};
use crate::models::ImapSecurity;
use futures::StreamExt;
use std::future::Future;
use std::time::Duration;
use tokio::net::TcpStream;

// async-imap with runtime-tokio speaks tokio's AsyncRead/AsyncWrite natively.
pub type ImapStream = crate::mail_tls::SecureStream;
pub type ReconcileStamp = ((Option<i64>, Option<i64>, u32), std::time::Instant);

pub struct Session {
    inner: async_imap::Session<ImapStream>,
    caps: Option<crate::provider::ServerCaps>,
    pub reconcile_stamps: std::collections::HashMap<String, ReconcileStamp>,
}
impl std::ops::Deref for Session {
    type Target = async_imap::Session<ImapStream>;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}
impl std::ops::DerefMut for Session {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}
impl Session {
    pub async fn server_caps(&mut self) -> Result<crate::provider::ServerCaps> {
        if let Some(caps) = &self.caps {
            return Ok(caps.clone());
        }
        let caps = crate::provider::ServerCaps::from_session(&mut self.inner).await?;
        self.caps = Some(caps.clone());
        Ok(caps)
    }
}

mod identity;
pub(crate) use identity::append_sent;
pub mod utf7;
pub use identity::{
    FetchedIdentity, fetch_identities, fetch_stable_identities, search_remote_identities,
    uid_search_remote_key, verify_remote_key,
};

/// Metadata and mutation commands must never be able to wedge a sync actor.
pub const METADATA_TIMEOUT: Duration = Duration::from_secs(30);
/// Background message-content reads are allowed a little longer, but remain
/// bounded so a throttled server cannot pin a worker forever.
pub const CONTENT_TIMEOUT: Duration = Duration::from_secs(60);
/// User-requested attachment reads may be large and get a larger deadline.
pub const ATTACHMENT_TIMEOUT: Duration = Duration::from_secs(120);

async fn with_deadline<T, F>(label: &'static str, timeout: Duration, future: F) -> Result<T>
where
    F: Future<Output = Result<T>>,
{
    tokio::time::timeout(timeout, future).await.map_err(|_| {
        tracing::warn!(
            operation = label,
            seconds = timeout.as_secs(),
            "imap operation timed out"
        );
        CoreError::Imap(format!("{label} timed out after {}s", timeout.as_secs()))
    })?
}

/// async-imap reports a server response its parser rejects as an io error
/// whose text is `"{nom error:?} during parsing of {read buffer:?}"`. Both
/// halves are raw protocol bytes, i.e. the fetched message headers (From, To,
/// Subject, Message-ID, ...).
const RAW_RESPONSE_MARKER: &str = " during parsing of ";

/// Prefix of the `CoreError::Imap` text for a response the parser rejected.
/// [`unparseable_response`] keys on it.
const UNPARSEABLE_RESPONSE: &str = "io: unparseable server response";

/// The UID of the FETCH response async-imap failed to parse, read from the
/// `{buffer:?}` half of its error text. The parser consumes every response it
/// reads, so the buffer starts with the rejected one. Only the items before
/// the first body item or literal are searched: those hold no message
/// content, so a crafted header or filename can't spoof the UID.
fn rejected_fetch_uid(raw: &str) -> Option<u32> {
    let rest = raw.strip_prefix("\"* ")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let items = rest
        .get(digits..)?
        .strip_prefix(" FETCH (")
        .filter(|_| digits > 0)?;
    let end = ["BODY", "ENVELOPE", "{", "\\r\\n"]
        .iter()
        .filter_map(|stop| items.find(stop))
        .min()
        .unwrap_or(items.len());
    let mut tokens = items[..end]
        .split([' ', '(', ')'])
        .filter(|t| !t.is_empty());
    while let Some(token) = tokens.next() {
        if token.eq_ignore_ascii_case("UID") {
            return tokens.next()?.parse().ok();
        }
    }
    None
}

/// Log-safe text for an async-imap error. Server status text (NO/BAD), io and
/// connection errors keep their usual wording, which callers classify on.
/// Errors that carry raw server data are reduced to their kind and byte
/// length, so neither `CoreError` text, the `sync_failures` ledger nor the
/// diagnostics log ever receives message content. A rejected FETCH response
/// keeps its UID, which lets sync set that one message aside.
fn log_safe_imap_error(error: &async_imap::error::Error) -> String {
    use async_imap::error::{Error as E, ParseError as P};
    match error {
        E::Io(io) => {
            let text = io.to_string();
            if let Some((_, raw)) = text.split_once(RAW_RESPONSE_MARKER) {
                match rejected_fetch_uid(raw) {
                    Some(uid) => format!(
                        "{UNPARSEABLE_RESPONSE} for UID {uid} ({} bytes withheld)",
                        text.len()
                    ),
                    None => format!("{UNPARSEABLE_RESPONSE} ({} bytes withheld)", text.len()),
                }
            } else {
                error.to_string()
            }
        }
        E::Parse(P::Invalid(bytes)) => format!(
            "parse: invalid status response ({} bytes withheld)",
            bytes.len()
        ),
        E::Parse(P::Unexpected(text)) => {
            format!("parse: unexpected response ({} bytes withheld)", text.len())
        }
        E::Parse(P::Authentication(text, _)) => format!(
            "parse: unreadable authentication challenge ({} bytes withheld)",
            text.len()
        ),
        E::Parse(P::DataNotUtf8(bytes, _)) => format!(
            "parse: non-UTF-8 response data ({} bytes withheld)",
            bytes.len()
        ),
        E::Parse(P::ExpectedResponseNotFound(_))
        | E::Bad(_)
        | E::No(_)
        | E::ConnectionLost
        | E::Validate(_)
        | E::Append => error.to_string(),
        _ => "unrecognized IMAP client error".into(),
    }
}

/// The only way an async-imap error becomes a `CoreError`; see
/// [`log_safe_imap_error`].
pub(crate) fn imap_error(error: async_imap::error::Error) -> CoreError {
    CoreError::Imap(log_safe_imap_error(&error))
}

/// `Some` when `error` is a server response the IMAP parser rejected, holding
/// the UID of the message it belonged to when that could be read. The session
/// that returned it is unusable: async-imap can't step past the response, so
/// every later command on it fails the same way. Reconnect before going on.
pub fn unparseable_response(error: &CoreError) -> Option<Option<u32>> {
    let CoreError::Imap(text) = error else {
        return None;
    };
    let rest = text.strip_prefix(UNPARSEABLE_RESPONSE)?;
    Some(
        rest.strip_prefix(" for UID ")
            .and_then(|uid| uid.split(' ').next())
            .and_then(|uid| uid.parse().ok()),
    )
}

pub use crate::mail_tls::{tls_connector, tls_insecure};

#[derive(Clone)]
pub enum ImapCredentials {
    Password { user: String, password: String },
    XOAuth2 { user: String, access_token: String },
}

struct XOAuth2Authenticator {
    response: String,
    /// The initial client response is sent exactly once. Any further challenge
    /// is the server's SASL *error* response, which must be answered per RFC.
    sent_initial: bool,
}

/// Exchange Online sometimes accepts the OAuth identity but fails to attach
/// the resulting IMAP session to the mailbox, returning this exact response.
/// That is a transient mailbox/backend failure, not evidence that the refresh
/// token was revoked. Keep it out of `Auth` so the sync actor uses its normal
/// reconnect backoff instead of pausing indefinitely in `needs_reauth`.
/// The connection broke during sign-in (reset, broken pipe, closed): the
/// server never answered the credentials, so this says nothing about them.
/// Treat it as offline and retry, never as "signed out" (a reset while
/// logging in marked a password account as needing sign-in again).
fn connection_dropped(e: &async_imap::error::Error) -> bool {
    matches!(
        e,
        async_imap::error::Error::Io(_) | async_imap::error::Error::ConnectionLost
    )
}

fn xoauth2_error(detail: String) -> CoreError {
    let message = format!("imap xoauth2: {detail}");
    if detail
        .to_ascii_lowercase()
        .contains("user is authenticated but not connected")
    {
        CoreError::Imap(message)
    } else {
        CoreError::Auth(message)
    }
}

impl async_imap::Authenticator for XOAuth2Authenticator {
    type Response = String;
    fn process(&mut self, challenge: &[u8]) -> Self::Response {
        if !self.sent_initial {
            // First challenge (empty `+`): send the base64 XOAUTH2 credential.
            self.sent_initial = true;
            return self.response.clone();
        }
        // Auth failed: the server sent an error challenge (a base64 JSON blob
        // like {"status":"...","schemes":"Bearer",...}). Per SASL XOAUTH2
        // (RFC 7628) the client MUST reply with an EMPTY response so the server
        // can emit the tagged `NO <reason>`. Echoing the credential again makes
        // Gmail/Outlook keep issuing error challenges, deadlocking the exchange
        // until the socket times out (the "sync never starts" hang).
        tracing::warn!(
            challenge = %String::from_utf8_lossy(challenge),
            "imap xoauth2: server rejected token; replying empty to surface the error"
        );
        String::new()
    }
}

/// What Comail sends with the IMAP ID command (RFC 2971): the program's name,
/// version and project page. Nothing about the user, account or machine.
const CLIENT_ID: [(&str, Option<&str>); 3] = [
    ("name", Some("Slim Email")),
    ("version", Some(env!("CARGO_PKG_VERSION"))),
    (
        "support-url",
        Some("https://github.com/DeanOpen/slim-email"),
    ),
];

pub async fn connect(host: &str, port: u16, creds: ImapCredentials) -> Result<Session> {
    connect_with_security(host, port, creds, ImapSecurity::Tls, None).await
}

pub async fn connect_with_security(
    host: &str,
    port: u16,
    creds: ImapCredentials,
    security: ImapSecurity,
    trusted_certificate: Option<&str>,
) -> Result<Session> {
    // Bound the whole handshake so a silent stall (server never sends the
    // greeting, or an AUTHENTICATE that never gets a tagged response) surfaces
    // as an error instead of hanging the sync actor forever.
    const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
    tokio::time::timeout(
        CONNECT_TIMEOUT,
        connect_inner(host, port, creds, security, trusted_certificate),
    )
    .await
    .map_err(|_| {
        tracing::warn!(%host, port, "imap connect: timed out after 30s");
        CoreError::Imap(format!("connect {host}:{port}: timed out"))
    })?
}

async fn connect_inner(
    host: &str,
    port: u16,
    creds: ImapCredentials,
    security: ImapSecurity,
    trusted_certificate: Option<&str>,
) -> Result<Session> {
    let connector = crate::mail_tls::connector(trusted_certificate)?;
    tracing::debug!(%host, port, "imap connect: opening TCP");
    let tcp = TcpStream::connect((host, port))
        .await
        .map_err(|e| CoreError::Imap(format!("connect {host}:{port}: {e}")))?;
    tcp.set_nodelay(true).ok();
    let tcp = if security == ImapSecurity::Starttls {
        let mut client = async_imap::Client::new(tcp);
        read_greeting(&mut client, host).await?;
        // A rejected upgrade ends the connection. Never authenticate in cleartext.
        client
            .run_command_and_check_ok("STARTTLS", None)
            .await
            .map_err(|e| CoreError::Tls(format!("IMAP STARTTLS: {}", log_safe_imap_error(&e))))?;
        client.into_inner()
    } else {
        tcp
    };
    tracing::debug!(%host, "imap connect: TCP up, starting TLS");
    let tls = connector.connect(host, tcp).await?;
    tracing::debug!(%host, "imap connect: TLS up, reading greeting");
    let mut client = async_imap::Client::new(tls);
    // STARTTLS keeps the original greeting; the server sends no second greeting.
    if security == ImapSecurity::Tls {
        read_greeting(&mut client, host).await?;
    }

    let session = match creds {
        ImapCredentials::Password { user, password } => {
            client.login(&user, &password).await.map_err(|(e, _)| {
                let message = format!("imap login: {}", log_safe_imap_error(&e));
                if connection_dropped(&e) {
                    CoreError::Network(message)
                } else {
                    CoreError::Auth(message)
                }
            })?
        }
        ImapCredentials::XOAuth2 { user, access_token } => {
            let auth = XOAuth2Authenticator {
                response: crate::oauth::xoauth2::raw_response(&user, &access_token),
                sent_initial: false,
            };
            client
                .authenticate("XOAUTH2", auth)
                .await
                .map_err(|(e, _)| {
                    if connection_dropped(&e) {
                        CoreError::Network(format!("imap xoauth2: {}", log_safe_imap_error(&e)))
                    } else {
                        xoauth2_error(log_safe_imap_error(&e))
                    }
                })?
        }
    };
    tracing::debug!(%host, "imap connect: authenticated");
    let mut session = Session {
        inner: session,
        caps: None,
        reconcile_stamps: Default::default(),
    };
    // RFC 2971 ID: say which client this is when the server offers it.
    // NetEase (163.com, 126.com) refuses SELECT with "Unsafe Login" until a
    // client has. If CAPABILITY fails, skip ID; the next command reports the
    // problem as before.
    if session.server_caps().await.is_ok_and(|caps| caps.id) {
        session
            .inner
            .id(CLIENT_ID)
            .await
            .map_err(|e| CoreError::Imap(format!("imap ID: {}", log_safe_imap_error(&e))))?;
    }
    Ok(session)
}

async fn read_greeting<T>(client: &mut async_imap::Client<T>, host: &str) -> Result<()>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + std::fmt::Debug,
{
    match client.read_response().await {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(CoreError::Imap(format!(
            "{host}: connection closed before IMAP greeting"
        ))),
        Err(e) => {
            let detail = log_safe_imap_error(&async_imap::error::Error::Io(e));
            Err(CoreError::Imap(format!(
                "{host}: reading greeting: {detail}"
            )))
        }
    }
}

#[derive(Debug, Clone)]
pub struct RemoteFolder {
    pub name: String,
    pub delimiter: Option<String>,
    /// Lowercased attributes, e.g. "\\sent", "\\noselect".
    pub attributes: Vec<String>,
}

pub async fn list_folders(session: &mut Session) -> Result<Vec<RemoteFolder>> {
    with_deadline("LIST", METADATA_TIMEOUT, list_folders_inner(session)).await
}

async fn list_folders_inner(session: &mut Session) -> Result<Vec<RemoteFolder>> {
    let mut out = Vec::new();
    {
        let mut stream = session
            .list(Some(""), Some("*"))
            .await
            .map_err(imap_error)?;
        while let Some(item) = stream.next().await {
            let name = item.map_err(imap_error)?;
            let attributes = name
                .attributes()
                .iter()
                .map(|a| format!("{a:?}").to_lowercase())
                .collect();
            out.push(RemoteFolder {
                name: name.name().to_string(),
                delimiter: name.delimiter().map(|d| d.to_string()),
                attributes,
            });
        }
    }
    Ok(out)
}

#[derive(Debug, Clone)]
pub struct SelectedFolder {
    pub uid_validity: Option<i64>,
    pub uid_next: Option<i64>,
    pub exists: u32,
}

pub async fn select(session: &mut Session, folder: &str) -> Result<SelectedFolder> {
    with_deadline("SELECT", METADATA_TIMEOUT, select_inner(session, folder)).await
}

async fn select_inner(session: &mut Session, folder: &str) -> Result<SelectedFolder> {
    let mb = session.select(folder).await.map_err(imap_error)?;
    Ok(SelectedFolder {
        uid_validity: mb.uid_validity.map(|v| v as i64),
        uid_next: mb.uid_next.map(|v| v as i64),
        exists: mb.exists,
    })
}

/// The lowest and highest UID in the selected folder, or `None` when it holds
/// no messages. One `FETCH 1,* (UID)`: message 1 always has the lowest UID
/// and `*` the highest (RFC 3501, 2.3.1.2).
pub async fn uid_bounds<T>(
    session: &mut async_imap::Session<T>,
    exists: u32,
) -> Result<Option<(u32, u32)>>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    if exists == 0 {
        return Ok(None);
    }
    with_deadline("FETCH UID bounds", METADATA_TIMEOUT, async {
        let mut bounds: Option<(u32, u32)> = None;
        let mut stream = session.fetch("1,*", "(UID)").await.map_err(imap_error)?;
        while let Some(item) = stream.next().await {
            if let Some(uid) = item.map_err(imap_error)?.uid {
                bounds =
                    Some(bounds.map_or((uid, uid), |(low, high)| (low.min(uid), high.max(uid))));
            }
        }
        Ok(bounds)
    })
    .await
}

#[derive(Debug, Clone, Default)]
pub struct FetchedFlags {
    pub seen: bool,
    pub flagged: bool,
    pub draft: bool,
    pub deleted: bool,
    /// Custom IMAP keywords (used to round-trip user labels).
    pub keywords: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct FetchedHeader {
    pub uid: u32,
    pub flags: FetchedFlags,
    pub gm_msgid: Option<String>,
    /// Gmail's X-GM-THRID, when the server supports X-GM-EXT-1.
    pub gm_thrid: Option<String>,
    pub internal_date_ms: Option<i64>,
    pub size: Option<u32>,
    pub header_bytes: Vec<u8>,
    /// Derived from BODYSTRUCTURE so the list can flag attachments before the
    /// full body is ever downloaded.
    pub has_attachments: bool,
    /// Selective-fetch plan derived from BODYSTRUCTURE. `None` means the
    /// server omitted or could not parse BODYSTRUCTURE; callers may retry or
    /// fall back only when the user explicitly opens the message.
    pub mime_plan: Option<MimePlan>,
}

fn flags_of(fetch: &async_imap::types::Fetch) -> FetchedFlags {
    let mut f = FetchedFlags::default();
    for flag in fetch.flags() {
        match flag {
            async_imap::types::Flag::Seen => f.seen = true,
            async_imap::types::Flag::Flagged => f.flagged = true,
            async_imap::types::Flag::Draft => f.draft = true,
            async_imap::types::Flag::Deleted => f.deleted = true,
            async_imap::types::Flag::Custom(name) => f.keywords.push(name.to_string()),
            _ => {}
        }
    }
    f
}

const HEADER_FIELDS: &str = "BODY.PEEK[HEADER.FIELDS (MESSAGE-ID IN-REPLY-TO REFERENCES SUBJECT FROM REPLY-TO TO CC BCC DATE LIST-ID LIST-UNSUBSCRIBE LIST-UNSUBSCRIBE-POST PRECEDENCE AUTO-SUBMITTED)]";

const HEADERS: &str = "UID FETCH headers";

/// Whether the server went silent in the middle of a header fetch.
pub fn headers_stalled(error: &CoreError) -> bool {
    matches!(error, CoreError::Imap(text) if text.starts_with(HEADERS) && text.contains(" timed out after "))
}

/// Fetch envelope headers + flags for a UID set (e.g. "100:200" or "5,7,9").
pub async fn fetch_headers(
    session: &mut Session,
    uid_set: &str,
    behavior: &dyn crate::provider::MailboxBehavior,
) -> Result<Vec<FetchedHeader>> {
    fetch_headers_inner(session, uid_set, behavior, true).await
}

/// [`fetch_headers`] without BODYSTRUCTURE, for a message whose structure the
/// IMAP parser rejects. Its `mime_plan` is `None`, so the body is planned
/// later or read in full when the message is opened.
pub async fn fetch_headers_without_structure(
    session: &mut Session,
    uid_set: &str,
    behavior: &dyn crate::provider::MailboxBehavior,
) -> Result<Vec<FetchedHeader>> {
    fetch_headers_inner(session, uid_set, behavior, false).await
}

/// The header FETCH items, separated by exactly one space. Outlook answers a
/// list with a doubled space (an empty provider item, for one) with no
/// messages and no error, so sync would step past mail it never saved.
fn header_fetch_query(identity_items: &[&str], with_structure: bool) -> String {
    let mut items = vec!["UID", "FLAGS", "INTERNALDATE", "RFC822.SIZE"];
    if with_structure {
        items.push("BODYSTRUCTURE");
    }
    items.extend(
        identity_items
            .iter()
            .copied()
            .filter(|item| !item.is_empty() && *item != "EMAILID"),
    );
    items.push(HEADER_FIELDS);
    format!("({})", items.join(" "))
}

async fn fetch_headers_inner(
    session: &mut Session,
    uid_set: &str,
    behavior: &dyn crate::provider::MailboxBehavior,
    with_structure: bool,
) -> Result<Vec<FetchedHeader>> {
    let query = header_fetch_query(behavior.identity_fetch_items(), with_structure);
    let mut out = Vec::new();
    {
        // The limit is for silence, not for the whole answer: Outlook can take
        // minutes over hundreds of messages while it keeps sending them.
        let mut stream = with_deadline(HEADERS, METADATA_TIMEOUT, async {
            session.uid_fetch(uid_set, &query).await.map_err(imap_error)
        })
        .await?;
        while let Some(fetch) = with_deadline(HEADERS, METADATA_TIMEOUT, async {
            stream.next().await.transpose().map_err(imap_error)
        })
        .await?
        {
            let Some(uid) = fetch.uid else { continue };
            let mime_plan = fetch.bodystructure().map(mime::plan_bodystructure);
            out.push(FetchedHeader {
                uid,
                flags: flags_of(&fetch),
                gm_msgid: crate::provider::gmail_id(&fetch).map(|id| id.to_string()),
                gm_thrid: None,
                internal_date_ms: fetch.internal_date().map(|d| d.timestamp_millis()),
                size: fetch.size,
                header_bytes: fetch.header().map(|h| h.to_vec()).unwrap_or_default(),
                has_attachments: mime_plan
                    .as_ref()
                    .is_some_and(MimePlan::has_file_attachments),
                mime_plan,
            });
        }
    }
    // A second, numbers-only FETCH: async-imap cannot hand X-GM-THRID back
    // from the header FETCH above.
    if behavior.fetches_gmail_thread_ids() && !out.is_empty() {
        let thread_ids = identity::fetch_gmail_thread_ids(&mut session.inner, uid_set).await?;
        for header in &mut out {
            header.gm_thrid = thread_ids.get(&header.uid).map(|id| id.to_string());
        }
    }
    Ok(out)
}

/// A BODYSTRUCTURE-derived selective-fetch plan for one remote UID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedMimePlan {
    pub uid: u32,
    pub plan: MimePlan,
}

const MIME_PLAN_QUERY: &str = "(UID BODYSTRUCTURE)";

async fn fetch_mime_plans_batch_inner(
    session: &mut Session,
    uids: &[u32],
) -> Result<Vec<FetchedMimePlan>> {
    let uid_set = normalized_uid_set(uids)?;
    if uid_set.is_empty() {
        return Ok(Vec::new());
    }
    let requested: std::collections::HashSet<u32> = uids.iter().copied().collect();
    let mut result = std::collections::BTreeMap::<u32, MimePlan>::new();
    let mut stream = session
        .uid_fetch(&uid_set, MIME_PLAN_QUERY)
        .await
        .map_err(imap_error)?;
    while let Some(item) = stream.next().await {
        let fetch = item.map_err(imap_error)?;
        let Some(uid) = fetch.uid.filter(|uid| requested.contains(uid)) else {
            continue;
        };
        if let Some(bodystructure) = fetch.bodystructure() {
            result.insert(uid, mime::plan_bodystructure(bodystructure));
        }
    }
    Ok(result
        .into_iter()
        .map(|(uid, plan)| FetchedMimePlan { uid, plan })
        .collect())
}

/// Fetch only UID + BODYSTRUCTURE for several messages in one metadata
/// command. Results are sorted by UID; vanished UIDs or responses without a
/// usable BODYSTRUCTURE are absent.
pub async fn fetch_mime_plans_batch(
    session: &mut Session,
    uids: &[u32],
) -> Result<Vec<FetchedMimePlan>> {
    with_deadline(
        "UID FETCH MIME plans batch",
        METADATA_TIMEOUT,
        fetch_mime_plans_batch_inner(session, uids),
    )
    .await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedSection {
    pub section: String,
    /// The bytes returned for `BODY.PEEK[<section>.MIME]`.
    pub mime_header: Vec<u8>,
    /// The still-transfer-encoded bytes returned for `BODY.PEEK[<section>]`.
    pub body: Vec<u8>,
}

/// Selectively fetched MIME sections for one UID in a multi-message FETCH.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedMessageSections {
    pub uid: u32,
    pub sections: Vec<FetchedSection>,
}

fn section_numbers(section: &str) -> Result<Vec<u32>> {
    if section.is_empty() {
        return Err(CoreError::Imap("empty IMAP body section".into()));
    }
    section
        .split('.')
        .map(|part| {
            part.parse::<u32>()
                .ok()
                .filter(|value| *value > 0)
                .ok_or_else(|| CoreError::Imap(format!("invalid IMAP body section: {section}")))
        })
        .collect()
}

fn section_paths(sections: &[String]) -> Result<Vec<(String, Vec<u32>)>> {
    sections
        .iter()
        .map(|section| Ok((section.clone(), section_numbers(section)?)))
        .collect()
}

fn section_fetch_query(paths: &[(String, Vec<u32>)]) -> String {
    format!(
        "(UID {})",
        paths
            .iter()
            .flat_map(|(section, _)| {
                [
                    format!("BODY.PEEK[{section}.MIME]"),
                    format!("BODY.PEEK[{section}]"),
                ]
            })
            .collect::<Vec<_>>()
            .join(" ")
    )
}

fn normalized_uid_set(uids: &[u32]) -> Result<String> {
    if uids.contains(&0) {
        return Err(CoreError::Imap("IMAP UID must be greater than zero".into()));
    }
    let mut sorted = uids.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    Ok(uid_set(&sorted))
}

async fn fetch_sections_batch_inner(
    session: &mut Session,
    uids: &[u32],
    sections: &[String],
) -> Result<Vec<FetchedMessageSections>> {
    use async_imap::imap_proto::{MessageSection, SectionPath};

    // Validate both interpolated command components before touching the
    // session. UIDs are numeric, sorted, and de-duplicated; sections accept
    // only positive dot-separated integers.
    let paths = section_paths(sections)?;
    let uid_set = normalized_uid_set(uids)?;
    if paths.is_empty() || uid_set.is_empty() {
        return Ok(Vec::new());
    }
    let query = section_fetch_query(&paths);
    let requested: std::collections::HashSet<u32> = uids.iter().copied().collect();

    let mut result = std::collections::BTreeMap::<u32, Vec<FetchedSection>>::new();
    let mut stream = session
        .uid_fetch(&uid_set, &query)
        .await
        .map_err(imap_error)?;
    while let Some(item) = stream.next().await {
        let fetch = item.map_err(imap_error)?;
        let Some(uid) = fetch.uid.filter(|uid| requested.contains(uid)) else {
            continue;
        };
        let fetched = result.entry(uid).or_default();
        for (section, numbers) in &paths {
            let body_path = SectionPath::Part(numbers.clone(), None);
            let mime_path = SectionPath::Part(numbers.clone(), Some(MessageSection::Mime));
            if let Some(body) = fetch.section(&body_path) {
                // A duplicate response for the same UID should not duplicate
                // a section in the public result.
                if fetched.iter().any(|item| item.section == *section) {
                    continue;
                }
                fetched.push(FetchedSection {
                    section: section.clone(),
                    mime_header: fetch
                        .section(&mime_path)
                        .map(ToOwned::to_owned)
                        .unwrap_or_default(),
                    body: body.to_vec(),
                });
            }
        }
    }
    Ok(result
        .into_iter()
        .map(|(uid, sections)| FetchedMessageSections { uid, sections })
        .collect())
}

/// Fetch the same planned readable MIME sections for several messages in one
/// UID FETCH command. Missing/expunged UIDs are absent from the result.
pub async fn fetch_content_sections_batch(
    session: &mut Session,
    uids: &[u32],
    sections: &[String],
) -> Result<Vec<FetchedMessageSections>> {
    with_deadline(
        "UID FETCH content sections batch",
        CONTENT_TIMEOUT,
        fetch_sections_batch_inner(session, uids, sections),
    )
    .await
}

/// Fetch only the planned readable MIME sections for one message. Callers
/// should pass `MimePlan::text_section_ids()`; non-text attachment sections
/// are never added implicitly.
pub async fn fetch_content_sections(
    session: &mut Session,
    uid: u32,
    sections: &[String],
) -> Result<Vec<FetchedSection>> {
    let mut messages = fetch_content_sections_batch(session, &[uid], sections).await?;
    Ok(messages
        .pop()
        .map(|message| message.sections)
        .unwrap_or_default())
}

/// Fetch one attachment/inline section on demand. The section is validated as
/// a numeric BODY path before being interpolated into the IMAP command.
pub async fn fetch_attachment_section(
    session: &mut Session,
    uid: u32,
    section: &str,
) -> Result<Option<FetchedSection>> {
    let sections = [section.to_owned()];
    let mut messages = with_deadline(
        "UID FETCH attachment section",
        ATTACHMENT_TIMEOUT,
        fetch_sections_batch_inner(session, &[uid], &sections),
    )
    .await?;
    Ok(messages
        .pop()
        .and_then(|mut message| message.sections.pop()))
}

/// Fetch flags only, for a UID window (change detection without CONDSTORE).
pub async fn fetch_flags(session: &mut Session, uid_set: &str) -> Result<Vec<(u32, FetchedFlags)>> {
    with_deadline(
        "UID FETCH flags",
        METADATA_TIMEOUT,
        fetch_flags_inner(session, uid_set),
    )
    .await
}

async fn fetch_flags_inner(
    session: &mut Session,
    uid_set: &str,
) -> Result<Vec<(u32, FetchedFlags)>> {
    let mut out = Vec::new();
    {
        let mut stream = session
            .uid_fetch(uid_set, "(UID FLAGS)")
            .await
            .map_err(imap_error)?;
        while let Some(item) = stream.next().await {
            let fetch = item.map_err(imap_error)?;
            if let Some(uid) = fetch.uid {
                out.push((uid, flags_of(&fetch)));
            }
        }
    }
    Ok(out)
}

/// Full raw RFC 5322 bytes of one message.
pub async fn fetch_full(session: &mut Session, uid: u32) -> Result<Option<Vec<u8>>> {
    with_deadline(
        "UID FETCH message",
        CONTENT_TIMEOUT,
        fetch_full_inner(session, uid),
    )
    .await
}

async fn fetch_full_inner(session: &mut Session, uid: u32) -> Result<Option<Vec<u8>>> {
    let mut body = None;
    {
        let mut stream = session
            .uid_fetch(uid.to_string(), "(UID BODY.PEEK[])")
            .await
            .map_err(imap_error)?;
        while let Some(item) = stream.next().await {
            let fetch = item.map_err(imap_error)?;
            if fetch.uid == Some(uid)
                && let Some(b) = fetch.body()
            {
                body = Some(b.to_vec());
            }
        }
    }
    Ok(body)
}

/// Full raw bytes for a whole UID set in a single FETCH round-trip, returned as
/// (uid, bytes) pairs. Backfill fetches bodies in bulk this way: one command
/// for a chunk of messages instead of one round-trip per message.
pub async fn fetch_full_batch(session: &mut Session, uid_set: &str) -> Result<Vec<(u32, Vec<u8>)>> {
    with_deadline(
        "UID FETCH message batch",
        CONTENT_TIMEOUT,
        fetch_full_batch_inner(session, uid_set),
    )
    .await
}

async fn fetch_full_batch_inner(
    session: &mut Session,
    uid_set: &str,
) -> Result<Vec<(u32, Vec<u8>)>> {
    let mut out = Vec::new();
    {
        let mut stream = session
            .uid_fetch(uid_set, "(UID BODY.PEEK[])")
            .await
            .map_err(imap_error)?;
        while let Some(item) = stream.next().await {
            let fetch = item.map_err(imap_error)?;
            if let (Some(uid), Some(b)) = (fetch.uid, fetch.body()) {
                out.push((uid, b.to_vec()));
            }
        }
    }
    Ok(out)
}

/// All UIDs currently in the selected folder (for expunge reconciliation).
pub async fn uid_search_all(session: &mut Session) -> Result<Vec<u32>> {
    with_deadline(
        "UID SEARCH ALL",
        METADATA_TIMEOUT,
        uid_search_all_inner(session),
    )
    .await
}

async fn uid_search_all_inner(session: &mut Session) -> Result<Vec<u32>> {
    let set = session.uid_search("ALL").await.map_err(imap_error)?;
    let mut v: Vec<u32> = set.into_iter().collect();
    v.sort_unstable();
    Ok(v)
}

/// The UIDs in `uid_set` (e.g. "100:599") that exist in the selected folder,
/// sorted.
pub async fn uid_search_in<T>(
    session: &mut async_imap::Session<T>,
    uid_set: &str,
) -> Result<Vec<u32>>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    if uid_set.is_empty()
        || !uid_set
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b':' || b == b',')
    {
        return Err(CoreError::Imap(format!("invalid UID set: {uid_set}")));
    }
    let mut found = with_deadline(
        "UID SEARCH UID",
        METADATA_TIMEOUT,
        checked_uid_command(session, format!("UID SEARCH UID {uid_set}"), true),
    )
    .await?;
    found.sort_unstable();
    found.dedup();
    Ok(found)
}

pub async fn uid_search_since(session: &mut Session, date: chrono::NaiveDate) -> Result<Vec<u32>> {
    with_deadline(
        "UID SEARCH SINCE",
        METADATA_TIMEOUT,
        uid_search_since_inner(session, date),
    )
    .await
}

async fn uid_search_since_inner(
    session: &mut Session,
    date: chrono::NaiveDate,
) -> Result<Vec<u32>> {
    // IMAP date format: 1-Jan-2024
    let q = format!("SINCE {}", date.format("%-d-%b-%Y"));
    let set = session.uid_search(&q).await.map_err(imap_error)?;
    let mut v: Vec<u32> = set.into_iter().collect();
    v.sort_unstable();
    Ok(v)
}

pub async fn store_flag(session: &mut Session, uid: u32, flag: &str, add: bool) -> Result<()> {
    with_deadline(
        "UID STORE",
        METADATA_TIMEOUT,
        store_flag_inner(session, uid, flag, add),
    )
    .await
}

async fn store_flag_inner(session: &mut Session, uid: u32, flag: &str, add: bool) -> Result<()> {
    let op = if add { "+FLAGS" } else { "-FLAGS" };
    let mut stream = session
        .uid_store(uid.to_string(), format!("{op} ({flag})"))
        .await
        .map_err(imap_error)?;
    while let Some(item) = stream.next().await {
        item.map_err(imap_error)?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CopiedUid {
    pub validity: u32,
    pub uid: u32,
}

/// A single transfer for callers managing their own retry policy. The durable
/// queue uses transfer_uid directly to record a successful COPY before cleanup.
pub async fn uid_move(session: &mut Session, uid: u32, target: &str) -> Result<Option<u32>> {
    let caps = session.server_caps().await?;
    let plan = plan_move(caps.move_, caps.uidplus)?;
    let copied = transfer_uid(session, plan, uid, target).await?;
    if plan == MovePlan::CopyDeleteExpunge {
        prepare_uid_delete(session, &[uid])
            .await?
            .execute(session)
            .await?;
    }
    Ok(copied.map(|copy| copy.uid))
}

/// Transfer one UID. The queue journals the transfer before dispatch and, on
/// UIDPLUS-only servers, checkpoints the completed COPY before deleting the source.
pub(crate) async fn transfer_uid(
    session: &mut Session,
    plan: MovePlan,
    uid: u32,
    target: &str,
) -> Result<Option<CopiedUid>> {
    if uid == 0 {
        return Err(CoreError::ActionRejected("UID must be nonzero".into()));
    }
    let command = match plan {
        MovePlan::Move => "MOVE",
        MovePlan::CopyDeleteExpunge => "COPY",
    };
    with_deadline(
        "UID transfer",
        METADATA_TIMEOUT,
        identity::copy_or_move(session, command, &uid.to_string(), target),
    )
    .await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MovePlan {
    Move,
    CopyDeleteExpunge,
}

pub(crate) fn plan_move(has_move: bool, has_uidplus: bool) -> Result<MovePlan> {
    if has_move {
        Ok(MovePlan::Move)
    } else if has_uidplus {
        Ok(MovePlan::CopyDeleteExpunge)
    } else {
        Err(CoreError::ActionRejected(
            "server supports neither MOVE nor UIDPLUS; refusing unsafe move fallback".into(),
        ))
    }
}

#[cfg(test)]
mod move_tests;

pub async fn append(session: &mut Session, folder: &str, raw: &[u8], seen: bool) -> Result<()> {
    with_deadline(
        "APPEND",
        CONTENT_TIMEOUT,
        append_inner(session, folder, raw, seen),
    )
    .await
}

async fn append_inner(session: &mut Session, folder: &str, raw: &[u8], seen: bool) -> Result<()> {
    let flags = if seen { Some("(\\Seen)") } else { None };
    session
        .append(folder, flags, None, raw)
        .await
        .map_err(imap_error)?;
    Ok(())
}

pub async fn create_folder(session: &mut Session, name: &str) -> Result<()> {
    with_deadline(
        "CREATE",
        METADATA_TIMEOUT,
        create_folder_inner(session, name),
    )
    .await
}

async fn create_folder_inner(session: &mut Session, name: &str) -> Result<()> {
    session.create(name).await.map_err(imap_error)
}

/// A capability-checked deletion in the currently selected mailbox. The caller
/// must validate UIDVALIDITY and persist its intent before executing it.
pub struct PreparedUidDelete {
    uid_set: String,
}

pub async fn prepare_uid_delete(session: &mut Session, uids: &[u32]) -> Result<PreparedUidDelete> {
    let uid_set = normalized_uid_set(uids)?;
    if uid_set.is_empty() {
        return Err(CoreError::DeleteRejected(
            "No UIDs selected for deletion".into(),
        ));
    }
    with_deadline("CAPABILITY for deletion", METADATA_TIMEOUT, async {
        let caps = session.server_caps().await?;
        if !caps.uidplus {
            return Err(CoreError::DeleteRejected(
                "permanent delete requires UIDPLUS; no unsafe EXPUNGE fallback".into(),
            ));
        }
        Ok(PreparedUidDelete { uid_set })
    })
    .await
}

/// Search the exact UID set, including messages already marked Deleted. This
/// reconciles ambiguous outcomes without touching any other message.
pub(crate) fn message_id_search_query(message_id: &str) -> Result<(String, String)> {
    let value = message_id.trim();
    let value = value
        .strip_prefix('<')
        .and_then(|v| v.strip_suffix('>'))
        .unwrap_or(value);
    if value.is_empty()
        || value.len() > 998
        || !value.is_ascii()
        || value.bytes().any(|byte| byte.is_ascii_control())
    {
        return Err(CoreError::ActionRejected(
            "Invalid Message-ID for remote reconciliation".into(),
        ));
    }
    let quoted = value.replace('\\', "\\\\").replace('"', "\\\"");
    Ok((value.to_string(), format!("HEADER Message-ID \"{quoted}\"")))
}

/// A completed tagged NO/BAD leaves the session usable, so it must not tear
/// down sync; IO, BYE/connection loss and parse errors still require reconnect.
fn map_search_error(error: async_imap::error::Error) -> CoreError {
    match error {
        async_imap::error::Error::No(detail) => {
            CoreError::ActionDeferred(format!("IMAP server refused command (NO): {detail}"))
        }
        async_imap::error::Error::Bad(detail) => {
            CoreError::ActionRejected(format!("IMAP server rejected command (BAD): {detail}"))
        }
        other => imap_error(other),
    }
}

/// HEADER SEARCH is a substring match. Verify exact parsed identities before
/// allowing a caller to use any UID for a mutation; never pick the first hit.
pub async fn uid_search_message_id(session: &mut Session, message_id: &str) -> Result<Vec<u32>> {
    uid_search_message_identity(session, message_id, None, None).await
}

/// Like `uid_search_message_id`, but when a cached INTERNALDATE (unix seconds)
/// and/or RFC822.SIZE is supplied, a candidate must also match it, verified in
/// the same FETCH as the Message-ID header.
pub async fn uid_search_message_identity(
    session: &mut Session,
    message_id: &str,
    expected_internal_date: Option<i64>,
    expected_size: Option<i64>,
) -> Result<Vec<u32>> {
    let (expected, query) = message_id_search_query(message_id)?;
    with_deadline("UID SEARCH exact Message-ID", METADATA_TIMEOUT, async {
        let candidates = session.uid_search(query).await.map_err(map_search_error)?;
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        if candidates.len() > 100 {
            return Err(CoreError::ActionDeferred(
                "Too many Message-ID candidates for safe reconciliation".into(),
            ));
        }
        let uid_set = normalized_uid_set(&candidates.iter().copied().collect::<Vec<_>>())?;
        let mut stream = session
            .uid_fetch(
                &uid_set,
                "(UID INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER.FIELDS (MESSAGE-ID)])",
            )
            .await
            .map_err(map_search_error)?;
        let mut matched = Vec::new();
        let mut inspected = std::collections::HashSet::new();
        while let Some(item) = stream.next().await {
            let fetched = item.map_err(map_search_error)?;
            let Some(uid) = fetched.uid.filter(|uid| candidates.contains(uid)) else {
                continue;
            };
            let Some(header) = fetched.header() else {
                continue;
            };
            inspected.insert(uid);
            if expected_size.is_some_and(|size| fetched.size.map(i64::from) != Some(size)) {
                continue;
            }
            if expected_internal_date
                .is_some_and(|date| fetched.internal_date().map(|d| d.timestamp()) != Some(date))
            {
                continue;
            }
            if mime::parse_header_block(header)?.message_id.as_deref() == Some(expected.as_str()) {
                matched.push(uid);
            }
        }
        if inspected.len() != candidates.len() {
            return Err(CoreError::ActionDeferred(
                "IMAP returned only part of the Message-ID search results".into(),
            ));
        }
        matched.sort_unstable();
        matched.dedup();
        Ok(matched)
    })
    .await
}

#[cfg(test)]
mod message_id_search_tests {
    use super::*;

    #[test]
    fn tagged_no_bad_keep_session_but_transport_errors_reconnect() {
        use async_imap::error::Error as E;
        assert!(matches!(
            map_search_error(E::No("x".into())),
            CoreError::ActionDeferred(_)
        ));
        assert!(matches!(
            map_search_error(E::Bad("x".into())),
            CoreError::ActionRejected(_)
        ));
        assert!(matches!(
            map_search_error(E::ConnectionLost),
            CoreError::Imap(_)
        ));
        assert!(matches!(
            map_search_error(E::Io(std::io::Error::other("x"))),
            CoreError::Imap(_)
        ));
    }

    #[test]
    fn search_query_quotes_and_normalizes_identity_without_injection() {
        assert_eq!(
            message_id_search_query(" <abc@example.invalid> ").unwrap(),
            (
                "abc@example.invalid".into(),
                "HEADER Message-ID \"abc@example.invalid\"".into()
            )
        );
        assert_eq!(
            message_id_search_query("a\\b\"c@example.invalid")
                .unwrap()
                .1,
            "HEADER Message-ID \"a\\\\b\\\"c@example.invalid\""
        );
        for invalid in ["", "<>", "a\r\nUID EXPUNGE 1", "a\0b"] {
            assert!(message_id_search_query(invalid).is_err());
        }
        assert!(message_id_search_query(&"a".repeat(999)).is_err());
        assert_eq!(
            mime::parse_header_block(b"Message-ID: <abc@example.invalid>\r\n\r\n")
                .unwrap()
                .message_id
                .as_deref(),
            Some("abc@example.invalid")
        );
    }
}

/// The stream helpers in async-imap can end at EOF before receiving the
/// command's tagged completion. A clean disconnect is never proof of deletion.
async fn checked_uid_command<T>(
    session: &mut async_imap::Session<T>,
    command: String,
    require_search: bool,
) -> Result<Vec<u32>>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    use async_imap::imap_proto::{MailboxDatum, Response, Status};
    let tag = session.run_command(command).await.map_err(imap_error)?;
    let mut found = None;
    while let Some(reply) = session.read_response().await? {
        match reply.parsed() {
            Response::MailboxData(MailboxDatum::Search(uids)) => {
                found.get_or_insert_with(Vec::new).extend_from_slice(uids);
            }
            Response::Done {
                tag: response_tag,
                status,
                information,
                ..
            } if *response_tag == tag => {
                if *status != Status::Ok {
                    return Err(CoreError::Imap(format!(
                        "Server rejected UID command: {status:?} {information:?}"
                    )));
                }
                if require_search && found.is_none() {
                    return Err(CoreError::Imap(
                        "UID SEARCH completed without its result".into(),
                    ));
                }
                return Ok(found.unwrap_or_default());
            }
            Response::Data {
                status: Status::Bye,
                ..
            } => break,
            _ => {}
        }
    }
    Err(CoreError::Imap(
        "Connection lost before UID command confirmation".into(),
    ))
}

pub async fn uid_search_set(session: &mut Session, uids: &[u32]) -> Result<Vec<u32>> {
    let uid_set = normalized_uid_set(uids)?;
    if uid_set.is_empty() {
        return Ok(Vec::new());
    }
    uid_search_in(session, &uid_set).await
}

impl PreparedUidDelete {
    /// Each stage needs a tagged acknowledgement and the final search must
    /// explicitly confirm absence before the original is considered deleted.
    pub async fn execute(self, session: &mut Session) -> Result<()> {
        with_deadline("UID DELETE", METADATA_TIMEOUT, async {
            checked_uid_command(
                session,
                format!("UID STORE {} +FLAGS.SILENT (\\Deleted)", self.uid_set),
                false,
            )
            .await?;
            checked_uid_command(session, format!("UID EXPUNGE {}", self.uid_set), false).await?;
            let remaining =
                checked_uid_command(session, format!("UID SEARCH UID {}", self.uid_set), true)
                    .await?;
            if !remaining.is_empty() {
                return Err(CoreError::Imap(
                    "Deletion not confirmed: targeted UIDs still exist".into(),
                ));
            }
            Ok(())
        })
        .await
    }
}

/// Legacy test cleanup: expunge only the snapshot of already-Deleted UIDs.
/// Production permanent deletion must validate Trash and message identities first.
/// Requires UIDPLUS; never falls back to mailbox-wide EXPUNGE.
pub async fn expunge_all(session: &mut Session) -> Result<()> {
    with_deadline(
        "UID EXPUNGE cleanup",
        METADATA_TIMEOUT,
        expunge_all_inner(session),
    )
    .await
}

async fn expunge_all_inner<T>(session: &mut async_imap::Session<T>) -> Result<()>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    let caps = session.capabilities().await.map_err(imap_error)?;
    if !caps.has_str("UIDPLUS") {
        return Err(CoreError::DeleteRejected(
            "cleanup requires UIDPLUS; no unsafe EXPUNGE fallback".into(),
        ));
    }
    let deleted = session.uid_search("DELETED").await.map_err(imap_error)?;
    let uid_set = normalized_uid_set(&deleted.into_iter().collect::<Vec<_>>())?;
    if uid_set.is_empty() {
        return Ok(());
    }
    let stream = session.uid_expunge(&uid_set).await.map_err(imap_error)?;
    futures::pin_mut!(stream);
    while let Some(item) = stream.next().await {
        item.map_err(imap_error)?;
    }
    Ok(())
}

pub async fn noop(session: &mut Session) -> Result<()> {
    with_deadline("NOOP", METADATA_TIMEOUT, noop_inner(session)).await
}

async fn noop_inner(session: &mut Session) -> Result<()> {
    session.noop().await.map_err(imap_error)
}

pub async fn logout(mut session: Session) {
    // Logout is best-effort cleanup; a broken server must not hold actor
    // shutdown or reconnect hostage indefinitely.
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), session.logout()).await;
}

/// Whether the server advertises the IDLE extension (RFC 2177). Issues a
/// CAPABILITY command; callers cache the result for the connection's lifetime.
pub async fn supports_idle(session: &mut Session) -> Result<bool> {
    with_deadline("CAPABILITY", METADATA_TIMEOUT, supports_idle_inner(session)).await
}

async fn supports_idle_inner(session: &mut Session) -> Result<bool> {
    Ok(session.server_caps().await?.idle)
}

/// Why an `idle_wait` returned. Generic over the actor's command type `C` so
/// this module stays free of any `sync::engine` dependency.
pub enum IdleOutcome<C> {
    /// The server pushed unsolicited data (likely new mail): run a sync.
    Activity,
    /// The max-idle cap elapsed with no activity: run a sync as a backstop.
    Timeout,
    /// A command arrived on the actor channel; hand it back to the caller.
    Command(C),
    /// The command channel closed (sender dropped): caller should shut down.
    ChannelClosed,
}

/// Enter IDLE on the currently-selected mailbox and wait until the server
/// reports activity, `max` elapses, or a command arrives on `rx` - whichever
/// comes first. Always leaves IDLE (`DONE`) on the happy path so the returned
/// session is reusable. On any IMAP/IO error the session is consumed and `Err`
/// is returned; the caller must reconnect.
pub async fn idle_wait<C>(
    session: Session,
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<C>,
    max: std::time::Duration,
) -> Result<(Session, IdleOutcome<C>)> {
    use async_imap::extensions::idle::IdleResponse;

    let Session {
        inner,
        caps,
        reconcile_stamps,
    } = session;
    let mut idle = inner.idle();
    idle.init().await.map_err(imap_error)?;

    // The wait future borrows `idle` mutably and `done()` consumes it, so the
    // future and its StopSource must live only inside this block and be dropped
    // before we call `done()`. `_stop` is named (not a bare `_`) so it is NOT
    // dropped early - dropping it would interrupt the wait immediately.
    let outcome = {
        let (wait_fut, _stop) = idle.wait_with_timeout(max);
        tokio::pin!(wait_fut);
        tokio::select! {
            res = &mut wait_fut => match res {
                Ok(IdleResponse::NewData(_)) => IdleOutcome::Activity,
                // We interrupt via `rx.recv()`, not the StopSource, so a
                // ManualInterrupt here is unexpected; treat it as a backstop.
                Ok(IdleResponse::Timeout) | Ok(IdleResponse::ManualInterrupt) => IdleOutcome::Timeout,
                // Connection broke mid-IDLE: don't attempt DONE on a dead
                // socket. Dropping `idle` closes it; the caller reconnects.
                Err(e) => return Err(imap_error(e)),
            },
            cmd = rx.recv() => match cmd {
                Some(c) => IdleOutcome::Command(c),
                None => IdleOutcome::ChannelClosed,
            },
        }
    };

    // Leave IDLE. Bound DONE so a server that never acks can't wedge the actor.
    let session = match tokio::time::timeout(std::time::Duration::from_secs(10), idle.done()).await
    {
        Ok(r) => r.map_err(imap_error)?,
        Err(_) => return Err(CoreError::Imap("IDLE DONE timed out".into())),
    };
    Ok((
        Session {
            inner: session,
            caps,
            reconcile_stamps,
        },
        outcome,
    ))
}

/// Compress a sorted UID list into an IMAP set string ("1:5,8,10:12").
pub fn uid_set(uids: &[u32]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < uids.len() {
        let start = uids[i];
        let mut end = start;
        while i + 1 < uids.len() && end.checked_add(1) == Some(uids[i + 1]) {
            i += 1;
            end = uids[i];
        }
        if start == end {
            parts.push(start.to_string());
        } else {
            parts.push(format!("{start}:{end}"));
        }
        i += 1;
    }
    parts.join(",")
}

#[cfg(test)]
mod tests {
    use super::{
        HEADER_FIELDS, MIME_PLAN_QUERY, header_fetch_query, normalized_uid_set,
        section_fetch_query, section_paths,
    };
    use crate::error::CoreError;

    #[test]
    fn exchange_authenticated_but_not_connected_is_retryable() {
        let error = super::xoauth2_error(
            "no response: code: None, info: Some(\"User is authenticated but not connected.\")"
                .into(),
        );
        assert!(matches!(error, CoreError::Imap(_)));
    }

    /// A real FETCH response imap-proto 0.16 rejects: Gmail's BODYSTRUCTURE
    /// for an empty `multipart/appledouble`, after a header literal.
    fn unparseable_fetch_response() -> Vec<u8> {
        let headers = "From: a@example.invalid\r\nSubject: private subject line\r\n\r\n";
        format!(
            "* 881 FETCH (UID 887 BODY[HEADER.FIELDS (FROM SUBJECT)] {{{}}}\r\n{headers} \
             BODYSTRUCTURE ((\"TEXT\" \"PLAIN\" (\"CHARSET\" \"us-ascii\") NIL NIL \"7BIT\" 5 1 \
             NIL NIL NIL NIL)(\"APPLEDOUBLE\" NIL (\"ATTACHMENT\" NIL) NIL) \"MIXED\" \
             (\"BOUNDARY\" \"b\") NIL NIL NIL))\r\n",
            headers.len()
        )
        .into_bytes()
    }

    /// Decode `bytes` with async-imap's real stream parser and return the
    /// error it reports.
    async fn decode_error(bytes: &[u8]) -> async_imap::error::Error {
        use tokio::io::AsyncWriteExt;
        let (client_io, mut server_io) = tokio::io::duplex(8192);
        server_io.write_all(bytes).await.unwrap();
        let mut client = async_imap::Client::new(client_io);
        let error = client
            .read_response()
            .await
            .expect_err("imap-proto must reject this response");
        async_imap::error::Error::Io(error)
    }

    #[tokio::test]
    async fn unparseable_response_error_never_carries_raw_headers() {
        let error = decode_error(&unparseable_fetch_response()).await;
        // The library's own text is the leak this guards against.
        assert!(error.to_string().contains("a@example.invalid"));

        let safe = super::imap_error(error);
        // The UID is kept so sync can set the message aside (#101).
        assert_eq!(super::unparseable_response(&safe), Some(Some(887)));
        let safe = safe.to_string();
        assert!(safe.contains("unparseable server response"), "{safe}");
        for secret in ["example.invalid", "private subject", "APPLEDOUBLE", "881"] {
            assert!(!safe.contains(secret), "{safe} leaks {secret}");
        }
    }

    #[tokio::test]
    async fn rejected_uid_is_never_read_from_message_content() {
        // UID after the header literal: a Subject line saying "UID 999" must
        // not be taken for it, so no UID is reported at all.
        let headers = "Subject: UID 999\r\n\r\n";
        let bytes = format!(
            "* 4 FETCH (BODY[HEADER.FIELDS (SUBJECT)] {{{}}}\r\n{headers} UID 5 \
             BODYSTRUCTURE ((\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 5 1 NIL NIL NIL NIL)\
             (\"APPLEDOUBLE\" NIL (\"ATTACHMENT\" NIL) NIL) \"MIXED\" NIL NIL NIL NIL))\r\n",
            headers.len()
        );
        let error = super::imap_error(decode_error(bytes.as_bytes()).await);
        assert_eq!(super::unparseable_response(&error), Some(None));

        // Gmail's order: identity items, UID and flags come before any content.
        let bytes = "* 2 FETCH (X-GM-MSGID 17 UID 40 FLAGS (\\Seen) INTERNALDATE \
                     \"17-Jul-1996 02:44:25 -0700\" RFC822.SIZE 9 BODYSTRUCTURE \
                     ((\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 5 1 NIL NIL NIL NIL)\
                     (\"APPLEDOUBLE\" NIL (\"ATTACHMENT\" NIL) NIL) \"MIXED\" NIL NIL NIL NIL))\r\n";
        let error = super::imap_error(decode_error(bytes.as_bytes()).await);
        assert_eq!(super::unparseable_response(&error), Some(Some(40)));
    }

    #[test]
    fn header_fetch_items_are_single_spaced_for_every_provider() {
        let plain = header_fetch_query(&[], true);
        assert_eq!(
            plain,
            format!("(UID FLAGS INTERNALDATE RFC822.SIZE BODYSTRUCTURE {HEADER_FIELDS})")
        );
        assert_eq!(
            header_fetch_query(&[], false),
            format!("(UID FLAGS INTERNALDATE RFC822.SIZE {HEADER_FIELDS})")
        );
        assert_eq!(
            header_fetch_query(&["X-GM-MSGID", "EMAILID"], true),
            format!(
                "(UID FLAGS INTERNALDATE RFC822.SIZE BODYSTRUCTURE X-GM-MSGID {HEADER_FIELDS})"
            )
        );
        for query in [
            plain,
            header_fetch_query(&[], false),
            header_fetch_query(&[""], true),
            header_fetch_query(&["X-GM-MSGID"], false),
        ] {
            assert!(!query.contains("  "), "doubled space in {query}");
            assert!(query.contains(" REPLY-TO "), "{query}");
            assert!(!query.contains("( ") && !query.contains(" )"), "{query}");
        }
    }

    #[test]
    fn only_rejected_responses_count_as_unparseable() {
        for text in [
            "io: connection reset",
            "UID FETCH headers timed out after 60s",
        ] {
            assert_eq!(
                super::unparseable_response(&CoreError::Imap(text.into())),
                None
            );
        }
        assert_eq!(
            super::unparseable_response(&CoreError::Network(
                "io: unparseable server response".into()
            )),
            None
        );
        assert_eq!(
            super::unparseable_response(&CoreError::Imap(
                "io: unparseable server response (80 bytes withheld)".into()
            )),
            Some(None)
        );
    }

    #[test]
    fn parse_errors_with_server_data_are_reduced_to_kind_and_length() {
        use async_imap::error::{Error as E, ParseError as P};
        let raw = "From: a@example.invalid";
        let invalid = vec![0xff_u8];
        let not_utf8 = std::str::from_utf8(&invalid).unwrap_err();
        for error in [
            E::Parse(P::Invalid(raw.as_bytes().to_vec())),
            E::Parse(P::Unexpected(raw.into())),
            E::Parse(P::Authentication(raw.into(), None)),
            E::Parse(P::DataNotUtf8(raw.as_bytes().to_vec(), not_utf8)),
        ] {
            let safe = super::log_safe_imap_error(&error);
            assert!(!safe.contains("example.invalid"), "{safe}");
            assert!(
                safe.contains(&format!("{} bytes withheld", raw.len())),
                "{safe}"
            );
        }
        // Status text and transport errors keep the wording callers classify on.
        assert_eq!(
            super::log_safe_imap_error(&E::No("[ALERT] quota".into())),
            "no response: [ALERT] quota"
        );
        assert_eq!(
            super::log_safe_imap_error(&E::Io(std::io::Error::other("connection reset"))),
            "io: connection reset"
        );
    }

    #[test]
    fn ordinary_xoauth2_rejection_still_requires_reauth() {
        let error = super::xoauth2_error("authentication failed".into());
        assert!(matches!(error, CoreError::Auth(_)));
    }

    #[test]
    fn uid_set_compresses() {
        assert_eq!(super::uid_set(&[1, 2, 3, 5, 7, 8]), "1:3,5,7:8");
        assert_eq!(super::uid_set(&[]), "");
        assert_eq!(super::uid_set(&[42]), "42");
        assert_eq!(super::uid_set(&[u32::MAX]), u32::MAX.to_string());
    }

    #[test]
    fn batch_uid_set_is_sorted_deduplicated_and_rejects_zero() {
        assert_eq!(normalized_uid_set(&[9, 2, 3, 2, 4]).unwrap(), "2:4,9");
        assert_eq!(normalized_uid_set(&[]).unwrap(), "");
        assert!(normalized_uid_set(&[1, 0, 2]).is_err());
    }

    #[test]
    fn selective_section_query_accepts_only_numeric_paths() {
        let sections = vec!["1".to_string(), "2.3".to_string()];
        let paths = section_paths(&sections).unwrap();
        assert_eq!(
            section_fetch_query(&paths),
            "(UID BODY.PEEK[1.MIME] BODY.PEEK[1] BODY.PEEK[2.3.MIME] BODY.PEEK[2.3])"
        );

        for invalid in ["", "0", "1.0", "1..2", "1] BODY.PEEK[]", "-1", "1.a"] {
            assert!(
                section_paths(&[invalid.to_string()]).is_err(),
                "accepted invalid section {invalid:?}"
            );
        }
    }

    #[test]
    fn mime_plan_batch_query_is_bodystructure_only() {
        assert_eq!(MIME_PLAN_QUERY, "(UID BODYSTRUCTURE)");
        for excluded in ["FLAGS", "INTERNALDATE", "RFC822.SIZE", "HEADER.FIELDS"] {
            assert!(!MIME_PLAN_QUERY.contains(excluded));
        }
    }

    /// A session logged in to a scripted server that answers each command
    /// with the next reply (`$TAG` is the command's tag) and returns the
    /// commands it read, tags removed.
    async fn scripted(
        replies: Vec<String>,
    ) -> (
        async_imap::Session<tokio::io::DuplexStream>,
        tokio::task::JoinHandle<Vec<String>>,
    ) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (client, server) = tokio::io::duplex(8192);
        let task = tokio::spawn(async move {
            let (reader, mut writer) = tokio::io::split(server);
            let mut lines = BufReader::new(reader).lines();
            let mut commands = Vec::new();
            for reply in replies {
                let Ok(Some(line)) = lines.next_line().await else {
                    break;
                };
                let (tag, command) = line.split_once(' ').unwrap();
                commands.push(command.to_string());
                let reply = reply.replace("$TAG", tag);
                writer.write_all(reply.as_bytes()).await.unwrap();
            }
            commands
        });
        let session = async_imap::Client::new(client)
            .login("u", "p")
            .await
            .unwrap();
        (session, task)
    }

    #[tokio::test]
    async fn client_id_is_sent_and_real_server_replies_keep_the_session() {
        let sent = format!(
            "ID (\"name\" \"Slim Email\" \"version\" \"{}\" \"support-url\" \
             \"https://github.com/DeanOpen/slim-email\")",
            env!("CARGO_PKG_VERSION")
        );
        // ID replies from the live servers on 2026-12-01; client IPs and
        // per-connection tokens replaced.
        for reply in [
            // imap.163.com and imap.126.com (Coremail)
            r#"* ID ("name" "Coremail Imap" "vendor" "Mailtech" "TransID" "x")"#,
            // imap.gmail.com
            r#"* ID ("name" "GImap" "vendor" "Google, Inc." "support-url" "http://support.google.com/mail" "remote-host" "192.0.2.1" "connection-token" "x")"#,
            // outlook.office365.com
            r#"* ID ("name" "Microsoft.Exchange.Imap4.Imap4Server" "version" "15.21.0688.009")"#,
            // imap.mail.yahoo.com and imap.aol.com
            r#"* ID ("version" "1.1.27078" "host" "x" "name" "Y!IMAP" "vendor" "Yahoo! Inc." "support-url" "http://help.yahoo.com/" "remote-host" "192.0.2.1")"#,
            // imap.qq.com
            "* ID NIL",
            // imap.zoho.com
            r#"* ID ("name" "zoho imap" "vendor" "zoho corporation" "support-url" "mailto:support@zohomail.com")"#,
            // imap.gmx.com
            r#"* ID ("name" "nemesis" "version" "32.6")"#,
            // imap.yandex.com
            r#"* ID ("name" "Yandex Mail" "vendor" "Yandex" "support-url" "http://feedback.yandex.ru/?from=mail")"#,
        ] {
            let (mut session, server) = scripted(vec![
                "$TAG OK logged in\r\n".into(),
                format!("{reply}\r\n$TAG OK ID completed\r\n"),
                "$TAG OK NOOP completed\r\n".into(),
            ])
            .await;
            session.id(super::CLIENT_ID).await.unwrap();
            session.noop().await.unwrap();
            let commands = server.await.unwrap();
            assert_eq!(commands[1..], [sent.as_str(), "NOOP"], "{reply}");
        }
    }

    #[tokio::test]
    async fn id_capability_is_the_exact_atom() {
        for (capabilities, id) in [("IMAP4rev1 ID IDLE", true), ("IMAP4rev1 IDLE", false)] {
            let (mut session, _server) = scripted(vec![
                "$TAG OK logged in\r\n".into(),
                format!("* CAPABILITY {capabilities}\r\n$TAG OK done\r\n"),
            ])
            .await;
            let caps = crate::provider::ServerCaps::from_session(&mut session)
                .await
                .unwrap();
            assert_eq!(caps.id, id, "{capabilities}");
        }
    }

    #[tokio::test]
    async fn uid_bounds_reads_the_first_and_last_uid() {
        // imap.163.com on 2026-12-03, whose SELECT reply has no UIDNEXT.
        let (mut session, server) = scripted(vec![
            "$TAG OK logged in\r\n".into(),
            "* 1 FETCH (UID 1694641843)\r\n* 176 FETCH (UID 1694642958)\r\n\
             $TAG OK Fetch completed\r\n"
                .into(),
        ])
        .await;
        assert_eq!(
            super::uid_bounds(&mut session, 176).await.unwrap(),
            Some((1_694_641_843, 1_694_642_958))
        );
        assert_eq!(server.await.unwrap()[1..], ["FETCH 1,* (UID)"]);
    }

    #[tokio::test]
    async fn uid_bounds_of_one_message_and_of_an_empty_folder() {
        let (mut session, server) = scripted(vec![
            "$TAG OK logged in\r\n".into(),
            "* 1 FETCH (UID 7)\r\n$TAG OK Fetch completed\r\n".into(),
        ])
        .await;
        assert_eq!(
            super::uid_bounds(&mut session, 1).await.unwrap(),
            Some((7, 7))
        );
        // `FETCH 1,*` is an error in an empty folder, so nothing is sent.
        assert_eq!(super::uid_bounds(&mut session, 0).await.unwrap(), None);
        assert_eq!(server.await.unwrap()[1..], ["FETCH 1,* (UID)"]);
    }
}

#[cfg(test)]
mod login_error_tests {
    use super::connection_dropped;

    #[test]
    fn a_dropped_connection_while_signing_in_is_not_a_rejected_password() {
        use async_imap::error::Error;
        let reset = std::io::Error::from(std::io::ErrorKind::ConnectionReset);
        assert!(connection_dropped(&Error::Io(reset)));
        assert!(connection_dropped(&Error::ConnectionLost));
        assert!(!connection_dropped(&Error::No(
            "AUTHENTICATE failed.".into()
        )));
    }
}
