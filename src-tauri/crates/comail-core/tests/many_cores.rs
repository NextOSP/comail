//! Several Cores in one process, as a server runs them: account ids repeat, so
//! nothing keyed by one may leak from Core to Core.

use comail_core::accounts::credentials::{CredentialStore, Credentials, Slot};
use comail_core::config::Paths;
use comail_core::error::Result;
use comail_core::models::{Provider, Settings};
use comail_core::oauth::flow;
use comail_core::oauth::loopback::{AuthCode, PendingRedirect, RedirectListener};
use comail_core::oauth::providers::OAuthClient;
use comail_core::{Core, CoreOptions};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct Memory(Arc<Mutex<HashMap<String, String>>>);

impl CredentialStore for Memory {
    fn store(&self, key: &str, secret: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), secret.into());
        Ok(())
    }
    fn load(&self, key: &str) -> Result<Option<String>> {
        Ok(self.0.lock().unwrap().get(key).cloned())
    }
    fn delete(&self, key: &str) -> Result<()> {
        self.0.lock().unwrap().remove(key);
        Ok(())
    }
}

async fn core(root: &std::path::Path, store: &Memory, oauth: OAuthClient) -> Core {
    Core::start_with(
        Paths::for_tests(root),
        CoreOptions {
            credentials: Credentials::new(store.clone()),
            oauth,
            local_embeddings: false,
            mcp_server: false,
            ..Default::default()
        },
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn cores_keep_their_secrets_and_oauth_apps_apart() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (store_a, store_b) = (Memory::default(), Memory::default());
    let (oauth_a, oauth_b) = (OAuthClient::default(), OAuthClient::default());
    let a = core(dir_a.path(), &store_a, oauth_a.clone()).await;
    let b = core(dir_b.path(), &store_b, oauth_b.clone()).await;

    a.set_ai_key("key of a".into()).await.unwrap();
    assert!(a.ai_status().await.unwrap().configured);
    assert!(!b.ai_status().await.unwrap().configured);

    // The same account id in both: each reads back its own.
    let (secrets_a, secrets_b) = (Credentials::new(store_a), Credentials::new(store_b));
    secrets_a.store(1, Slot::Password, "a").unwrap();
    secrets_b.store(1, Slot::Password, "b").unwrap();
    b.remove_account(1).await.unwrap();
    assert_eq!(secrets_a.load(1, Slot::Password).unwrap(), "a");
    assert!(secrets_b.load(1, Slot::Password).is_err());

    a.set_settings(Settings {
        ms_client_id: "app of a".into(),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(
        oauth_a.resolve_credentials(Provider::Microsoft).unwrap().0,
        "app of a"
    );
    assert!(oauth_b.resolve_credentials(Provider::Microsoft).is_err());
}

#[tokio::test]
async fn the_mcp_server_stays_off_when_the_host_forbids_it() {
    let dir = tempfile::tempdir().unwrap();
    let core = core(dir.path(), &Memory::default(), OAuthClient::default()).await;
    core.set_settings(Settings {
        mcp_enabled: true,
        ..Default::default()
    })
    .await
    .unwrap();
    assert!(!core.mcp_status().await.unwrap().running);
}

/// A host's own redirect address, answering with the wrong `state`.
struct Hosted;
struct Forged;

#[async_trait::async_trait]
impl RedirectListener for Hosted {
    async fn listen(&self, state: &str) -> Result<Box<dyn PendingRedirect>> {
        assert!(!state.is_empty());
        Ok(Box::new(Forged))
    }
}

#[async_trait::async_trait]
impl PendingRedirect for Forged {
    fn redirect_uri(&self) -> String {
        "https://mail.example.com/oauth/callback".into()
    }
    async fn wait_for_code(self: Box<Self>, _: std::time::Duration) -> Result<AuthCode> {
        Ok(AuthCode {
            code: "stolen".into(),
            state: Some("someone else's".into()),
        })
    }
}

#[tokio::test]
async fn sign_in_uses_the_hosts_redirect_and_still_checks_state() {
    let client = OAuthClient::new(Arc::new(Hosted));
    client.set_configured(Provider::Microsoft, "id", "");
    let mut opened = String::new();
    let result = flow::authorize(&client, Provider::Microsoft, |url| opened = url).await;
    assert!(opened.contains("redirect_uri=https%3A%2F%2Fmail.example.com%2Foauth%2Fcallback"));
    assert!(result.err().unwrap().to_string().contains("state mismatch"));
}

/// A server closes one person's Core while the process goes on. Nothing of it
/// may keep running or keep the database open.
#[tokio::test]
async fn a_stopped_core_lets_go_of_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let store = Memory::default();
    let a = core(dir.path(), &store, OAuthClient::default()).await;
    // An account whose server can't be reached keeps its tasks retrying.
    a.db.write(|conn| {
        Ok(conn.execute_batch(
            "INSERT INTO accounts (id, email, provider, auth_kind, username,
             imap_host, imap_port, smtp_host, smtp_port, created_at)
             VALUES (1,'me@test.dev','imap','password','me','127.0.0.1',1,'127.0.0.1',1,0)",
        )?)
    })
    .await
    .unwrap();
    a.notify_ui_ready();
    let wal = Paths::for_tests(dir.path())
        .db_file()
        .with_extension("db-wal");
    assert!(wal.exists());

    assert!(a.shutdown(std::time::Duration::from_secs(10)).await);
    drop(a);
    // SQLite removes the log when the last connection closes. The Core's own
    // two can close at the same moment, each taking the other for the last, so
    // one more is opened: it is the last only when nothing else is left.
    for _ in 0..200 {
        let conn = rusqlite::Connection::open(wal.with_extension("db")).unwrap();
        conn.query_row("SELECT COUNT(*) FROM accounts", [], |r| r.get::<_, i64>(0))
            .unwrap();
        drop(conn);
        if !wal.exists() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(!wal.exists(), "something still holds the database");
    let again = core(dir.path(), &store, OAuthClient::default()).await;
    assert_eq!(again.list_accounts().await.unwrap().len(), 1);
}

/// A refused password must not replace the stored one.
#[tokio::test]
async fn a_new_password_is_stored_only_when_it_works() {
    let dir = tempfile::tempdir().unwrap();
    let store = Memory::default();
    let a = core(dir.path(), &store, OAuthClient::default()).await;
    a.db.write(|conn| {
        Ok(conn.execute_batch(
            "INSERT INTO accounts (id, email, provider, auth_kind, username,
             imap_host, imap_port, smtp_host, smtp_port, created_at)
             VALUES (1,'me@test.dev','imap','password','me','127.0.0.1',1,'127.0.0.1',1,0),
                    (2,'me@gmail.com','gmail','oauth2','me','127.0.0.1',1,'127.0.0.1',1,0)",
        )?)
    })
    .await
    .unwrap();
    let secrets = Credentials::new(store);
    secrets.store(1, Slot::Password, "old").unwrap();
    assert!(a.set_account_password(1, "new".into()).await.is_err());
    assert_eq!(secrets.load(1, Slot::Password).unwrap(), "old");
    assert!(a.set_account_password(2, "new".into()).await.is_err());
    assert!(secrets.load(2, Slot::Password).is_err());
}

/// A backup may list mail that was sent after it was made.
#[tokio::test]
async fn a_restored_backup_sends_nothing_by_itself() {
    let dir = tempfile::tempdir().unwrap();
    let store = Memory::default();
    let a = core(dir.path(), &store, OAuthClient::default()).await;
    a.db.write(|conn| {
        conn.execute_batch(
            "INSERT INTO accounts (id, email, provider, auth_kind, username,
             imap_host, imap_port, smtp_host, smtp_port, created_at)
             VALUES (1,'me@test.dev','imap','password','me','h',993,'h',587,0);
             INSERT INTO messages (id, account_id, date, is_draft) VALUES (1,1,0,1), (2,1,0,1);",
        )?;
        for draft in [1, 2] {
            comail_core::db::repo::actions::queue_send(conn, draft, 1000)?;
        }
        Ok(conn.execute_batch(
            "INSERT INTO pending_actions (account_id, kind, state, created_at)
             VALUES (1,'archive','pending',0)",
        )?)
    })
    .await
    .unwrap();
    assert!(a.shutdown(std::time::Duration::from_secs(10)).await);
    drop(a);

    // Starting twice with the mark, as after a crash in between, is fine.
    for _ in 0..2 {
        let restored = Core::start_with(
            Paths::for_tests(dir.path()),
            CoreOptions {
                credentials: Credentials::new(store.clone()),
                local_embeddings: false,
                mcp_server: false,
                restored: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let (due, states) = restored
            .db
            .read(|conn| {
                let due = comail_core::db::repo::actions::due(conn, 1, i64::MAX, 10)?;
                let mut stmt =
                    conn.prepare("SELECT kind || ':' || state FROM pending_actions ORDER BY id")?;
                let states = stmt
                    .query_map([], |r| r.get::<_, String>(0))?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                Ok((due, states))
            })
            .await
            .unwrap();
        assert_eq!(states, ["send:failed", "send:failed", "archive:pending"]);
        assert!(due.iter().all(|action| action.kind != "send"));
        // Queueing it again needs a decision by the person.
        let again = restored
            .queue_send(comail_core::models::QueueSendArgs {
                draft_id: 1,
                send_at: None,
                follow_up_at: None,
            })
            .await;
        assert!(again.is_err());
        assert!(restored.shutdown(std::time::Duration::from_secs(10)).await);
    }
}
