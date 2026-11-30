use super::*;

// The released schema at fab31c38 predates the captured source mailbox epoch.
const OLD_MOVE: &str = r#"{"srcFolderId":1,"srcUid":7,"targetFolderId":2}"#;

struct Mailboxes {
    folder: String,
    source: Vec<u32>,
    target: Vec<u32>,
}

impl MoveRemote for Mailboxes {
    async fn select_source(&mut self, folder: &str) -> Result<Option<i64>> {
        self.folder = folder.to_owned();
        Ok(Some(if folder == "INBOX" { 12 } else { 25 }))
    }

    async fn target_status(&mut self, folder: &str) -> Result<(Option<i64>, Option<i64>)> {
        Ok((self.select_source(folder).await?, Some(100)))
    }

    async fn search_key(&mut self, _: &crate::provider::RemoteKey) -> Result<Vec<u32>> {
        Ok(match self.folder.as_str() {
            "INBOX" => self.source.clone(),
            "Archive" => self.target.clone(),
            other => panic!("unexpected folder {other}"),
        })
    }

    async fn verify_key(&mut self, uid: u32, key: &crate::provider::RemoteKey) -> Result<bool> {
        Ok(self.search_key(key).await?.contains(&uid))
    }

    async fn uid_exists(&mut self, _: u32) -> Result<bool> {
        panic!("the old folder number now belongs to unrelated mail")
    }

    async fn move_plan(&mut self) -> Result<imap::MovePlan> {
        panic!("upgrade recovery must be read-only")
    }

    async fn transfer_uid(
        &mut self,
        _: imap::MovePlan,
        _: u32,
        _: &str,
    ) -> Result<Option<imap::CopiedUid>> {
        panic!("upgrade recovery attempted a second transfer")
    }

    async fn delete_copied_source(&mut self, _: u32) -> Result<()> {
        panic!("upgrade recovery attempted to delete a server message")
    }
}

fn upgraded_mailbox(
    paths: crate::config::Paths,
    message_id: Option<&str>,
    gmail_id: Option<&str>,
    move_state: &str,
) -> SyncCtx {
    use rusqlite::{Connection, params};
    {
        let mut c = Connection::open(paths.db_file()).unwrap();
        crate::db::migrations::run_through(&mut c, 27);
        assert_eq!(
            c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            27
        );
        crate::db::testutil::seed_account(&c);
        if gmail_id.is_some() {
            c.execute("UPDATE accounts SET provider='gmail' WHERE id=1", [])
                .unwrap();
        }
        c.execute_batch("
            UPDATE folders SET uidvalidity=12,backfill_done=1,backfill_cursor=7 WHERE id=1;
            INSERT INTO folders(id,account_id,imap_name,role,uidvalidity,backfill_done,backfill_cursor)
              VALUES (2,1,'Archive','archive',25,1,7);
            INSERT INTO threads(id,account_id,subject_norm,last_message_at) VALUES(1,1,'invoice',1000);
            INSERT INTO messages(id,account_id,thread_id,folder_id,uid,date,from_addr,subject,is_starred)
              VALUES(1,1,1,2,NULL,1000,'sender@example.test','Invoice',1);
            INSERT INTO messages(id,account_id,thread_id,date,subject,is_draft,is_outgoing)
              VALUES(2,1,1,1000,'Re: Invoice',1,1);
            INSERT INTO message_bodies(message_id,text_body) VALUES(1,'Cached original'),(2,'Unsent answer');
            INSERT INTO drafts_meta(message_id,mode,in_reply_to_message_id) VALUES(2,'reply',1);
        ").unwrap();
        c.execute(
            "UPDATE messages SET message_id=?1,gm_msgid=?2 WHERE id=1",
            params![message_id, gmail_id],
        )
        .unwrap();
        c.execute("INSERT INTO pending_actions(id,account_id,thread_id,message_id,kind,payload,state,created_at)
                     VALUES(1,1,1,1,'archive',?1,?2,1000)", params![OLD_MOVE,move_state]).unwrap();
        if move_state == "failed" {
            c.execute(
                "UPDATE pending_actions SET last_error='NO failed',finished_at=2000,
                      not_before=?1 WHERE id=1",
                [i64::MAX],
            )
            .unwrap();
        }
        c.execute(
            "INSERT INTO pending_actions(id,account_id,thread_id,message_id,kind,created_at)
                     VALUES(2,1,1,1,'star',1001)",
            [],
        )
        .unwrap();
    }
    let db = crate::db::Db::open(&paths.db_file()).unwrap();
    SyncCtx {
        db,
        bus: crate::events::EventBus::new(),
        paths: std::sync::Arc::new(paths),
        tokens: crate::oauth::tokens::TokenProvider::new(),
    }
}

async fn recover(ctx: &SyncCtx, source: Vec<u32>, target: Vec<u32>) -> Result<()> {
    let action = ctx
        .db
        .write(|c| {
            repo::actions::recover_inflight(c)?;
            assert!(
                repo::actions::due(c, 1, now_ms(), 8)?
                    .iter()
                    .any(|a| a.id == 1)
            );
            assert!(repo::actions::try_claim(c, 1)?);
            Ok(repo::actions::get(c, 1)?.unwrap())
        })
        .await?;
    assert_eq!(action.payload["movePhase"], "legacy");
    assert!(action.payload["srcUidValidity"].is_null());
    let mut remote = Mailboxes {
        folder: String::new(),
        source,
        target,
    };
    let outcome = move_action(ctx, &mut remote, &action).await;
    record_outcomes(ctx, &[action], &outcome).await?;
    outcome
}

fn header(uid: u32, id: &str, subject: &str) -> imap::FetchedHeader {
    imap::FetchedHeader {
        uid, flags: Default::default(), gm_msgid: None, internal_date_ms: Some(1000),
        size: Some(160), has_attachments: false, mime_plan: None,
        header_bytes: format!("From: sender@example.test\r\nTo: me@test.dev\r\nSubject: {subject}\r\nMessage-ID: <{id}>\r\n\r\n").into_bytes(),
    }
}

#[tokio::test]
async fn v27_unverified_move_preserves_the_reply_and_sync_recovers_the_real_folders() {
    for (message_id, old_state) in [
        // Startup could reset an interrupted move without increasing attempts.
        (Some("<original@example.test>"), "pending"),
        (None, "pending"),
        // A terminal error in version 27 left the optimistic target in place.
        (Some("<original@example.test>"), "failed"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let paths = crate::config::Paths::for_tests(root.path());
        let ctx = upgraded_mailbox(paths, message_id, None, old_state);
        let result = recover(&ctx, vec![81], Vec::new()).await;
        assert!(matches!(
            result.unwrap_err().underlying(),
            CoreError::ActionRejected(_)
        ));
        let (config, inbox) = ctx
            .db
            .read(|c| {
                let row = repo::messages::get_row(c, 1)?.unwrap();
                assert_eq!((row.folder_id, row.uid), (None, None));
                assert_eq!(repo::actions::get(c, 1)?.unwrap().state, "failed");
                assert_eq!(repo::actions::get(c, 2)?.unwrap().state, "failed");
                for folder in [1, 2] {
                    let folder = repo::folders::get(c, folder)?.unwrap();
                    assert!(!folder.backfill_done && folder.backfill_cursor.is_none());
                }
                Ok((
                    repo::accounts::get_config(c, 1)?.unwrap(),
                    repo::folders::get(c, 1)?.unwrap(),
                ))
            })
            .await
            .unwrap();
        crate::sync::engine::store_headers(
            &ctx,
            &config,
            &inbox,
            vec![
                header(7, "unrelated@example.test", "Different message"),
                header(81, "original@example.test", "Invoice"),
            ],
            None,
        )
        .await
        .unwrap();
        ctx.db
            .write(|c| {
                assert!(
                    repo::actions::enqueue(
                        c,
                        1,
                        "mark_read",
                        Some(1),
                        Some(1),
                        &serde_json::json!({}),
                        None
                    )
                    .is_err()
                );
                Ok(())
            })
            .await
            .unwrap();
        ctx.db.read(|c| {
            assert_eq!(c.query_row("SELECT count(*) FROM messages WHERE folder_id=2", [], |r| r.get::<_, i64>(0))?, 0);
            for (uid, subject) in [(7, "Different message"),(81,"Invoice")] {
                let server_row = repo::messages::by_folder_uid(c, 1, uid)?.unwrap();
                assert_ne!(server_row.id, 1);
                assert_eq!(server_row.subject, subject);
                assert!(!server_row.is_starred);
            }
            let (cache, reply, parent): (String,String,i64) = c.query_row(
                "SELECT original.text_body,reply.text_body,d.in_reply_to_message_id FROM drafts_meta d
                 JOIN message_bodies original ON original.message_id=d.in_reply_to_message_id
                 JOIN message_bodies reply ON reply.message_id=d.message_id WHERE d.message_id=2",
                [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
            assert_eq!((cache.as_str(),reply.as_str(),parent),("Cached original","Unsent answer",1));
            Ok(())
        }).await.unwrap();
    }
}

#[tokio::test]
async fn v27_move_uses_a_unique_stable_identity_in_the_source_or_destination() {
    for (source, target, folder, uid, state) in [
        (vec![81], vec![], 1, 81, "failed"),
        (vec![], vec![90], 2, 90, "done"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let ctx = upgraded_mailbox(
            crate::config::Paths::for_tests(root.path()),
            None,
            Some("7788"),
            "inflight",
        );
        let result = recover(&ctx, source, target).await;
        assert_eq!(result.is_ok(), state == "done");
        ctx.db
            .read(move |c| {
                let row = repo::messages::get_row(c, 1)?.unwrap();
                assert_eq!((row.folder_id, row.uid), (Some(folder), Some(uid)));
                assert_eq!(repo::actions::get(c, 1)?.unwrap().state, state);
                Ok(())
            })
            .await
            .unwrap();
    }
}
