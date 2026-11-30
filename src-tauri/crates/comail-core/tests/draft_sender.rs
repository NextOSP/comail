use comail_core::Core;
use comail_core::config::Paths;
use comail_core::models::{QueueSendArgs, SaveDraftArgs, now_ms};

fn draft_args(account_id: i64) -> SaveDraftArgs {
    SaveDraftArgs {
        draft_id: None,
        account_id,
        to: vec![],
        cc: vec![],
        bcc: vec![],
        subject: "hello".into(),
        body_text: "body".into(),
        body_html: None,
        mode: "new".into(),
        in_reply_to_message_id: None,
        attachments: vec![],
    }
}

#[tokio::test]
async fn changing_sender_moves_saved_reply_and_queues_under_selected_account() {
    let tmp = tempfile::tempdir().unwrap();
    let core = Core::start(Paths::for_tests(tmp.path())).await.unwrap();
    core.db
        .write(|conn| {
            conn.execute_batch(
                "INSERT INTO accounts
                   (id,email,provider,auth_kind,username,imap_host,imap_port,smtp_host,smtp_port,created_at)
                   VALUES (1,'first@example.invalid','imap','password','first','localhost',993,'localhost',465,0),
                          (2,'second@example.invalid','imap','password','second','localhost',993,'localhost',465,0);
                 INSERT INTO folders (id,account_id,imap_name,role)
                   VALUES (1,1,'Drafts','drafts'), (2,2,'Drafts','drafts');
                 INSERT INTO threads (id,account_id,subject_norm) VALUES (1,1,'hello');
                 INSERT INTO messages (id,account_id,thread_id,folder_id,message_id,date)
                   VALUES (1,1,1,1,'original@example.invalid',0);",
            )?;
            Ok(())
        })
        .await
        .unwrap();

    let mut args = draft_args(1);
    args.mode = "reply".into();
    args.in_reply_to_message_id = Some(1);
    let draft_id = core.save_draft(args).await.unwrap();
    let mut reopened = core.get_draft(draft_id).await.unwrap();
    reopened.account_id = 2;
    assert_eq!(core.save_draft(reopened).await.unwrap(), draft_id);
    let mut reopened = core.get_draft(draft_id).await.unwrap();
    assert_eq!(reopened.account_id, 2);
    assert_eq!(reopened.in_reply_to_message_id, Some(1));
    // The original message is absent from the reopened conversation.
    reopened.in_reply_to_message_id = None;
    assert_eq!(core.save_draft(reopened).await.unwrap(), draft_id);
    assert_eq!(
        core.get_draft(draft_id)
            .await
            .unwrap()
            .in_reply_to_message_id,
        Some(1)
    );

    let queue = || QueueSendArgs {
        draft_id,
        send_at: Some(now_ms() + 86_400_000),
    };
    let action_id = core.queue_send(queue()).await.unwrap().action_id;
    assert_eq!(core.queue_send(queue()).await.unwrap().action_id, action_id);
    let mut queued_draft = core.get_draft(draft_id).await.unwrap();
    queued_draft.account_id = 1;
    assert!(core.save_draft(queued_draft).await.is_err());
    core.db
        .read(move |conn| {
            let (sender, folder_account, thread_account, send_account, old_count) = conn
                .query_row(
                    "SELECT m.from_addr, f.account_id, t.account_id, a.account_id,
                        (SELECT message_count FROM threads WHERE id = 1)
                 FROM messages m JOIN folders f ON f.id = m.folder_id
                 JOIN threads t ON t.id = m.thread_id
                 JOIN pending_actions a ON a.message_id = m.id AND a.thread_id = t.id
                 WHERE m.id = ?1 AND a.id = ?2",
                    [draft_id, action_id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, i64>(2)?,
                            r.get::<_, i64>(3)?,
                            r.get::<_, i64>(4)?,
                        ))
                    },
                )?;
            assert_eq!(sender, "second@example.invalid");
            assert_eq!(
                (folder_account, thread_account, send_account, old_count),
                (2, 2, 2, 1)
            );
            Ok(())
        })
        .await
        .unwrap();

    for stale_id in [1, 999] {
        let mut args = draft_args(2);
        args.draft_id = Some(stale_id);
        assert!(core.save_draft(args).await.is_err());
        assert!(
            core.queue_send(QueueSendArgs {
                draft_id: stale_id,
                send_at: queue().send_at,
            })
            .await
            .is_err()
        );
    }
}
