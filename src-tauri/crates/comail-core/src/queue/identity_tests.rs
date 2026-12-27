use super::*;
use serde_json::json;

fn read_trash_delete(conn: &mut rusqlite::Connection, snapshot: bool) -> (i64, i64, i64) {
    crate::db::testutil::seed_account(conn);
    conn.execute_batch("UPDATE folders SET uidvalidity=9 WHERE id=1;
        INSERT INTO folders(id,account_id,imap_name,role,uidvalidity) VALUES(2,1,'Trash','trash',10);") .unwrap();
    let (thread, message) =
        crate::db::testutil::seed_message(conn, "sender@test.dev", "sequence", false);
    conn.execute("UPDATE messages SET uid=7 WHERE id=?1", [message])
        .unwrap();
    let read = crate::apply_thread_action(conn, thread, ActionKind::MarkRead, None).unwrap()[0].0;
    crate::apply_thread_action(conn, thread, ActionKind::Trash, None).unwrap();
    if !snapshot {
        conn.execute(
            "UPDATE pending_actions SET payload='{}' WHERE id=?1",
            [read],
        )
        .unwrap();
    }
    let delete = repo::actions::enqueue(
        conn,
        1,
        crate::trash::KIND,
        Some(message),
        Some(thread),
        &json!({"trashFolderId":2}),
        None,
    )
    .unwrap();
    (read, message, delete)
}

#[test]
fn read_before_trash_resolves_snapshot_or_legacy_later_move_source() {
    for snapshot in [true, false] {
        let mut conn = crate::db::testutil::conn();
        let (read, message, delete) = read_trash_delete(&mut conn, snapshot);
        let action = repo::actions::get(&conn, read).unwrap().unwrap();
        if snapshot {
            assert_eq!(action.payload["folderId"], 1);
            assert_eq!(action.payload["uid"], 7);
            assert_eq!(action.payload["uidValidity"], 9);
        }
        let row = repo::messages::get_row(&conn, message).unwrap().unwrap();
        assert_eq!(row.folder_id, Some(2));
        assert_eq!(row.uid, None);
        let candidates = remote_candidates(&conn, &action).unwrap();
        assert!(
            candidates
                .iter()
                .any(|(folder, uid, epoch)| folder.id == 1 && *uid == 7 && *epoch == Some(9))
        );
        let due = repo::actions::due(&conn, 1, i64::MAX, 20).unwrap();
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].id, read);
        repo::actions::set_state(&conn, read, "done", None).unwrap();
        let due = repo::actions::due(&conn, 1, i64::MAX, 20).unwrap();
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].kind, "trash");
        repo::actions::set_state(&conn, due[0].id, "done", None).unwrap();
        assert_eq!(
            repo::actions::due(&conn, 1, i64::MAX, 20).unwrap()[0].id,
            delete
        );
    }
}

#[test]
fn snapshots_cover_star_actions() {
    let mut conn = crate::db::testutil::conn();
    crate::db::testutil::seed_account(&conn);
    conn.execute("UPDATE folders SET uidvalidity=9 WHERE id=1", [])
        .unwrap();
    let (thread, message) =
        crate::db::testutil::seed_message(&conn, "sender@test.dev", "snapshots", false);
    conn.execute("UPDATE messages SET uid=7 WHERE id=?1", [message])
        .unwrap();
    for kind in [ActionKind::Star, ActionKind::Unstar] {
        let id = crate::apply_thread_action(&mut conn, thread, kind, None).unwrap()[0].0;
        let action = repo::actions::get(&conn, id).unwrap().unwrap();
        assert_eq!(action.payload["folderId"], 1);
        assert_eq!(action.payload["uid"], 7);
        assert_eq!(action.payload["uidValidity"], 9);
    }
}

struct FlagRemote {
    selected: Vec<String>,
    validity: i64,
    hits: Vec<u32>,
    searches: usize,
}

impl MoveRemote for FlagRemote {
    async fn select_source(&mut self, folder: &str) -> Result<Option<i64>> {
        self.selected.push(folder.into());
        Ok(Some(self.validity))
    }
    async fn uid_exists(&mut self, _: u32) -> Result<bool> {
        Ok(true)
    }
    async fn search_key(&mut self, _: &crate::provider::RemoteKey) -> Result<Vec<u32>> {
        self.searches += 1;
        Ok(self.hits.clone())
    }

    async fn move_plan(&mut self) -> Result<imap::MovePlan> {
        unreachable!()
    }
    async fn target_status(&mut self, _: &str) -> Result<(Option<i64>, Option<i64>)> {
        unreachable!()
    }
    async fn delete_copied_source(&mut self, _: u32) -> Result<()> {
        unreachable!()
    }
    async fn transfer_uid(
        &mut self,
        _: imap::MovePlan,
        _: u32,
        _: &str,
    ) -> Result<Option<imap::CopiedUid>> {
        unreachable!()
    }
}

#[tokio::test]
async fn actual_flag_resolution_unblocks_read_trash_delete_including_legacy_rows() {
    for snapshot in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let paths = crate::config::Paths::for_tests(root.path());
        let db = crate::db::Db::open(&paths.db_file()).unwrap();
        let action = db
            .write(move |conn| {
                let (read, _, _) = read_trash_delete(conn, snapshot);
                assert!(repo::actions::try_claim(conn, read)?);
                Ok(repo::actions::get(conn, read)?.unwrap())
            })
            .await
            .unwrap();
        let ctx = SyncCtx {
            send_fence: None,
            last_checked: None,
            db,
            bus: crate::events::EventBus::new(),
            paths: std::sync::Arc::new(paths),
            tokens: crate::oauth::tokens::TokenProvider::new(),
        };
        let mut remote = FlagRemote {
            selected: vec![],
            validity: 9,
            hits: vec![],
            searches: 0,
        };
        let (folder, uid) = resolve_remote(&ctx, &mut remote, &action)
            .await
            .unwrap()
            .unwrap();
        assert_eq!((folder.id, uid), (1, 7));
        assert_eq!(remote.selected, ["INBOX"]);
        let mut changed_epoch = FlagRemote {
            selected: vec![],
            validity: 11,
            hits: vec![7], // An unrelated delivery now has the reused UID and identical headers.
            searches: 0,
        };
        let result = resolve_remote(&ctx, &mut changed_epoch, &action).await;
        let error = result.unwrap_err();
        assert!(matches!(error.underlying(), CoreError::ActionRejected(_)));
        assert_eq!(error.message_key(), Some("move_location_unknown"));
        assert_eq!(changed_epoch.searches, 0);
        record_outcomes(&ctx, std::slice::from_ref(&action), &Err(error))
            .await
            .unwrap();

        let (read_id, affected) = (action.id, action.message_id.unwrap());
        let next = ctx
            .db
            .write(move |conn| {
                assert_eq!(repo::actions::get(conn, read_id)?.unwrap().state, "failed");
                // The stale read no longer holds up its successors. They still
                // need their own proof. A separately confirmed new message has it.
                conn.execute("UPDATE folders SET uidvalidity=11 WHERE id=1", [])?;
                let (tid, mid) =
                    crate::db::testutil::seed_message(conn, "other@test.dev", "new", false);
                conn.execute("UPDATE messages SET uid=23 WHERE id=?1", [mid])?;
                let flag = crate::apply_thread_action(conn, tid, ActionKind::Star, None)?[0].0;
                let due = repo::actions::due(conn, 1, i64::MAX, 20)?;
                assert!(
                    due.iter()
                        .any(|p| p.kind == "trash" && p.message_id == Some(affected))
                );
                assert!(due.iter().any(|p| p.id == flag));
                Ok(repo::actions::get(conn, flag)?.unwrap())
            })
            .await
            .unwrap();
        let (folder, uid) = resolve_remote(&ctx, &mut changed_epoch, &next)
            .await
            .unwrap()
            .unwrap();
        assert_eq!((folder.id, uid), (1, 23));
        assert_eq!(changed_epoch.searches, 0);
    }
}
