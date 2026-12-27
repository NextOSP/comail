//! What a server that may stop at any time asks of the engine.

use comail_core::accounts::credentials::{CredentialStore, Credentials};
use comail_core::config::Paths;
use comail_core::error::{CoreError, Result};
use comail_core::files::MissingFile;
use comail_core::models::now_ms;
use comail_core::replication::feed;
use comail_core::{Announced, Announcement, Core, CoreOptions, SendFence, SyncRole};
use comail_protocol::blob::BlobId;
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

struct OnePassword;
impl CredentialStore for OnePassword {
    fn store(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
    fn load(&self, _: &str) -> Result<Option<String>> {
        Ok(Some("password".into()))
    }
    fn delete(&self, _: &str) -> Result<()> {
        Ok(())
    }
}

fn options(role: SyncRole) -> CoreOptions {
    CoreOptions {
        credentials: Credentials::new(OnePassword),
        local_embeddings: false,
        mcp_server: false,
        role,
        ..Default::default()
    }
}

async fn start(dir: &Path, options: CoreOptions) -> Core {
    Core::start_with(Paths::for_tests(dir), options)
        .await
        .unwrap()
}

async fn stop(core: Core) {
    core.shutdown(Duration::from_secs(5)).await;
    core.db.close().await.unwrap();
}

/// A mail server for sending that keeps what it gets.
#[derive(Clone, Default)]
struct Sink {
    messages: Arc<Mutex<Vec<String>>>,
}

impl Sink {
    fn count(&self) -> usize {
        self.messages.lock().unwrap().len()
    }

    /// Returns its port and the certificate to trust.
    async fn start(&self) -> (u16, String) {
        use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair};
        let now = time::OffsetDateTime::now_utc();
        let params = |name: &str, ca: bool| {
            let mut p = CertificateParams::new(vec!["localhost".into()]).unwrap();
            p.not_before = now - time::Duration::days(1);
            p.not_after = now + time::Duration::days(1);
            p.is_ca = match ca {
                true => IsCa::Ca(BasicConstraints::Unconstrained),
                false => IsCa::NoCa,
            };
            p.distinguished_name = rcgen::DistinguishedName::new();
            p.distinguished_name.push(DnType::CommonName, name);
            p.use_authority_key_identifier_extension = !ca;
            p.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
            p
        };
        let ca_key = KeyPair::generate().unwrap();
        let ca_params = params("Slim Email test CA", true);
        let ca = ca_params.self_signed(&ca_key).unwrap();
        let issuer = Issuer::from_params(&ca_params, ca_key);
        let key = KeyPair::generate().unwrap();
        let leaf = params("localhost", false).signed_by(&key, &issuer).unwrap();
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![leaf.der().clone()],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())),
        )
        .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let sink = self.clone();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let (sink, acceptor) = (sink.clone(), acceptor.clone());
                tokio::spawn(async move {
                    let mut clear = BufReader::new(tcp);
                    clear.get_mut().write_all(b"220 sink\r\n").await?;
                    if !sink.talk(&mut clear, true).await? {
                        return Ok(());
                    }
                    let tls = acceptor.accept(clear.into_inner()).await?;
                    sink.talk(&mut BufReader::new(tls), false).await?;
                    Ok::<_, std::io::Error>(())
                });
            }
        });
        (port, ca.pem())
    }

    /// True: the client asks for TLS.
    async fn talk<T: AsyncRead + AsyncWrite + Unpin>(
        &self,
        stream: &mut BufReader<T>,
        clear: bool,
    ) -> std::io::Result<bool> {
        loop {
            let mut line = String::new();
            if stream.read_line(&mut line).await? == 0 {
                return Ok(false);
            }
            let verb = line.split_whitespace().next().unwrap_or_default();
            let reply = match verb.to_ascii_uppercase().as_str() {
                "EHLO" if clear => "250-sink\r\n250 STARTTLS\r\n",
                "EHLO" => "250-sink\r\n250 AUTH PLAIN\r\n",
                "STARTTLS" => {
                    stream.get_mut().write_all(b"220 go\r\n").await?;
                    return Ok(true);
                }
                "AUTH" => "235 ok\r\n",
                "QUIT" => return Ok(false),
                "DATA" => {
                    stream.get_mut().write_all(b"354 go\r\n").await?;
                    stream.get_mut().flush().await?;
                    let mut message = String::new();
                    while !message.ends_with("\r\n.\r\n") {
                        if stream.read_line(&mut message).await? == 0 {
                            return Ok(false);
                        }
                    }
                    self.messages.lock().unwrap().push(message);
                    "250 taken\r\n"
                }
                _ => "250 ok\r\n",
            };
            stream.get_mut().write_all(reply.as_bytes()).await?;
            stream.get_mut().flush().await?;
        }
    }
}

/// Fails the first time, and checks what is true at that moment.
struct Fence {
    asked: AtomicUsize,
    core: OnceLock<Core>,
    sink: Sink,
}

#[async_trait::async_trait]
impl SendFence for Fence {
    async fn before_send(&self, action: i64) -> Result<()> {
        assert_eq!(self.sink.count(), 0, "the message left before the fence");
        let phase: Option<String> = self
            .core
            .get()
            .unwrap()
            .db
            .read(move |c| {
                Ok(c.query_row(
                    "SELECT send_phase FROM pending_actions WHERE id = ?1",
                    [action],
                    |r| r.get(0),
                )?)
            })
            .await?;
        assert_eq!(phase.as_deref(), Some("dispatching"), "not noted yet");
        match self.asked.fetch_add(1, Ordering::SeqCst) {
            0 => Err(CoreError::Offline),
            _ => Ok(()),
        }
    }

    async fn before_outside_change(&self) -> Result<()> {
        Ok(())
    }
}

async fn add_account(core: &Core, port: u16, ca: String) {
    core.db
        .write(move |c| {
            c.execute(
                "INSERT INTO accounts (id, email, provider, auth_kind, username, imap_host, imap_port,
                                       smtp_host, smtp_port, created_at, trusted_certificate)
                 VALUES (1, 'me@test.dev', 'imap', 'password', 'me', '127.0.0.1', 1,
                         'localhost', ?1, 0, ?2)",
                rusqlite::params![port, ca],
            )?;
            c.execute_batch(
                "INSERT INTO folders (id, account_id, imap_name, role) VALUES
                     (1, 1, 'INBOX', 'inbox'), (2, 1, 'Drafts', 'drafts'), (3, 1, 'Sent', 'sent');",
            )?;
            Ok(())
        })
        .await
        .unwrap();
}

async fn wait(what: &str, mut done: impl AsyncFnMut() -> bool) {
    for _ in 0..300 {
        if done().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("waited too long for {what}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_leaves_only_after_the_host_has_saved_that_it_does() {
    let dir = tempfile::tempdir().unwrap();
    let sink = Sink::default();
    let (port, ca) = sink.start().await;
    let fence = Arc::new(Fence {
        asked: AtomicUsize::new(0),
        core: OnceLock::new(),
        sink: sink.clone(),
    });
    let core = start(
        dir.path(),
        CoreOptions {
            send_fence: Some(fence.clone()),
            ..options(SyncRole::Server)
        },
    )
    .await;
    assert!(fence.core.set(core.clone()).is_ok());
    add_account(&core, port, ca).await;
    stop(core).await;
    // Started again so that the account has its task.
    let fence = Arc::new(Fence {
        asked: AtomicUsize::new(0),
        core: OnceLock::new(),
        sink: sink.clone(),
    });
    let core = start(
        dir.path(),
        CoreOptions {
            send_fence: Some(fence.clone()),
            ..options(SyncRole::Server)
        },
    )
    .await;
    assert!(fence.core.set(core.clone()).is_ok());
    core.notify_ui_ready();
    let args = serde_json::json!({
        "draftId": null, "accountId": 1, "to": [{ "email": "to@test.dev" }], "cc": [], "bcc": [],
        "subject": "once", "bodyText": "once", "mode": "new", "attachments": [],
    });
    let saved = core
        .save_draft(serde_json::from_value(args).unwrap())
        .await
        .unwrap();
    let send = serde_json::json!({ "draftId": saved, "sendAt": now_ms() });
    core.queue_send(serde_json::from_value(send).unwrap())
        .await
        .unwrap();

    wait("the first try", async || {
        fence.asked.load(Ordering::SeqCst) == 1
    })
    .await;
    wait("the message to be back in the queue", async || {
        let sql = "SELECT COUNT(*) FROM pending_actions
                   WHERE kind = 'send' AND state = 'pending' AND send_phase IS NULL";
        number(&core, sql).await == 1
    })
    .await;
    assert_eq!(sink.count(), 0, "it left without the host's word");

    core.db
        .write(|c| Ok(c.execute("UPDATE pending_actions SET not_before = NULL", [])?))
        .await
        .unwrap();
    core.check_now(Duration::from_secs(15)).await.unwrap();
    wait("the message to go out", async || sink.count() == 1).await;
    core.check_now(Duration::from_secs(5)).await.unwrap();
    assert_eq!(sink.count(), 1);
    assert_eq!(fence.asked.load(Ordering::SeqCst), 2);
    core.shutdown(Duration::from_secs(5)).await;
}

async fn number(core: &Core, sql: &'static str) -> i64 {
    core.db
        .read(move |c| Ok(c.query_row(sql, [], |r| r.get(0))?))
        .await
        .unwrap()
}

/// Files kept elsewhere, by their path here.
#[derive(Default)]
struct Elsewhere {
    files: Mutex<Vec<(PathBuf, Vec<u8>)>>,
    removed: Mutex<Vec<PathBuf>>,
}

#[async_trait::async_trait]
impl MissingFile for Elsewhere {
    async fn fetch(&self, path: &Path) -> std::io::Result<bool> {
        let files = self.files.lock().unwrap();
        let Some((_, bytes)) = files.iter().find(|(p, _)| p == path) else {
            return Ok(false);
        };
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(path, bytes)?;
        Ok(true)
    }

    fn removed(&self, path: &Path) {
        self.removed.lock().unwrap().push(path.to_owned());
    }
}

#[tokio::test]
async fn files_kept_elsewhere_come_back_when_they_are_needed() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = Arc::new(Elsewhere::default());
    let core = start(
        dir.path(),
        CoreOptions {
            missing_file: Some(elsewhere.clone()),
            ..options(SyncRole::Server)
        },
    )
    .await;
    use sha2::Digest;
    let id = BlobId::from_digest(&sha2::Sha256::digest(b"the notes").into());
    assert!(core.store_blob(&id, b"the notes").await.unwrap());
    let path = core.blob_path(&id);
    let kept = (path.clone(), std::fs::read(&path).unwrap());
    // A new machine with an empty disk.
    std::fs::remove_file(&path).unwrap();
    assert!(!core.has_blob(&id).await);
    elsewhere.files.lock().unwrap().push(kept);
    assert!(core.has_blob(&id).await);
    assert_eq!(core.blob_bytes(&id).await.unwrap(), b"the notes");

    assert_eq!(core.prune_blobs(now_ms() + 60_000).await.unwrap(), 1);
    assert_eq!(*elsewhere.removed.lock().unwrap(), [path]);
    stop(core).await;
}

#[tokio::test]
async fn a_server_put_back_to_an_older_state_starts_a_new_epoch() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path(), options(SyncRole::Server)).await;
    let first = core.db.read(|c| feed::epoch(c)).await.unwrap();
    stop(core).await;
    let core = start(dir.path(), options(SyncRole::Server)).await;
    assert_eq!(core.db.read(|c| feed::epoch(c)).await.unwrap(), first);
    stop(core).await;

    let older = CoreOptions {
        new_epoch: true,
        ..options(SyncRole::Server)
    };
    let core = start(dir.path(), older).await;
    assert_ne!(core.db.read(|c| feed::epoch(c)).await.unwrap(), first);
    let request = feed::PageRequest {
        epoch: Some(first),
        cursor: Some(0),
        limit: None,
        body_days: None,
    };
    // Its devices are told to pull everything.
    assert!(feed::page(&core.db, request).await.unwrap().is_none());
    stop(core).await;
}

#[tokio::test]
async fn the_next_moment_with_work_is_known() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path(), options(SyncRole::Server)).await;
    assert_eq!(core.next_due().await.unwrap(), None);
    // Nothing to check is done at once.
    assert!(core.check_now(Duration::from_secs(5)).await.unwrap());
    let (snooze, send) = (now_ms() + 90_000, now_ms() + 60_000);
    core.db
        .write(move |c| {
            c.execute_batch(
                "INSERT INTO accounts (id, email, provider, auth_kind, username, imap_host,
                                       imap_port, smtp_host, smtp_port, created_at)
                 VALUES (1, 'me@test.dev', 'imap', 'password', 'me', '127.0.0.1', 1,
                         '127.0.0.1', 1, 0);
                 INSERT INTO threads (id, account_id, subject_norm, last_message_at)
                 VALUES (1, 1, 'x', 0);",
            )?;
            c.execute(
                "INSERT INTO snoozes (thread_id, account_id, wake_at) VALUES (1, 1, ?1)",
                [snooze],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(core.next_due().await.unwrap(), Some(snooze));
    core.db
        .write(move |c| {
            c.execute(
                "INSERT INTO pending_actions (account_id, kind, payload, state, not_before,
                                              created_at)
                 VALUES (1, 'send', '{}', 'pending', ?1, 0)",
                [send],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(core.next_due().await.unwrap(), Some(send));
    core.shutdown(Duration::from_secs(5)).await;
}

fn with_opens(fence: Option<Arc<dyn SendFence>>) -> CoreOptions {
    CoreOptions {
        send_fence: fence,
        opens_base: Some("https://open.test/".parse().unwrap()),
        ..options(SyncRole::Server)
    }
}

/// Send a message and wait until its row is a sent one.
async fn send_mail(core: &Core, subject: &str, html: Option<&str>, track: Option<bool>) -> i64 {
    let args = serde_json::json!({
        "draftId": null, "accountId": 1, "to": [{ "email": "to@test.dev" }], "cc": [],
        "bcc": [{ "email": "hidden@test.dev" }], "subject": subject, "bodyText": "text",
        "bodyHtml": html, "mode": "new", "attachments": [], "trackOpens": track,
    });
    let id = core
        .save_draft(serde_json::from_value(args).unwrap())
        .await
        .unwrap();
    let send = serde_json::json!({ "draftId": id, "sendAt": now_ms() });
    core.queue_send(serde_json::from_value(send).unwrap())
        .await
        .unwrap();
    wait("the message to be sent", async || {
        core.db
            .write(|c| {
                // Skip the pause before another try.
                Ok(c.execute(
                    "UPDATE pending_actions SET not_before = NULL
                     WHERE kind = 'send' AND state = 'pending'",
                    [],
                )?)
            })
            .await
            .unwrap();
        core.check_now(Duration::from_secs(15)).await.unwrap();
        !core.get_body(id).await.unwrap().is_draft
    })
    .await;
    id
}

/// The HTML a recipient gets.
fn delivered(sink: &Sink, n: usize) -> String {
    let raw = sink.messages.lock().unwrap()[n].clone();
    let mail = comail_core::mime::parse_message(raw.as_bytes()).unwrap();
    mail.html.unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tracked_message_carries_one_image_and_only_its_opens_count() {
    let dir = tempfile::tempdir().unwrap();
    let sink = Sink::default();
    let (port, ca) = sink.start().await;
    let core = start(dir.path(), with_opens(None)).await;
    add_account(&core, port, ca).await;
    stop(core).await;
    let fence = Arc::new(FirstFails::default());
    let core = start(dir.path(), with_opens(Some(fence.clone()))).await;
    assert!(fence.core.set(core.clone()).is_ok());
    core.notify_ui_ready();

    let quote = "<br><br><div>Ann wrote:</div><blockquote>old\
                 <img src=\"https://open.test/o/ffffffffffffffffffffffffffffffff.gif\"></blockquote>";
    let id = send_mail(
        &core,
        "tracked",
        Some(&format!("<p>new</p>{quote}")),
        Some(true),
    )
    .await;
    let html = delivered(&sink, 0);
    assert_eq!(html.matches("open.test").count(), 1, "{html}");
    let (_, rest) = html
        .split_once("<p>new</p><img src=\"https://open.test/o/")
        .unwrap();
    let (token, rest) = rest.split_once(".gif\"").unwrap();
    assert!(rest.contains("Ann wrote:"), "after the quote: {html}");
    // The try that failed had the same image.
    assert_eq!(*fence.tokens.lock().unwrap(), [token, token]);

    // Neither what is shown nor the copy for the Sent folder has it.
    let shown = core.get_body(id).await.unwrap();
    assert!(!shown.html_body.unwrap().contains("open.test"));
    let copy: Vec<u8> = core
        .db
        .read(|c| Ok(c.query_row("SELECT mime FROM pending_sent_copies", [], |r| r.get(0))?))
        .await
        .unwrap();
    let copy = comail_core::mime::parse_message(&copy).unwrap();
    let sent = sink.messages.lock().unwrap()[0].clone();
    let sent = comail_core::mime::parse_message(sent.as_bytes()).unwrap();
    assert_eq!(copy.headers.message_id, sent.headers.message_id);
    assert_eq!(copy.headers.bcc[0].email, "hidden@test.dev");
    let copy = copy.html.unwrap();
    assert!(
        copy.contains("<p>new</p>") && !copy.contains("open.test"),
        "{copy}"
    );

    let opens = async || core.get_body(id).await.unwrap().opens.unwrap();
    assert_eq!((opens().await.first, opens().await.count), (None, 0));
    let at = now_ms() - 3_600_000;
    core.record_open(token, at).await.unwrap();
    // Within the same minute, and unknown or malformed ones.
    core.record_open(token, at + 59_999).await.unwrap();
    core.record_open(&"0".repeat(32), at).await.unwrap();
    core.record_open("' OR 1 --", at).await.unwrap();
    assert_eq!((opens().await.first, opens().await.count), (Some(at), 1));
    // Later, from the future, and one that was handed over late.
    core.record_open(token, at + 60_000).await.unwrap();
    core.record_open(token, i64::MAX).await.unwrap();
    core.record_open(token, at - 60_000).await.unwrap();
    core.record_open(token, at).await.unwrap();
    let now = opens().await;
    assert_eq!((now.first, now.count), (Some(at - 60_000), 4));
    assert!(now.last.unwrap() <= now_ms());

    core.db
        .write(|c| Ok(c.execute("UPDATE message_opens SET count = 1000, last_at = 0", [])?))
        .await
        .unwrap();
    core.record_open(token, now_ms()).await.unwrap();
    assert_eq!((opens().await.last, opens().await.count), (Some(0), 1000));

    core.db
        .write(move |c| comail_core::db::repo::messages::delete(c, id))
        .await
        .unwrap();
    for sql in [
        "SELECT COUNT(*) FROM open_tokens",
        "SELECT COUNT(*) FROM message_opens",
    ] {
        assert_eq!(number(&core, sql).await, 0, "{sql}");
    }
    core.record_open(token, now_ms()).await.unwrap();
    core.shutdown(Duration::from_secs(5)).await;
}

/// The host's first answer is no; it notes the image each try would send.
#[derive(Default)]
struct FirstFails {
    core: OnceLock<Core>,
    tokens: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl SendFence for FirstFails {
    async fn before_send(&self, _: i64) -> Result<()> {
        let db = &self.core.get().unwrap().db;
        let token = db
            .read(|c| Ok(c.query_row("SELECT token FROM open_tokens", [], |r| r.get(0))?))
            .await?;
        let mut tokens = self.tokens.lock().unwrap();
        tokens.push(token);
        match tokens.len() {
            1 => Err(CoreError::Offline),
            _ => Ok(()),
        }
    }

    async fn before_outside_change(&self) -> Result<()> {
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn untracked_messages_leave_as_they_always_did() {
    let dir = tempfile::tempdir().unwrap();
    let sink = Sink::default();
    let (port, ca) = sink.start().await;
    let core = start(dir.path(), with_opens(None)).await;
    add_account(&core, port, ca).await;
    stop(core).await;
    let core = start(dir.path(), with_opens(None)).await;
    core.notify_ui_ready();

    // The setting is off.
    let id = send_mail(&core, "default", Some("<p>a</p>"), None).await;
    assert_eq!(delivered(&sink, 0).trim(), "<p>a</p>");
    assert_eq!(core.get_body(id).await.unwrap().opens, None);

    let mut settings = core.get_settings().await.unwrap();
    settings.open_tracking = true;
    core.set_settings(settings).await.unwrap();
    send_mail(&core, "not this one", Some("<p>b</p>"), Some(false)).await;
    assert_eq!(delivered(&sink, 1).trim(), "<p>b</p>");
    // Plain text stays plain text.
    let id = send_mail(&core, "plain", None, Some(true)).await;
    let raw = sink.messages.lock().unwrap()[2].clone();
    assert!(
        !raw.contains("text/html") && !raw.contains("open.test"),
        "{raw}"
    );
    assert_eq!(core.get_body(id).await.unwrap().opens, None);
    send_mail(&core, "by the setting", Some("<p>c</p>"), None).await;
    assert!(delivered(&sink, 3).contains("https://open.test/o/"));
    core.shutdown(Duration::from_secs(5)).await;

    // The address is gone, and what quotes it stays clean.
    core.db.close().await.unwrap();
    let core = start(dir.path(), options(SyncRole::Server)).await;
    assert_eq!(
        core.open_tracking_status().await.unwrap().reason,
        Some("no_address")
    );
    core.db
        .write(|c| {
            let html = "x<img src='https://open.test/o/00.gif'>y";
            comail_core::db::repo::messages::store_body(c, 1, None, Some(html), None, false, None)
        })
        .await
        .unwrap();
    let html = "SELECT COUNT(*) FROM message_bodies WHERE message_id = 1 AND html_body = 'xy'";
    assert_eq!(number(&core, html).await, 1);
    stop(core).await;
}

#[tokio::test]
async fn an_address_without_https_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let wrong = CoreOptions {
        opens_base: Some("http://open.test".parse().unwrap()),
        ..options(SyncRole::Server)
    };
    assert!(
        Core::start_with(Paths::for_tests(dir.path()), wrong)
            .await
            .is_err()
    );
}

fn announcing(restored: bool) -> CoreOptions {
    CoreOptions {
        announce: true,
        restored,
        ..options(SyncRole::Server)
    }
}

/// An unread message with its text, as sync leaves new mail.
async fn mail_arrives(core: &Core, id: i64) {
    core.db
        .write(move |c| {
            let tx = c.transaction()?;
            tx.execute(
                "INSERT INTO threads (id, account_id, routed_tab) VALUES (?1, 1, 'important')",
                [id],
            )?;
            tx.execute(
                "INSERT INTO messages (id, account_id, folder_id, thread_id, subject, from_addr, date, body_state)
                 VALUES (?1, 1, 1, ?1, 'Subject ' || ?1, 'bob@test.dev', ?2, 'cached')",
                [id, now_ms()],
            )?;
            tx.execute(
                "INSERT INTO message_bodies (message_id, text_body) VALUES (?1, 'Hello')",
                [id],
            )?;
            comail_core::db::repo::notifications::enqueue(&tx, id)?;
            tx.commit()?;
            Ok(())
        })
        .await
        .unwrap();
    changed(core, id);
}

fn changed(core: &Core, id: i64) {
    core.bus.emit(comail_core::events::CoreEvent::MailUpdated {
        thread_ids: vec![id],
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_tells_its_host_which_mail_to_announce() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path(), announcing(false)).await;
    // Port 1: nobody answers, so nothing else changes the mail.
    add_account(&core, 1, String::new()).await;
    let mut signal = core.announcement_signal();
    let mut told = async || {
        tokio::time::timeout(Duration::from_secs(10), signal.changed())
            .await
            .expect("no signal")
            .unwrap();
    };
    let next = async |core: &Core| core.announcements(10).await.unwrap();

    mail_arrives(&core, 1).await;
    told().await;
    let first = next(&core).await;
    let [
        Announcement {
            seq,
            what:
                Announced::New {
                    account: 1,
                    thread: 1,
                    message: 1,
                    sender,
                    subject,
                    excerpt,
                    ..
                },
        },
    ] = &first[..]
    else {
        panic!("{first:?}")
    };
    assert_eq!(
        (sender.as_str(), subject.as_str(), excerpt.as_str()),
        ("bob@test.dev", "Subject 1", "Hello")
    );
    // The host stopped before it had stored it.
    assert_eq!(next(&core).await, first);
    core.announced(*seq).await.unwrap();
    assert!(next(&core).await.is_empty());

    core.db
        .write(|c| Ok(c.execute("UPDATE messages SET is_read = 1", [])?))
        .await
        .unwrap();
    changed(&core, 1);
    told().await;
    let gone = next(&core).await;
    assert!(gone[0].seq > *seq);
    assert_eq!(gone[0].what, Announced::Gone { messages: vec![1] });

    mail_arrives(&core, 2).await;
    told().await;
    stop(core).await;
    // It is all still there after a restart, and nothing comes twice.
    let core = start(dir.path(), announcing(false)).await;
    let waiting = next(&core).await;
    assert_eq!(waiting.len(), 2);
    assert!(matches!(waiting[1].what, Announced::New { message: 2, .. }));
    stop(core).await;

    // Nothing of it is news after a restore.
    let core = start(dir.path(), announcing(true)).await;
    assert!(next(&core).await.is_empty());
    stop(core).await;

    // A host that doesn't ask gets nothing, and nothing piles up for it.
    let core = start(dir.path(), options(SyncRole::Server)).await;
    mail_arrives(&core, 3).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(next(&core).await.is_empty());
    stop(core).await;
}
