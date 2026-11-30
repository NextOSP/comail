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
