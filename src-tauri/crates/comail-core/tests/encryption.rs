//! The promise of `DbOptions::key`: nothing readable reaches the disk, and a
//! wrong key never costs anyone their mail.

use comail_core::db::{Db, DbKey, DbOptions};
use std::path::Path;

fn options(key: Option<[u8; 32]>) -> DbOptions {
    DbOptions {
        page_cache_kib: 4096,
        key: key.map(DbKey::new),
        ..Default::default()
    }
}

fn open_error(path: &Path, key: Option<[u8; 32]>) -> String {
    match Db::open_with(path, options(key)) {
        Ok(_) => panic!("opened"),
        Err(e) => e.to_string(),
    }
}

/// A key this build can't use must stop the start, not be ignored.
#[cfg(not(feature = "encryption"))]
#[test]
fn a_build_without_encryption_refuses_a_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    assert!(open_error(&path, Some([1; 32])).contains("can't open encrypted"));
    assert!(!path.exists());
}

#[cfg(feature = "encryption")]
mod encrypted {
    use super::*;
    use comail_core::accounts::credentials::{CredentialStore, Credentials};
    use comail_core::config::Paths;
    use comail_core::models::{Address, SaveDraftArgs};
    use comail_core::{Core, CoreOptions};

    const KEY: [u8; 32] = [9; 32];

    /// Every file under `dir` with its contents.
    fn files(dir: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                found.extend(files(&path));
            } else {
                let bytes = std::fs::read(&path).unwrap();
                found.push((path, bytes));
            }
        }
        found
    }

    async fn close(db: Db, path: &Path) {
        // Not by dropping it: its two connections can then close at the same
        // moment, each taking the other for the last, and leave the log.
        db.close().await.unwrap();
        let wal = path.with_extension("db-wal");
        assert!(!wal.exists(), "the database is still open");
    }

    #[tokio::test]
    async fn a_wrong_or_missing_key_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        let db = Db::open_with(&path, options(Some(KEY))).unwrap();
        db.write(|c| Ok(c.execute_batch("INSERT INTO app_settings VALUES ('marker', 'kept')")?))
            .await
            .unwrap();
        close(db, &path).await;

        let before = files(dir.path());
        assert!(!before[0].1.starts_with(b"SQLite format 3"));
        let wrong = open_error(&path, Some([8; 32]));
        assert!(wrong.contains("does not open"), "{wrong}");
        assert!(!wrong.contains("0808"), "an error must not show the key");
        assert!(open_error(&path, None).contains("encrypted or damaged"));
        assert!(before == files(dir.path()), "a refused open left a trace");

        let db = Db::open_with(&path, options(Some(KEY))).unwrap();
        let kept: String = db
            .read(|c| {
                Ok(c.query_row(
                    "SELECT value FROM app_settings WHERE key = 'marker'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(kept, "kept");
        close(db, &path).await;
    }

    #[tokio::test]
    async fn a_key_does_not_touch_an_unencrypted_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        close(Db::open_with(&path, options(None)).unwrap(), &path).await;
        let before = files(dir.path());
        assert!(open_error(&path, Some(KEY)).contains("not encrypted"));
        assert!(before == files(dir.path()));
        close(Db::open_with(&path, options(None)).unwrap(), &path).await;
    }

    struct NoSecrets;
    impl CredentialStore for NoSecrets {
        fn store(&self, _: &str, _: &str) -> comail_core::error::Result<()> {
            Ok(())
        }
        fn load(&self, _: &str) -> comail_core::error::Result<Option<String>> {
            Ok(None)
        }
        fn delete(&self, _: &str) -> comail_core::error::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn no_file_in_the_folder_can_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let core = Core::start_with(
            Paths::for_tests(dir.path()),
            CoreOptions {
                credentials: Credentials::new(NoSecrets),
                db: options(Some(KEY)),
                local_embeddings: false,
                mcp_server: false,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        core.db
            .write(|c| {
                Ok(c.execute_batch(
                    "INSERT INTO accounts (id, email, provider, auth_kind, username,
                     imap_host, imap_port, smtp_host, smtp_port, created_at)
                     VALUES (1,'me@test.dev','imap','password','me','h',993,'h',587,0)",
                )?)
            })
            .await
            .unwrap();

        const TEXT: &str = "pineapple harvest report";
        let picked = outside.path().join("picked.txt");
        std::fs::write(&picked, TEXT).unwrap();
        let handed_over = core.stage_file("notes.txt", TEXT.as_bytes()).await.unwrap();
        let mut from_disk = handed_over.clone();
        from_disk.file_path = picked.to_string_lossy().into_owned();
        // What a received email brought, forwarded from where it is kept.
        let received = dir.path().join("received.txt");
        let kept = core.db.files();
        kept.write(&received, TEXT.as_bytes()).await.unwrap();
        let mut forwarded = handed_over.clone();
        forwarded.file_path = received.to_string_lossy().into_owned();
        let draft = core
            .save_draft(SaveDraftArgs {
                draft_id: None,
                account_id: 1,
                to: vec![Address {
                    name: None,
                    email: "you@test.dev".into(),
                }],
                cc: vec![],
                bcc: vec![],
                subject: TEXT.into(),
                body_text: TEXT.into(),
                body_html: None,
                mode: "new".into(),
                in_reply_to_message_id: None,
                attachments: vec![handed_over, from_disk, forwarded],
                planned_send_at: None,
                planned_done: false,
                track_opens: None,
            })
            .await
            .unwrap();

        // The attachments and the draft itself read back.
        let saved = core.get_draft(draft).await.unwrap();
        assert_eq!(saved.body_text, TEXT);
        assert_eq!(saved.attachments.len(), 3);
        for attachment in &saved.attachments {
            let bytes = core.db.files().read(&attachment.file_path).await.unwrap();
            assert_eq!(bytes, TEXT.as_bytes());
        }

        // Full-text search and its index work, and leak nothing either.
        let hits: i64 = core
            .db
            .write(|c| {
                c.execute(
                    "INSERT INTO messages_fts (rowid, subject, from_text, to_text, body)
                     VALUES (900, 'pineapple harvest report', '', '', '')",
                    [],
                )?;
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM messages_fts WHERE messages_fts MATCH 'pineapple'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .await
            .unwrap();
        assert!(hits >= 1);
        let mode: String = core
            .db
            .read(|c| Ok(c.pragma_query_value(None, "journal_mode", |r| r.get(0))?))
            .await
            .unwrap();
        assert_eq!(mode, "wal");

        let all = files(dir.path());
        assert!(all.len() >= 4, "database, log and two attachments: {all:?}");
        for (path, bytes) in all {
            for word in ["pineapple", "you@test.dev", "CREATE TABLE"] {
                assert!(
                    !bytes.windows(word.len()).any(|w| w == word.as_bytes()),
                    "{} contains {word:?}",
                    path.display()
                );
            }
        }
        // SQLCipher and OpenSSL take themselves apart when the process exits, so
        // a program ends its engine and closes the database first.
        assert!(core.shutdown(std::time::Duration::from_secs(10)).await);
        core.db.close().await.unwrap();
    }
}
