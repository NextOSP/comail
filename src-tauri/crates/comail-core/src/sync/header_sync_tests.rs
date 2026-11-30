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
async fn inbox_reset_relinks_its_original_copy_even_when_archive_has_the_same_message() {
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
        .read(move |conn| {
            assert_eq!(
                repo::messages::by_folder_uid(conn, 1, 8)?.unwrap().id,
                original
            );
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
    let (fresh, protected) = ctx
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
            Ok((folder, [draft, queued]))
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
