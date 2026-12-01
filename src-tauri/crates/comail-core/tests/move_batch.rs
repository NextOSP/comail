//! Account-specific folder mapping is verified before any local move is queued.
use comail_core::{Core, config::Paths, models::*};

#[tokio::test]
async fn mixed_selection_moves_to_matching_folders_or_preserves_the_whole_batch() {
    let data = tempfile::tempdir().unwrap();
    let core = Core::start(Paths::for_tests(data.path())).await.unwrap();
    core.db.write(|c| {
        for id in [1_i64,2] {
            c.execute("INSERT INTO accounts(id,email,provider,auth_kind,username,imap_host,imap_port,smtp_host,smtp_port,created_at)
                VALUES(?1,'user'||?1||'@example.invalid','imap','password','u','127.0.0.1',1,'127.0.0.1',1,0)",[id])?;
            c.execute("INSERT INTO folders(id,account_id,imap_name,role) VALUES(?1,?1,'INBOX','inbox')",[id])?;
            c.execute("INSERT INTO threads(id,account_id,subject_norm,last_message_at) VALUES(?1,?1,'move test',1)",[id])?;
            c.execute("INSERT INTO messages(id,account_id,thread_id,folder_id,uid,subject,date) VALUES(?1,?1,?1,?1,3,'move test',1)",[id])?;
        }
        c.execute_batch("INSERT INTO folders(id,account_id,imap_name,role) VALUES
            (11,1,'Only mine',NULL),(12,1,'Archive','archive'),(13,2,'All Mail','archive');")?;
        Ok(())
    }).await.unwrap();
    let args = |destination, ids| PerformActionArgs {
        kind: ActionKind::Move,
        thread_ids: ids,
        params: Some(ActionParams {
            wake_at: None,
            target_folder_id: Some(destination),
            label_id: None,
        }),
    };
    assert!(core.perform_action(args(11, vec![1, 2])).await.is_err());
    assert!(core.perform_action(args(12, vec![2])).await.is_err());
    core.db
        .read(|c| {
            assert_eq!(
                c.query_row("SELECT COUNT(*) FROM pending_actions", [], |r| r
                    .get::<_, i64>(0))?,
                0
            );
            assert_eq!(
                c.query_row(
                    "SELECT COUNT(*) FROM messages WHERE folder_id=id",
                    [],
                    |r| r.get::<_, i64>(0)
                )?,
                2
            );
            Ok(())
        })
        .await
        .unwrap();
    let result = core.perform_action(args(12, vec![1, 2])).await.unwrap();
    assert_eq!(result.action_ids.len(), 2);
    core.db
        .read(|c| {
            let mappings = c
                .prepare("SELECT folder_id FROM messages ORDER BY id")?
                .query_map([], |r| r.get::<_, i64>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            assert_eq!(mappings, [12, 13]);
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn archive_during_partial_mailbox_reset_moves_only_verified_messages() {
    use comail_core::db::repo;

    let dir = tempfile::tempdir().unwrap();
    let core = Core::start(Paths::for_tests(dir.path())).await.unwrap();
    core.db.write(|conn| {
        let tx = conn.transaction()?;
        tx.execute_batch("
            INSERT INTO accounts(id,email,provider,auth_kind,username,imap_host,imap_port,smtp_host,smtp_port,created_at)
            VALUES(1,'reset@example.invalid','imap','password','test','127.0.0.1',1,'127.0.0.1',1,0);
            INSERT INTO folders(id,account_id,imap_name,role,uidvalidity) VALUES
                (1,1,'INBOX','inbox',10), (2,1,'Archive','archive',7);
            INSERT INTO threads(id,account_id,subject_norm,last_message_at) VALUES
                (1,1,'shared headers',1000),(2,1,'shared headers',1000);
            INSERT INTO messages(id,account_id,folder_id,thread_id,uid,message_id,subject,internal_date,date,size,body_state)
            VALUES(1,1,1,1,7,'shared@example.invalid','Shared headers',1000,1000,500,'cached');
            INSERT INTO message_bodies(message_id,text_body) VALUES(1,'Original cached body');
        ")?;
        repo::folders::reset_uid_mappings(&tx, 1)?;
        repo::folders::set_uid_state(&tx, 1, Some(11), Some(20), None)?;
        // A fresh object can have the same UID and all the same identifying headers.
        tx.execute_batch("
            INSERT INTO messages(id,account_id,folder_id,thread_id,uid,message_id,subject,internal_date,date,size,body_state)
            VALUES(2,1,1,2,7,'shared@example.invalid','Shared headers',1000,1000,500,'cached');
            INSERT INTO message_bodies(message_id,text_body) VALUES(2,'Different server body');
        ")?;
        tx.commit()?;
        Ok(())
    }).await.unwrap();

    let archive = || PerformActionArgs {
        kind: ActionKind::Archive,
        thread_ids: vec![1],
        params: None,
    };
    let rejected = core.perform_action(archive()).await.unwrap_err();
    assert_eq!(rejected.message_key(), Some("move_location_unknown"));
    core.db.write(|conn| {
        let tx = conn.transaction()?;
        let direct = repo::actions::enqueue(&tx, 1, "archive", Some(1), Some(1),
            &serde_json::json!({"srcFolderId":1,"targetFolderId":2}), None);
        assert!(direct.unwrap_err().to_string().contains("no verified server location"));
        assert_eq!(tx.query_row("SELECT count(*) FROM pending_actions", [], |r| r.get::<_,i64>(0))?, 0);
        // A separate, verified sibling in the original thread can still be archived.
        tx.execute("INSERT INTO messages(id,account_id,folder_id,thread_id,uid,message_id,subject,date)
            VALUES(3,1,1,1,13,'sibling@example.invalid','Re: Shared headers',2000)", [])?;
        tx.commit()?;
        Ok(())
    }).await.unwrap();
    let result = core.perform_action(archive()).await.unwrap();
    assert_eq!(result.action_ids.len(), 1);
    let action_id = result.action_ids[0];
    core.db
        .read(move |conn| {
            let queued = repo::actions::get(conn, action_id)?.unwrap();
            assert_eq!(queued.message_id, Some(3));
            assert_eq!(queued.payload["srcUid"], 13);
            let original = repo::messages::get_row(conn, 1)?.unwrap();
            assert_eq!((original.folder_id, original.uid), (Some(1), None));
            assert_eq!(
                repo::messages::detail(conn, 1)?.text_body.as_deref(),
                Some("Original cached body")
            );
            assert_eq!(
                conn.query_row(
                    "SELECT retired FROM reset_message_rows WHERE message_id=1 AND folder_id=1",
                    [],
                    |r| r.get::<_, i64>(0)
                )?,
                0
            );
            let unrelated = repo::messages::by_folder_uid(conn, 1, 7)?.unwrap();
            assert_eq!(unrelated.id, 2);
            assert_eq!(
                repo::messages::detail(conn, unrelated.id)?
                    .text_body
                    .as_deref(),
                Some("Different server body")
            );
            assert_eq!(
                repo::messages::get_row(conn, 3)?.unwrap().folder_id,
                Some(2)
            );
            Ok(())
        })
        .await
        .unwrap();

    // Another reset can arrive after Archive, before the user presses Undo.
    core.db.write(|conn| {
        let tx = conn.transaction()?;
        repo::folders::reset_uid_mappings(&tx, 1)?;
        repo::folders::set_uid_state(&tx, 1, Some(12), Some(16), None)?;
        tx.execute("INSERT INTO messages(id,account_id,folder_id,thread_id,uid,message_id,subject,date)
            VALUES(4,1,1,2,13,'reused@example.invalid','Reused UID',2000)", [])?;
        tx.commit()?;
        Ok(())
    }).await.unwrap();
    assert!(core.undo_last().await.unwrap());
    core.db.read(move |conn| {
        let restored = repo::messages::get_row(conn, 3)?.unwrap();
        assert_eq!((restored.folder_id, restored.uid), (Some(1), None));
        assert_eq!(repo::messages::by_folder_uid(conn, 1, 13)?.unwrap().id, 4);
        assert_eq!(repo::actions::get(conn, action_id)?.unwrap().state, "cancelled");
        let marked: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM reset_message_rows WHERE message_id=3 AND folder_id=1 AND retired=0)",
            [], |row| row.get(0))?;
        assert!(marked);
        Ok(())
    }).await.unwrap();
}
