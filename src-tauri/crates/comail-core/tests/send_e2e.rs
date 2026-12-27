//! End-to-end send test: reply draft -> queue_send -> executor -> SMTP sink.
//! Needs the Dovecot container (IMAP, user "senduser") plus the STARTTLS
//! sink from scratchpad/smtp_sink.py on port 10588.
//! Gated: COMAIL_TEST_IMAP=1 and COMAIL_TEST_SINK_DIR=<sink output dir>.

mod support;

use comail_core::Core;
use comail_core::config::Paths;
use comail_core::imap;
use comail_core::models::*;
use std::time::{Duration, Instant};

async fn wait_for<T, F, Fut>(what: &str, timeout: Duration, mut f: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let start = Instant::now();
    loop {
        if let Some(v) = f().await {
            return v;
        }
        assert!(
            start.elapsed() < timeout,
            "timed out after {timeout:?} waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
}

// Other sends can arrive while this test waits. Identify our own envelope
// first, then read the message saved beside it by the SMTP sink.
fn find_delivery(dir: &std::path::Path, recipient: &str) -> Option<(String, String)> {
    let rcpt = format!("RCPT TO:<{recipient}>");
    std::fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        if path.extension()?.to_str()? != "envelope" {
            return None;
        }
        let envelope = std::fs::read_to_string(&path).ok()?;
        if !envelope
            .lines()
            .any(|line| line.eq_ignore_ascii_case(&rcpt))
        {
            return None;
        }
        let eml = std::fs::read_to_string(path.with_extension("eml")).ok()?;
        Some((eml, envelope))
    })
}

#[test]
fn sink_matches_only_this_runs_envelope() {
    let dir = tempfile::tempdir().unwrap();
    let save = |name: &str, to: &str| {
        std::fs::write(dir.path().join(format!("{name}.eml")), name).unwrap();
        std::fs::write(
            dir.path().join(format!("{name}.envelope")),
            format!("RCPT TO:<{to}>\n"),
        )
        .unwrap();
    };
    save("old", "old@example.test");
    assert!(find_delivery(dir.path(), "current@example.test").is_none());
    save("current", "current@example.test");
    save("later", "other@example.test");
    assert_eq!(
        find_delivery(dir.path(), "current@example.test").unwrap().0,
        "current"
    );
}

async fn seed() {
    let creds = imap::ImapCredentials::Password {
        user: "senduser".into(),
        password: "pass".into(),
    };
    let mut s = imap::connect("127.0.0.1", 10993, creds)
        .await
        .expect("seed connect");
    for folder in ["Sent", "Drafts", "Trash", "Junk", "Archive"] {
        let _ = imap::create_folder(&mut s, folder).await;
    }
    for folder in ["INBOX", "Sent"] {
        if imap::select(&mut s, folder).await.is_ok() {
            for uid in imap::uid_search_all(&mut s).await.unwrap_or_default() {
                let _ = imap::store_flag(&mut s, uid, "\\Deleted", true).await;
            }
            let _ = imap::expunge_all(&mut s).await;
        }
    }
    let date = chrono::Utc::now().to_rfc2822();
    let raw = format!(
        "Message-ID: <m1@example.com>\r\nFrom: Alice Chen <alice@example.com>\r\n\
         To: Send User <senduser@example.com>\r\nSubject: Quarterly report draft\r\n\
         Date: {date}\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n\
         Can you review the revenue section before Friday?\r\n"
    );
    imap::select(&mut s, "INBOX").await.expect("select");
    imap::append(&mut s, "INBOX", raw.as_bytes(), false)
        .await
        .expect("append");
    imap::logout(s).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn reply_send_reaches_smtp_and_sent_folder() {
    if std::env::var("COMAIL_TEST_IMAP").as_deref() != Ok("1") {
        eprintln!("skipping (set COMAIL_TEST_IMAP=1)");
        return;
    }
    let Ok(sink_dir) = std::env::var("COMAIL_TEST_SINK_DIR") else {
        eprintln!("skipping (set COMAIL_TEST_SINK_DIR)");
        return;
    };
    if !support::in_test_process(reply_send_reaches_smtp_and_sent_folder, true) {
        return;
    }
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "comail_core=debug".into()),
        )
        .try_init();

    seed().await;

    let tmp = tempfile::tempdir().unwrap();
    let core = Core::start(Paths::for_tests(tmp.path())).await.unwrap();
    core.add_account_password(AddPasswordAccountArgs {
        email: "senduser@example.com".into(),
        display_name: Some("Send User".into()),
        username: "senduser".into(),
        password: "pass".into(),
        imap_host: "127.0.0.1".into(),
        imap_port: 10993,
        smtp_host: "127.0.0.1".into(),
        smtp_port: 10588, // the sink
        imap_security: Default::default(),
        trusted_certificate: None,
    })
    .await
    .expect("add account");

    // Wait for Alice's message to sync in.
    let thread = wait_for("alice thread", Duration::from_secs(60), || async {
        let p = core
            .list_threads(View::Inbox, None, None, None, None, None, 10)
            .await
            .unwrap();
        p.threads.into_iter().next()
    })
    .await;
    let detail = core.get_thread(thread.id).await.unwrap();
    let parent = &detail.messages[0];
    let blind_recipient = format!("blind-{:032x}@example.test", rand::random::<u128>());

    // Compose a reply and send it "now" (bypass the undo window).
    let draft_id = core
        .save_draft(SaveDraftArgs {
            draft_id: None,
            account_id: parent.account_id,
            to: vec![Address {
                name: Some("Alice Chen".into()),
                email: "alice@example.com".into(),
            }],
            cc: vec![],
            bcc: vec![Address {
                name: None,
                email: blind_recipient.clone(),
            }],
            subject: "Re: Quarterly report draft".into(),
            body_text: "Reviewed - the revenue section looks solid. Ship it.".into(),
            body_html: Some("Reviewed - the revenue section looks <b>solid</b>. Ship it.".into()),
            mode: "reply".into(),
            in_reply_to_message_id: Some(parent.id),
            attachments: vec![],
            planned_send_at: None,
            planned_done: false,
            track_opens: None,
        })
        .await
        .expect("save draft");
    let result = core
        .queue_send(QueueSendArgs {
            draft_id,
            send_at: Some(now_ms()),
            follow_up_at: None,
        })
        .await
        .expect("queue send");
    eprintln!(
        "queued action {} dispatch at {}",
        result.action_id, result.dispatch_at
    );

    // The sink receives the message (scheduler nudges the actor within ~5s).
    let (eml, envelope) = wait_for("sink delivery", Duration::from_secs(60), || async {
        find_delivery(std::path::Path::new(&sink_dir), &blind_recipient)
    })
    .await;

    assert!(
        eml.contains("To: ") && eml.contains("alice@example.com"),
        "To header"
    );
    assert!(
        eml.contains("Subject: Re: Quarterly report draft"),
        "Subject"
    );
    assert!(
        eml.contains("In-Reply-To: <m1@example.com>"),
        "In-Reply-To:\n{eml}"
    );
    assert!(eml.contains("References: <m1@example.com>"), "References");
    assert!(eml.contains("revenue section looks solid"), "body");
    assert!(envelope.contains("alice@example.com"), "envelope rcpt");
    assert!(envelope.contains(&blind_recipient), "Bcc envelope rcpt");
    assert!(!eml.contains(&blind_recipient), "private Bcc address");

    // Local state: the draft became a sent message in the same thread.
    let detail = wait_for("local sent state", Duration::from_secs(30), || async {
        let d = core.get_thread(thread.id).await.unwrap();
        d.messages
            .iter()
            .any(|m| m.is_outgoing && !m.is_draft && m.subject.starts_with("Re:"))
            .then_some(d)
    })
    .await;
    assert_eq!(detail.messages.len(), 2, "reply joined the thread");

    // Server state: APPEND put a copy in the Sent folder.
    let sent = wait_for("sent folder copy", Duration::from_secs(30), || async {
        let creds = imap::ImapCredentials::Password {
            user: "senduser".into(),
            password: "pass".into(),
        };
        let mut s = imap::connect("127.0.0.1", 10993, creds).await.ok()?;
        let sel = imap::select(&mut s, "Sent").await.ok()?;
        let raw = if sel.exists == 1 {
            let uid = imap::uid_search_all(&mut s)
                .await
                .ok()?
                .into_iter()
                .next()?;
            imap::fetch_full(&mut s, uid).await.ok()?
        } else {
            None
        };
        imap::logout(s).await;
        raw
    })
    .await;
    let saved = comail_core::mime::parse_message(&sent).unwrap();
    assert_eq!(saved.headers.bcc[0].email, blind_recipient);
    let delivered = comail_core::mime::parse_message(eml.as_bytes()).unwrap();
    assert!(delivered.headers.message_id.is_some());
    assert_eq!(delivered.headers.message_id, saved.headers.message_id);

    eprintln!("send e2e OK: SMTP delivery, References headers, Sent APPEND, local thread state");
}
