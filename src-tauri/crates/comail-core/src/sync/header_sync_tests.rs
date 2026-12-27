use super::*;
use crate::db::testutil;
use rusqlite::params;

async fn fixture() -> (tempfile::TempDir, SyncCtx, AccountConfig, Folder) {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::for_tests(dir.path());
    let db = Db::open(&paths.db_file()).unwrap();
    let (config, folder) = db
        .write(|conn| {
            testutil::seed_account(conn);
            repo::folders::set_uid_state(conn, 1, Some(5), Some(50), None)?;
            Ok((
                repo::accounts::get_config(conn, 1)?.unwrap(),
                repo::folders::get(conn, 1)?.unwrap(),
            ))
        })
        .await
        .unwrap();
    (
        dir,
        SyncCtx {
            db,
            bus: EventBus::new(),
            paths: Arc::new(paths),
            tokens: TokenProvider::new(),
            send_fence: None,
            last_checked: None,
        },
        config,
        folder,
    )
}

fn header(uid: u32, subject: &str) -> FetchedHeader {
    FetchedHeader {
        uid,
        flags: Default::default(),
        internal_date_ms: Some(1000),
        gm_msgid: None,
        gm_thrid: None,
        size: Some(100),
        has_attachments: false,
        mime_plan: None,
        header_bytes: format!(
            "From: writer@test.dev\r\nMessage-ID: <same@test.dev>\r\nSubject: {subject}\r\n\r\n"
        )
        .into_bytes(),
    }
}

#[tokio::test]
async fn reset_rejects_late_headers_retry_ledger_and_checkpoint() {
    let (_dir, ctx, cfg, old) = fixture().await;
    let fresh = ctx
        .db
        .write(|conn| {
            let tx = conn.transaction()?;
            repo::sync_failures::record_header(&tx, 1, 7, None, "old mail")?;
            repo::folders::reset_uid_mappings(&tx, 1)?;
            repo::folders::set_uid_state(&tx, 1, Some(6), Some(8), None)?;
            let folder = repo::folders::get(&tx, 1)?.unwrap();
            tx.commit()?;
            Ok(folder)
        })
        .await
        .unwrap();
    assert!(
        store_headers(&ctx, &cfg, &old, vec![header(7, "Old message")], None)
            .await
            .is_err()
    );
    assert!(
        ledger_unreadable_headers(&ctx, &old, vec![7])
            .await
            .is_err()
    );
    assert!(
        write_folder_epoch(&ctx, &old, |conn| repo::folders::set_backfill(
            conn,
            1,
            Some(1),
            true
        ))
        .await
        .is_err()
    );
    store_headers(&ctx, &cfg, &fresh, vec![header(7, "Replacement")], None)
        .await
        .unwrap();
    ctx.db
        .read(|conn| {
            assert_eq!(
                repo::messages::by_folder_uid(conn, 1, 7)?.unwrap().subject,
                "Replacement"
            );
            assert_eq!(repo::folders::get(conn, 1)?.unwrap().backfill_cursor, None);
            assert!(repo::sync_failures::due_headers(conn, 1, i64::MAX, 10)?.is_empty());
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn distinct_uids_and_independent_folder_copies_survive_repeated_ids() {
    let (_dir, ctx, cfg, inbox) = fixture().await;
    let archive = ctx
        .db
        .write(|conn| {
            let fid = repo::folders::upsert(conn, 1, "Archive", None, Some("archive"))?;
            Ok(repo::folders::get(conn, fid)?.unwrap())
        })
        .await
        .unwrap();
    store_headers(
        &ctx,
        &cfg,
        &inbox,
        vec![header(3, "First"), header(7, "Second")],
        None,
    )
    .await
    .unwrap();
    store_headers(&ctx, &cfg, &archive, vec![header(3, "First")], None)
        .await
        .unwrap();
    store_headers(&ctx, &cfg, &inbox, vec![header(7, "Second")], None)
        .await
        .unwrap();
    ctx.db
        .read(move |conn| {
            assert_eq!(
                repo::messages::by_folder_uid(conn, 1, 3)?.unwrap().subject,
                "First"
            );
            assert_eq!(
                repo::messages::by_folder_uid(conn, 1, 7)?.unwrap().subject,
                "Second"
            );
            assert_ne!(
                repo::messages::by_folder_uid(conn, archive.id, 3)?
                    .unwrap()
                    .id,
                repo::messages::by_folder_uid(conn, 1, 3)?.unwrap().id
            );
            assert_eq!(
                repo::messages::message_id_candidates(conn, 1, "same@test.dev")?.len(),
                3
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn inbox_reset_rebuilds_its_copy_even_when_archive_has_the_same_message() {
    let (_dir, ctx, cfg, inbox) = fixture().await;
    let archive = ctx
        .db
        .write(|conn| {
            let fid = repo::folders::upsert(conn, 1, "Archive", None, Some("archive"))?;
            Ok(repo::folders::get(conn, fid)?.unwrap())
        })
        .await
        .unwrap();
    store_headers(&ctx, &cfg, &inbox, vec![header(3, "Shared")], None)
        .await
        .unwrap();
    store_headers(&ctx, &cfg, &archive, vec![header(4, "Shared")], None)
        .await
        .unwrap();
    let (fresh, original) = ctx
        .db
        .write(|conn| {
            let original = repo::messages::by_folder_uid(conn, 1, 3)?.unwrap().id;
            repo::folders::reset_uid_mappings(conn, 1)?;
            repo::folders::set_uid_state(conn, 1, Some(6), Some(9), None)?;
            Ok((repo::folders::get(conn, 1)?.unwrap(), original))
        })
        .await
        .unwrap();
    store_headers(&ctx, &cfg, &fresh, vec![header(8, "Shared")], None)
        .await
        .unwrap();
    ctx.db
        .write(move |conn| {
            let tx = conn.transaction()?;
            repo::folders::set_last_seen_uid(&tx, 1, 8)?;
            repo::folders::set_backfill(&tx, 1, Some(1), true)?;
            let local = repo::messages::uids_in_folder(&tx, 1)?;
            retire_reset_rows(&tx, 1, &[8], &local, false)?;
            tx.commit()?;
            assert!(repo::messages::get_row(conn, original)?.is_none());
            assert_ne!(
                repo::messages::by_folder_uid(conn, archive.id, 4)?
                    .unwrap()
                    .id,
                original
            );
            assert_eq!(
                repo::messages::message_id_candidates(conn, 1, "same@test.dev")?.len(),
                2
            );
            assert_eq!(
                conn.query_row("SELECT COUNT(*) FROM reset_message_rows", [], |r| r
                    .get::<_, i64>(0))?,
                0
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn same_uid_and_headers_after_reset_fetch_a_new_body_and_attachment() {
    let (_dir, ctx, config, old_folder) = fixture().await;
    let envelope = "From: writer@test.dev\r\nTo: reader@test.dev\r\nCc: copy@test.dev\r\nMessage-ID: <same@test.dev>\r\nSubject: Shared\r\nDate: Mon, 1 Jan 2024 00:00:00 +0000\r\nContent-Type: multipart/mixed; boundary=m\r\n";
    let payload = |text: &str| {
        format!("{envelope}\r\n--m\r\nContent-Type: text/plain\r\n\r\n{text}\r\n--m\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=bytes.bin\r\n\r\n{text}\r\n--m--\r\n").into_bytes()
    };
    let before = payload("ALPHA");
    let after = payload("BRAVO");
    assert_eq!(before.len(), after.len());
    let fetched = || {
        let mut h = header(7, "Shared");
        h.header_bytes = format!("{envelope}\r\n").into_bytes();
        h.size = Some(before.len() as u32);
        h.has_attachments = true;
        h
    };
    store_headers(&ctx, &config, &old_folder, vec![fetched()], None)
        .await
        .unwrap();
    let first = ctx
        .db
        .read(|c| Ok(repo::messages::by_folder_uid(c, 1, 7)?.unwrap().id))
        .await
        .unwrap();
    persist_body(
        &ctx,
        &config,
        first,
        7,
        &before,
        SelectivePersistGuard::Background((&old_folder).into()),
    )
    .await
    .unwrap();
    let fresh = ctx
        .db
        .write(move |c| {
            let original = repo::messages::detail(c, first)?;
            assert_eq!(original.text_body.unwrap().trim(), "ALPHA");
            assert_eq!(original.attachments.len(), 1);
            c.execute(
                "UPDATE attachments SET file_path='previous-attachment' WHERE message_id=?1",
                [first],
            )?;
            c.execute(
                "UPDATE messages SET reply_to_json='[{\"email\":\"old@test.dev\"}]' WHERE id=?1",
                [first],
            )?;
            let tx = c.transaction()?;
            repo::folders::reset_uid_mappings(&tx, 1)?;
            repo::folders::set_uid_state(&tx, 1, Some(6), Some(8), None)?;
            let f = repo::folders::get(&tx, 1)?.unwrap();
            tx.commit()?;
            Ok(f)
        })
        .await
        .unwrap();
    store_headers(&ctx, &config, &fresh, vec![fetched()], None)
        .await
        .unwrap();
    let replacement = ctx
        .db
        .write(move |c| {
            let tx = c.transaction()?;
            repo::folders::set_last_seen_uid(&tx, 1, 7)?;
            repo::folders::set_backfill(&tx, 1, Some(1), true)?;
            let local = repo::messages::uids_in_folder(&tx, 1)?;
            retire_reset_rows(&tx, 1, &[7], &local, false)?;
            let row = repo::messages::by_folder_uid(&tx, 1, 7)?.unwrap();
            assert_ne!(row.id, first);
            let m = repo::messages::detail(&tx, row.id)?;
            assert_eq!(m.body_state, "none");
            assert!(m.text_body.is_none() && row.raw_path.is_none() && m.attachments.is_empty());
            assert!(m.reply_to.unwrap().is_empty());
            let old_search_terms: i64 = tx.query_row(
                "SELECT COUNT(*) FROM messages_fts WHERE messages_fts MATCH 'alpha'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(old_search_terms, 0);
            tx.commit()?;
            Ok(row.id)
        })
        .await
        .unwrap();
    persist_body(
        &ctx,
        &config,
        replacement,
        7,
        &after,
        SelectivePersistGuard::Background((&fresh).into()),
    )
    .await
    .unwrap();
    ctx.db.read(move |c| {
        let m=repo::messages::detail(c,replacement)?;
        assert_eq!(m.text_body.unwrap().trim(),"BRAVO");
        assert_eq!(m.attachments.len(),1);
        let (path,part):(String,String)=c.query_row(
            "SELECT m.raw_path,a.part_id FROM messages m JOIN attachments a ON a.message_id=m.id WHERE m.id=?1 AND a.file_path IS NULL",
            [replacement],|r|Ok((r.get(0)?,r.get(1)?)))?;
        let raw=std::fs::read(path)?;
        assert_eq!(raw,after);
        assert_eq!(crate::mime::extract_attachment(&raw,&part)?.0,b"BRAVO");
        Ok(())
    }).await.unwrap();
}

#[tokio::test]
async fn reset_rejects_a_reused_message_id_with_different_headers() {
    let (_dir, ctx, cfg, old) = fixture().await;
    store_headers(&ctx, &cfg, &old, vec![header(2, "First")], None)
        .await
        .unwrap();
    let (fresh, original) = ctx
        .db
        .write(|conn| {
            let original = repo::messages::by_folder_uid(conn, 1, 2)?.unwrap().id;
            repo::folders::reset_uid_mappings(conn, 1)?;
            repo::folders::set_uid_state(conn, 1, Some(6), Some(10), None)?;
            Ok((repo::folders::get(conn, 1)?.unwrap(), original))
        })
        .await
        .unwrap();
    store_headers(&ctx, &cfg, &fresh, vec![header(2, "Other")], None)
        .await
        .unwrap();
    ctx.db
        .read(move |conn| {
            let row = repo::messages::by_folder_uid(conn, 1, 2)?.unwrap();
            assert_ne!(row.id, original);
            assert_eq!(row.subject, "Other");
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn ambiguous_reset_rows_retire_only_after_every_remote_copy_is_stored() {
    let (_dir, ctx, cfg, old) = fixture().await;
    store_headers(
        &ctx,
        &cfg,
        &old,
        vec![header(1, "First"), header(2, "Second")],
        None,
    )
    .await
    .unwrap();
    let (fresh, protected, parent) = ctx
        .db
        .write(|conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "INSERT INTO messages(account_id,folder_id,uid,is_draft,date) VALUES(1,1,NULL,1,1)",
                [],
            )?;
            let draft = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO messages(account_id,folder_id,uid,date) VALUES(1,1,3,1)",
                [],
            )?;
            let queued = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO messages(account_id,folder_id,uid,date,message_id)
                        VALUES(1,1,4,1,'reply-parent@test')",
                [],
            )?;
            let parent = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO drafts_meta(message_id,in_reply_to_message_id,mode)
                        VALUES(?1,?2,'reply')",
                params![draft, parent],
            )?;
            repo::actions::enqueue(
                &tx,
                1,
                "star",
                Some(queued),
                None,
                &serde_json::json!({}),
                None,
            )?;
            repo::folders::reset_uid_mappings(&tx, 1)?;
            repo::folders::set_uid_state(&tx, 1, Some(6), Some(10), None)?;
            repo::folders::set_last_seen_uid(&tx, 1, 9)?;
            let folder = repo::folders::get(&tx, 1)?.unwrap();
            tx.commit()?;
            Ok((folder, [draft, queued], parent))
        })
        .await
        .unwrap();
    store_headers(&ctx, &cfg, &fresh, vec![header(7, "Second")], None)
        .await
        .unwrap();
    ctx.db
        .write(|conn| {
            let tx = conn.transaction()?;
            repo::folders::set_backfill(&tx, 1, Some(1), true)?;
            let local = repo::messages::uids_in_folder(&tx, 1)?;
            assert!(retire_reset_rows(&tx, 1, &[7, 9], &local, false)?.is_empty());
            assert_eq!(
                repo::messages::message_id_candidates(&tx, 1, "same@test.dev")?.len(),
                3
            );
            tx.commit()?;
            Ok(())
        })
        .await
        .unwrap();
    store_headers(&ctx, &cfg, &fresh, vec![header(9, "First")], None)
        .await
        .unwrap();
    ctx.db
        .write(move |conn| {
            let tx = conn.transaction()?;
            let local = repo::messages::uids_in_folder(&tx, 1)?;
            repo::sync_failures::record_header(&tx, 1, 5, None, "incomplete")?;
            assert!(retire_reset_rows(&tx, 1, &[7, 9], &local, false)?.is_empty());
            repo::sync_failures::clear_header(&tx, 1, 5)?;
            assert_eq!(retire_reset_rows(&tx, 1, &[7, 9], &local, false)?.len(), 2);
            assert!(retire_reset_rows(&tx, 1, &[7, 9], &local, false)?.is_empty());
            assert_eq!(
                repo::messages::get_row(&tx, parent)?
                    .unwrap()
                    .message_id
                    .as_deref(),
                Some("reply-parent@test")
            );
            assert!(!tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM visible_messages WHERE id=?1)",
                [parent],
                |r| r.get::<_, bool>(0)
            )?);
            assert_eq!(
                repo::messages::message_id_candidates(&tx, 1, "same@test.dev")?.len(),
                2
            );
            assert_eq!(
                repo::messages::by_folder_uid(&tx, 1, 7)?.unwrap().subject,
                "Second"
            );
            assert_eq!(
                repo::messages::by_folder_uid(&tx, 1, 9)?.unwrap().subject,
                "First"
            );
            for id in protected {
                assert!(repo::messages::get_row(&tx, id)?.is_some());
            }
            Ok(())
        })
        .await
        .unwrap();
}

#[test]
fn upgraded_inbox_duplicate_retains_reply_source_and_uncertain_cached_bytes() {
    let metadata = [
        (Some(100), Some(1000)),
        (None, Some(1000)),
        (Some(100), None),
        (None, None),
    ];
    for (old_metadata, live_metadata) in metadata
        .iter()
        .flat_map(|old| metadata.iter().map(move |live| (old, live)))
    {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        crate::db::migrations::run_through(&mut conn, 52);
        testutil::seed_account(&conn);
        let archive = repo::folders::upsert(&conn, 1, "Archive", None, Some("archive")).unwrap();
        let mut ids = vec![];
        for (folder, uid) in [(1, None), (1, Some(7)), (archive, Some(4))] {
            let (_, id) = testutil::seed_message(&conn, "writer@test", "Original", false);
            conn.execute(
                "UPDATE messages SET uid=?2,folder_id=?3,message_id='same@test',
                internal_date=1000,size=100 WHERE id=?1",
                params![id, uid, folder],
            )
            .unwrap();
            ids.push(id);
        }
        let old = ids[0];
        for (id, (size, internal_date)) in [(old, old_metadata), (ids[1], live_metadata)] {
            conn.execute(
                "UPDATE messages SET size=?2,internal_date=?3 WHERE id=?1",
                params![id, size, internal_date],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO message_bodies(message_id,text_body) VALUES(?1,'old original bytes')",
            [old],
        )
        .unwrap();
        let (_, reply) = testutil::seed_message(&conn, "me@test", "My reply", false);
        conn.execute(
            "UPDATE messages SET uid=NULL,folder_id=NULL,is_outgoing=1,is_draft=1 WHERE id=?1",
            [reply],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO drafts_meta(message_id,in_reply_to_message_id,mode) VALUES(?1,?2,'reply')",
            [reply, old],
        )
        .unwrap();
        // This UID-less message shares only an ID with the server. Its own
        // original copy cannot be accounted for, so it must remain visible.
        let (_, other) = testutil::seed_message(&conn, "unrelated@test", "Different mail", false);
        conn.execute(
            "UPDATE messages SET uid=NULL,message_id='same@test' WHERE id=?1",
            [other],
        )
        .unwrap();
        crate::db::migrations::run(&mut conn).unwrap();
        repo::folders::set_uid_state(&conn, 1, Some(9), Some(10), None).unwrap();
        repo::folders::set_last_seen_uid(&conn, 1, 9).unwrap();
        repo::folders::set_backfill(&conn, 1, Some(1), true).unwrap();

        let tx = conn.transaction().unwrap();
        let count = |folder| {
            tx.query_row(
                "SELECT count(*) FROM visible_messages WHERE folder_id=?1 AND subject='Original'",
                [folder],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
        };
        assert_eq!(count(1), 2);
        let local = repo::messages::uids_in_folder(&tx, 1).unwrap();
        // The only matching UID in the cache isn't in this server listing.
        assert!(
            retire_reset_rows(&tx, 1, &[], &local, false)
                .unwrap()
                .is_empty()
        );
        assert_eq!(count(1), 2);
        assert_eq!(
            retire_reset_rows(&tx, 1, &[7], &local, false)
                .unwrap()
                .len(),
            1
        );
        assert!(
            retire_reset_rows(&tx, 1, &[7], &local, false)
                .unwrap()
                .is_empty()
        );
        assert_eq!((count(1), count(archive)), (1, 1));
        assert!(
            tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM visible_messages WHERE id=?1)",
                [other],
                |r| r.get::<_, bool>(0)
            )
            .unwrap()
        );
        let (resolved, body): (String, String) = tx.query_row(
            "SELECT m.message_id,b.text_body FROM drafts_meta d JOIN messages m ON m.id=d.in_reply_to_message_id
             JOIN message_bodies b ON b.message_id=m.id WHERE d.message_id=?1", [reply], |r| Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!(
            (resolved.as_str(), body.as_str()),
            ("same@test", "old original bytes")
        );
        assert!(
            repo::messages::message_id_candidates(&tx, 1, "same@test")
                .unwrap()
                .iter()
                .all(|row| row.id != old)
        );
    }
}

#[tokio::test]
async fn old_sent_snapshot_remains_private_when_an_indistinguishable_header_returns() {
    for (provider, filed, keep_send_history, reset_while_old) in [
        (Provider::Imap, true, true, true),
        (Provider::Imap, true, false, false),
        (Provider::Gmail, true, true, true),
        (Provider::Gmail, false, true, true),
    ] {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::for_tests(root.path());
        let staged = root.path().join("original.bin");
        std::fs::write(&staged, b"ALPHA").unwrap();
        let field_block = "From: me@test.dev\r\nTo: reader@test.dev\r\nCc: copy@test.dev\r\nMessage-ID: <same@test.dev>\r\nSubject: Original\r\nDate: Mon, 1 Jan 2024 00:00:00 +0000\r\nContent-Type: multipart/mixed; boundary=m\r\n";
        let bytes = |text: &str| {
            format!("{field_block}\r\n--m\r\nContent-Type: text/plain\r\n\r\n{text}\r\n--m\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=part.bin\r\n\r\n{text}\r\n--m--\r\n").into_bytes()
        };
        let private_mime = bytes("ALPHA");
        let other_mime = bytes("BRAVO");
        assert_eq!(private_mime.len(), other_mime.len());
        let len = private_mime.len() as u32;
        let id = {
            let mut c = rusqlite::Connection::open(paths.db_file()).unwrap();
            crate::db::migrations::run_through(&mut c, 52);
            testutil::seed_account(&c);
            c.execute(
                "UPDATE accounts SET provider=?1 WHERE id=1",
                [provider.as_str()],
            )
            .unwrap();
            let fid = repo::folders::upsert(&c, 1, "Sent", None, Some("sent")).unwrap();
            c.execute(
                "UPDATE folders SET role_source='special_use' WHERE id=?1",
                [fid],
            )
            .unwrap();
            let (thread, id) = testutil::seed_message(&c, "me@test.dev", "Original", false);
            let local_reply =
                serde_json::json!([{"email":"owner@test.dev","name":null}]).to_string();
            c.execute(
                "UPDATE messages SET folder_id=?2,uid=?3,message_id='same@test.dev',size=?4,
                 internal_date=1000,body_state='cached',gm_msgid=?5,is_outgoing=1,
                 to_json='[{\"name\":null,\"email\":\"reader@test.dev\"}]',
                 cc_json='[{\"name\":null,\"email\":\"copy@test.dev\"}]',
                 bcc_json='[{\"name\":null,\"email\":\"private@test.dev\"}]',reply_to_json=?6 WHERE id=?1",
                params![id,filed.then_some(fid),filed.then_some(7),len,(provider==Provider::Gmail).then_some("12345"),local_reply],
            ).unwrap();
            c.execute(
                "INSERT INTO message_bodies(message_id,text_body) VALUES(?1,'ALPHA')",
                [id],
            )
            .unwrap();
            if keep_send_history {
                c.execute("INSERT INTO draft_attachments(draft_id,file_path,filename) VALUES(?1,?2,'part.bin')",
                      params![id, staged.to_str().unwrap()]).unwrap();
            }
            repo::search::index_message(&c, id).unwrap();
            if keep_send_history {
                c.execute("INSERT INTO pending_actions(account_id,message_id,thread_id,kind,payload,state,created_at,finished_at)
                     VALUES(1,?1,?2,'send','{}','done',1,2)", params![id,thread]).unwrap();
            }
            // Version 52 left no record of which UIDs a mailbox reset detached.
            if reset_while_old {
                c.execute("UPDATE messages SET uid=NULL WHERE folder_id=?1", [fid])
                    .unwrap();
            }
            repo::folders::set_uid_state(&c, fid, Some(6), Some(8), None).unwrap();
            id
        };
        let db = Db::open(&paths.db_file()).unwrap();
        let ctx = SyncCtx {
            db,
            bus: EventBus::new(),
            paths: Arc::new(paths),
            tokens: TokenProvider::new(),
            send_fence: None,
            last_checked: None,
        };
        let (config, folder) = ctx
            .db
            .write(move |c| {
                let folder = repo::folders::by_role(c, 1, roles::SENT)?.unwrap();
                if !reset_while_old {
                    assert!(!repo::messages::remote_mutation_blocked(c, id)?);
                    let tx = c.transaction()?;
                    repo::folders::reset_uid_mappings(&tx, folder.id)?;
                    repo::folders::set_uid_state(&tx, folder.id, Some(9), Some(8), None)?;
                    tx.commit()?;
                }
                Ok((
                    repo::accounts::get_config(c, 1)?.unwrap(),
                    repo::folders::get(c, folder.id)?.unwrap(),
                ))
            })
            .await
            .unwrap();
        let mut header = header(7, "Original");
        header.header_bytes = format!("{field_block}\r\n").into_bytes();
        header.gm_msgid = (provider == Provider::Gmail).then(|| "12345".to_string());
        header.size = Some(len);
        header.has_attachments = true;
        store_headers(&ctx, &config, &folder, vec![header], None)
            .await
            .unwrap();
        let fid = folder.id;
        let remote=ctx.db.write(move |c|{
            let tx=c.transaction()?;
            let remote=repo::messages::by_folder_uid(&tx,fid,7)?.unwrap();
            assert_ne!(remote.id,id);
            assert_eq!(repo::messages::get_row(&tx,id)?.unwrap().uid,None);
            assert!(repo::messages::remote_mutation_blocked(&tx,id)?);
            repo::folders::set_last_seen_uid(&tx,fid,7)?;
            repo::folders::set_backfill(&tx,fid,Some(1),true)?;
            let local=repo::messages::uids_in_folder(&tx,fid)?;
            retire_reset_rows(&tx,fid,&[7],&local,provider==Provider::Gmail)?;
            let old=repo::messages::detail(&tx,id)?;
            let new=repo::messages::detail(&tx,remote.id)?;
            assert_eq!(old.text_body.as_deref(),Some("ALPHA"));
            assert_eq!(old.reply_to.unwrap()[0].email,"owner@test.dev");
            assert_eq!(old.attachments.len(), usize::from(keep_send_history));
            assert!(new.text_body.is_none() && new.reply_to.unwrap().is_empty() && new.attachments.is_empty());
            let bcc:String=tx.query_row("SELECT bcc_json FROM messages WHERE id=?1",[remote.id],|r|r.get(0))?;
            assert_eq!(bcc,"[]");
            if keep_send_history {
                let private_file: String = tx.query_row(
                    "SELECT d.file_path FROM attachments a JOIN draft_attachments d ON a.staged_id=d.id WHERE a.message_id=?1",
                    [id], |r| r.get(0),
                )?;
                assert_eq!(std::fs::read(private_file)?, b"ALPHA");
            }
            tx.commit()?;
            Ok(remote.id)
        }).await.unwrap();
        persist_body(
            &ctx,
            &config,
            remote,
            7,
            &other_mime,
            SelectivePersistGuard::Background((&folder).into()),
        )
        .await
        .unwrap();
        ctx.db.read(move |c|{
            for (word,expected) in [("alpha",id),("bravo",remote)] {
                let query=crate::search::parse(&format!("in:sent {word}"));
                assert_eq!(repo::search::message_hits(c,&query,&[],10)?,[expected]);
            }
            let (raw,part):(String,String)=c.query_row("SELECT m.raw_path,a.part_id FROM messages m JOIN attachments a ON a.message_id=m.id WHERE m.id=?1",[remote],|r|Ok((r.get(0)?,r.get(1)?)))?;
            assert_eq!(crate::mime::extract_attachment(&std::fs::read(raw)?,&part)?.0,b"BRAVO");
            Ok(())
        }).await.unwrap();
    }
}
#[tokio::test]
async fn private_filing_can_defer_but_cannot_hide_an_unproven_sent_header() {
    let (_dir, ctx, cfg, _) = fixture().await;
    let sent = ctx
        .db
        .write(|c| {
            let f = repo::folders::upsert(c, 1, "Sent", None, Some("sent"))?;
            repo::folders::set_uid_state(c, f, Some(5), Some(8), None)?;
            let (thread, id) = testutil::seed_message(c, "me@test.dev", "Sent", false);
            c.execute(
                "UPDATE messages SET folder_id=?2,uid=NULL,is_outgoing=1 WHERE id=?1",
                params![id, f],
            )?;
            let _ = repo::actions::enqueue(
                c,
                1,
                "file_sent",
                Some(id),
                Some(thread),
                &serde_json::json!({"messageId":"<same@test.dev>"}),
                None,
            )?;
            Ok(repo::folders::get(c, f)?.unwrap())
        })
        .await
        .unwrap();
    store_headers(&ctx, &cfg, &sent, vec![header(7, "Server copy")], None)
        .await
        .unwrap();
    let fid = sent.id;
    ctx.db
        .read(move |c| {
            assert!(repo::messages::by_folder_uid(c, fid, 7)?.is_none());
            assert_eq!(
                repo::sync_failures::due_headers(c, 1, i64::MAX, 10)?[0].uid,
                Some(7)
            );
            Ok(())
        })
        .await
        .unwrap();
    store_headers(&ctx, &cfg, &sent, vec![header(7, "Server copy")], None)
        .await
        .unwrap();
    ctx.db
        .read(move |c| {
            assert_eq!(
                repo::messages::by_folder_uid(c, fid, 7)?.unwrap().subject,
                "Server copy"
            );
            assert!(repo::sync_failures::due_headers(c, 1, i64::MAX, 10)?.is_empty());
            Ok(())
        })
        .await
        .unwrap();
}

#[test]
fn partial_fetch_retains_only_requested_complete_headers_and_reports_omissions() {
    let mut no_header = header(7, "partial");
    no_header.header_bytes.clear();
    let mut batch = HeaderFetch {
        headers: vec![
            header(3, "ok"),
            header(9, "unsolicited"),
            no_header,
            header(3, "duplicate"),
        ],
        unreadable: vec![],
    };
    batch.check_completeness(&[3, 7, 12]);
    assert_eq!(batch.headers.iter().map(|h| h.uid).collect::<Vec<_>>(), [3]);
    assert_eq!(batch.unreadable, [7, 12]);
}

#[test]
fn flag_sweep_reaches_sparse_older_uids_and_resets_with_the_mailbox() {
    let conn = testutil::conn();
    testutil::seed_account(&conn);
    for uid in (1..=2001).map(|n| n * 1000) {
        conn.execute(
            "INSERT INTO messages(account_id,folder_id,uid,date) VALUES(1,1,?1,1000)",
            [uid],
        )
        .unwrap();
    }
    let (newest, cursor) = flag_page(&conn, 1).unwrap();
    assert_eq!(newest.len(), 2000);
    assert!(!newest.contains(&1000));
    conn.execute(
        "UPDATE folders SET flag_cursor=?1 WHERE id=1",
        params![cursor],
    )
    .unwrap();
    let (next, wrap) = flag_page(&conn, 1).unwrap();
    assert_eq!(next.len(), 1001);
    assert_eq!(next.first(), Some(&1000));
    assert_eq!(next.last(), Some(&2_001_000));
    assert_eq!(wrap, 0);
    repo::folders::reset_uid_mappings(&conn, 1).unwrap();
    assert_eq!(
        conn.query_row("SELECT flag_cursor FROM folders WHERE id=1", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn upgrade_rechecks_only_missing_headers_across_completed_windows() {
    let mut conn = testutil::conn();
    testutil::seed_account(&conn);
    conn.execute("UPDATE folders SET header_repair_after=0 WHERE id=1", [])
        .unwrap();
    let remote: Vec<u32> = (1..=208).map(|n| n * 10000).collect();
    let local = [(1, 20000)];
    let tx = conn.transaction().unwrap();
    repair_skipped_headers(&tx, 1, &remote, &local, 20000, 2070000).unwrap();
    let first = repo::sync_failures::due_headers(&tx, 1, i64::MAX, 500).unwrap();
    assert_eq!(first.len(), HEADER_CHUNK);
    repair_skipped_headers(&tx, 1, &remote, &local, 20000, 2070000).unwrap();
    let all = repo::sync_failures::due_headers(&tx, 1, i64::MAX, 500).unwrap();
    assert_eq!(all.len(), 205);
    assert!(
        all.iter()
            .all(|f| f.uid.unwrap() >= 30000 && f.uid.unwrap() <= 2070000 && f.attempts == 1)
    );
    assert_eq!(
        tx.query_row(
            "SELECT header_repair_after FROM folders WHERE id=1",
            [],
            |r| r.get::<_, Option<i64>>(0)
        )
        .unwrap(),
        None
    );
}

#[test]
fn move_source_namespace_and_destination_floor_limit_header_deferral() {
    let mut conn = testutil::conn();
    testutil::seed_account(&conn);
    let (_, id) = testutil::seed_message(&conn, "a@test.dev", "moving", false);
    repo::folders::upsert(&conn, 1, "Archive", None, Some("archive")).unwrap();
    let tx = conn.transaction().unwrap();
    repo::actions::enqueue(&tx,1,"move",Some(id),None,&serde_json::json!({
        "srcFolderId":1,"srcUidValidity":5,"srcUid":7,
        "targetFolderId":2,"movePhase":"dispatched","moveTargetUidValidity":9,"moveTargetUidNext":10
    }),None).unwrap();
    assert!(header_during_move(&tx, Some(id), 1, 1, Some(5), 7, true).unwrap());
    assert!(!header_during_move(&tx, Some(id), 1, 1, Some(6), 7, true).unwrap());
    assert!(!header_during_move(&tx, Some(id), 1, 2, Some(9), 8, true).unwrap());
    assert!(!header_during_move(&tx, Some(id), 1, 2, Some(9), 10, false).unwrap());
    assert!(header_during_move(&tx, Some(id), 1, 2, Some(9), 10, true).unwrap());
    assert_eq!(
        repo::sync_failures::due_headers(&tx, 1, i64::MAX, 10).unwrap()[0].uid,
        Some(10)
    );
    tx.execute("UPDATE messages SET message_id=NULL WHERE id=?1", [id])
        .unwrap();
    tx.execute("UPDATE pending_actions SET payload=json_set(payload,'$.moveCopiedUid',12,'$.moveCopiedUidValidity',9)
                  WHERE message_id=?1", [id]).unwrap();
    assert!(header_during_move(&tx, None, 1, 2, Some(9), 12, false).unwrap());
    assert!(!header_during_move(&tx, None, 1, 2, Some(8), 12, false).unwrap());
}

#[tokio::test]
async fn stable_provider_id_restores_archive_after_a_mailbox_reset() {
    let dir = tempfile::tempdir().unwrap();
    let core = crate::Core::start(Paths::for_tests(dir.path()))
        .await
        .unwrap();
    let ctx = core.sync_ctx();
    let (config, old) = ctx
        .db
        .write(|conn| {
            testutil::seed_account(conn);
            repo::folders::set_uid_state(conn, 1, Some(5), Some(20), None)?;
            repo::folders::upsert(conn, 1, "Archive", None, Some("archive"))?;
            Ok((
                repo::accounts::get_config(conn, 1)?.unwrap(),
                repo::folders::get(conn, 1)?.unwrap(),
            ))
        })
        .await
        .unwrap();
    let stable_header = |uid| {
        let mut h = header(uid, "Same object");
        h.gm_msgid = Some("1234567".into());
        h
    };
    store_headers(&ctx, &config, &old, vec![stable_header(3)], None)
        .await
        .unwrap();
    let (row, fresh) = ctx
        .db
        .write(|conn| {
            let tx = conn.transaction()?;
            let row = repo::messages::by_folder_uid(&tx, 1, 3)?.unwrap();
            repo::folders::reset_uid_mappings(&tx, 1)?;
            repo::folders::set_uid_state(&tx, 1, Some(6), Some(10), None)?;
            let fresh = repo::folders::get(&tx, 1)?.unwrap();
            tx.commit()?;
            Ok((row, fresh))
        })
        .await
        .unwrap();
    let archive = || crate::models::PerformActionArgs {
        kind: crate::models::ActionKind::Archive,
        thread_ids: vec![row.thread_id.unwrap()],
        params: None,
    };
    assert_eq!(
        core.perform_action(archive())
            .await
            .unwrap_err()
            .message_key(),
        Some("move_location_unknown")
    );
    store_headers(&ctx, &config, &fresh, vec![stable_header(8)], None)
        .await
        .unwrap();
    let original_id = row.id;
    ctx.db
        .read(move |conn| {
            assert_eq!(
                repo::messages::by_folder_uid(conn, 1, 8)?.unwrap().id,
                original_id
            );
            assert!(!repo::messages::detached_by_uid_reset(conn, original_id)?);
            Ok(())
        })
        .await
        .unwrap();
    let queued = core.perform_action(archive()).await.unwrap().action_ids;
    assert_eq!(queued.len(), 1);
    ctx.db
        .read(move |conn| {
            let action = repo::actions::get(conn, queued[0])?.unwrap();
            assert_eq!(action.message_id, Some(original_id));
            assert_eq!(action.payload["srcUid"], 8);
            assert_eq!(action.payload["srcUidValidity"], 6);
            Ok(())
        })
        .await
        .unwrap();
}

/// #189: Gmail mail first stored from All Mail (it arrived between a cycle's
/// INBOX pass and its All Mail pass) must still reach the inbox once the
/// INBOX alias is fetched, instead of that copy being dropped as a duplicate.
#[tokio::test]
async fn gmail_inbox_alias_moves_a_message_first_stored_from_all_mail() {
    let (_dir, ctx, _cfg, inbox) = fixture().await;
    let (cfg, all_mail, sent) = ctx
        .db
        .write(|conn| {
            conn.execute(
                "UPDATE accounts SET provider='gmail', auth_kind='oauth2' WHERE id=1",
                [],
            )?;
            let all = repo::folders::upsert(conn, 1, "[Gmail]/All Mail", None, Some("all"))?;
            let sent = repo::folders::upsert(conn, 1, "[Gmail]/Sent Mail", None, Some("sent"))?;
            Ok((
                repo::accounts::get_config(conn, 1)?.unwrap(),
                repo::folders::get(conn, all)?.unwrap(),
                repo::folders::get(conn, sent)?.unwrap(),
            ))
        })
        .await
        .unwrap();
    let gmail = |uid: u32, msgid: &str, gm: &str| FetchedHeader {
        gm_msgid: Some(gm.into()),
        header_bytes: format!(
            "From: shop@test.dev\r\nMessage-ID: <{msgid}@test.dev>\r\nSubject: Your order\r\n\r\n"
        )
        .into_bytes(),
        ..header(uid, "Your order")
    };

    store_headers(&ctx, &cfg, &all_mail, vec![gmail(40, "promo", "111")], None)
        .await
        .unwrap();
    store_headers(&ctx, &cfg, &inbox, vec![gmail(9, "promo", "111")], None)
        .await
        .unwrap();
    // A copy filed in Sent keeps its place: only All Mail and labels yield.
    store_headers(&ctx, &cfg, &sent, vec![gmail(5, "mine", "222")], None)
        .await
        .unwrap();
    store_headers(&ctx, &cfg, &inbox, vec![gmail(10, "mine", "222")], None)
        .await
        .unwrap();

    ctx.db
        .read(move |conn| {
            let promo = repo::messages::message_id_candidates(conn, 1, "promo@test.dev")?;
            assert_eq!(promo.len(), 1, "one row per Gmail message");
            assert_eq!(promo[0].folder_id, Some(inbox.id));
            assert_eq!(promo[0].uid, Some(9));
            let mine = repo::messages::message_id_candidates(conn, 1, "mine@test.dev")?;
            assert_eq!(mine.len(), 1);
            assert_eq!(mine[0].folder_id, Some(sent.id));
            Ok(())
        })
        .await
        .unwrap();
}

/// #228: Gmail files each SMTP submission in Sent itself, so a forward (or
/// reply) sent from Comail came back as a second row next to the local copy.
#[tokio::test]
async fn gmail_sent_copy_binds_to_the_local_send_instead_of_duplicating_it() {
    let (_dir, ctx, _cfg, _inbox) = fixture().await;
    let (cfg, sent, all_mail, local) = ctx
        .db
        .write(|conn| {
            conn.execute(
                "UPDATE accounts SET provider='gmail', auth_kind='oauth2' WHERE id=1",
                [],
            )?;
            let sent = repo::folders::upsert(conn, 1, "[Gmail]/Sent Mail", None, Some("sent"))?;
            let all = repo::folders::upsert(conn, 1, "[Gmail]/All Mail", None, Some("all"))?;
            repo::folders::set_uid_state(conn, sent, Some(5), Some(50), None)?;
            repo::folders::set_uid_state(conn, all, Some(6), Some(50), None)?;
            // The draft as `send_action` leaves it: filed under Sent, no UID yet.
            let (thread, id) =
                testutil::seed_message(conn, "me@test.dev", "Fwd: Your order", false);
            conn.execute(
                "UPDATE messages SET folder_id=?2,uid=NULL,is_outgoing=1,is_read=1,
                 message_id='fwd@test.dev',bcc_json='[{\"email\":\"blind@test.dev\"}]'
                 WHERE id=?1",
                params![id, sent],
            )?;
            let send = repo::actions::enqueue(
                conn,
                1,
                "send",
                Some(id),
                Some(thread),
                &serde_json::json!({ "draftId": id }),
                None,
            )?;
            repo::actions::set_state(conn, send, "done", None)?;
            Ok((
                repo::accounts::get_config(conn, 1)?.unwrap(),
                repo::folders::get(conn, sent)?.unwrap(),
                repo::folders::get(conn, all)?.unwrap(),
                id,
            ))
        })
        .await
        .unwrap();
    let gmail = |uid: u32| FetchedHeader {
        gm_msgid: Some("222".into()),
        header_bytes:
            b"From: me@test.dev\r\nMessage-ID: <fwd@test.dev>\r\nSubject: Fwd: Your order\r\n\r\n"
                .to_vec(),
        ..header(uid, "Fwd: Your order")
    };
    store_headers(&ctx, &cfg, &sent, vec![gmail(5)], None)
        .await
        .unwrap();
    store_headers(&ctx, &cfg, &all_mail, vec![gmail(9)], None)
        .await
        .unwrap();
    let sent_id = sent.id;
    ctx.db
        .read(move |conn| {
            let rows = repo::messages::message_id_candidates(conn, 1, "fwd@test.dev")?;
            assert_eq!(rows.len(), 1, "one row for the sent forward");
            assert_eq!(rows[0].id, local, "the local copy keeps its private data");
            assert_eq!(rows[0].folder_id, Some(sent_id));
            assert_eq!(rows[0].uid, Some(5));
            assert_eq!(rows[0].gm_msgid.as_deref(), Some("222"));
            let bcc: String =
                conn.query_row("SELECT bcc_json FROM messages WHERE id=?1", [local], |r| {
                    r.get(0)
                })?;
            assert!(bcc.contains("blind@test.dev"));
            assert!(repo::sync_failures::due_headers(conn, 1, i64::MAX, 10)?.is_empty());
            Ok(())
        })
        .await
        .unwrap();
}

/// `(subject, missed)` of what sync wants to be announced.
async fn wanted(ctx: &SyncCtx) -> Vec<(String, bool)> {
    ctx.db
        .read(|conn| {
            let mut stmt =
                conn.prepare("SELECT subject, missed FROM notification_outbox ORDER BY subject")?;
            let all = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(all)
        })
        .await
        .unwrap()
}

/// What a server announces to phones begins with these rows too.
#[tokio::test]
async fn only_mail_that_comes_while_connected_or_was_missed_is_news() {
    let (_dir, ctx, cfg, inbox) = fixture().await;
    let mail = |uid: u32, from: &str, seen: bool, age_ms: i64| {
        let mut header = header(uid, "News");
        header.internal_date_ms = Some(now_ms() - age_ms);
        header.flags.seen = seen;
        header.header_bytes =
            format!("From: {from}\r\nMessage-ID: <{uid}@test.dev>\r\nSubject: Mail {uid}\r\n\r\n")
                .into_bytes();
        header
    };
    let other = "bob@test.dev";
    // The first sync, history and repairs have no point from which mail is new.
    let first = vec![mail(3, other, false, 0)];
    store_headers(&ctx, &cfg, &inbox, first, None)
        .await
        .unwrap();
    let live = || {
        vec![
            mail(9, other, false, 0), // came while nobody was connected
            mail(10, other, false, 0),
            mail(11, "me@test.dev", false, 0),
            mail(12, other, true, 0),
            mail(13, other, false, CHIME_RECENT_MS),
        ]
    };
    for _ in 0..2 {
        store_headers(&ctx, &cfg, &inbox, live(), Some(10))
            .await
            .unwrap();
    }
    assert_eq!(wanted(&ctx).await, [("Mail 10".to_owned(), false)]);

    // A server that was stopped for an hour, and mail nobody has seen yet.
    let hour = 60 * 60 * 1000;
    let since = Some(now_ms() - hour);
    let away = || {
        vec![
            mail(20, other, false, 0),
            mail(21, other, true, 0),
            mail(22, "me@test.dev", false, 0),
            mail(23, other, false, 2 * hour),
            mail(9, other, false, 0), // known already
            mail(30, other, false, 0),
        ]
    };
    for _ in 0..2 {
        let (_, fresh) = store_new_headers(&ctx, &cfg, &inbox, away(), Some(30), since)
            .await
            .unwrap();
        assert!(fresh.len() <= 1, "missed mail makes no sound");
    }
    let expected = [("Mail 10", false), ("Mail 20", true), ("Mail 30", false)];
    let expected = expected.map(|(subject, missed)| (subject.to_owned(), missed));
    assert_eq!(wanted(&ctx).await, expected);
}
