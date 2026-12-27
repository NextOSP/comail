use comail_core::Core;
use comail_core::config::Paths;
use comail_core::events::CoreEvent;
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
        planned_send_at: None,
        planned_done: false,
        track_opens: None,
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
        follow_up_at: None,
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

    let mut events = core.bus.subscribe();
    let reopened = core.reopen_draft(draft_id).await.unwrap();
    assert!(
        matches!(events.try_recv().unwrap(), CoreEvent::ActionState {
        action_id: id, kind, state, error: None, message_key: None,
    } if id == action_id && kind == "send" && state == "cancelled")
    );
    assert_eq!(core.save_draft(reopened).await.unwrap(), draft_id);
    let replacement = core.queue_send(queue()).await.unwrap().action_id;
    assert_ne!(replacement, action_id);
    core.db.write(move |conn| {
        let state: String = conn.query_row("SELECT state FROM pending_actions WHERE id = ?1", [action_id], |r| r.get(0))?;
        assert_eq!(state, "cancelled");
        conn.execute("UPDATE pending_actions SET state = 'inflight', send_phase = 'dispatching' WHERE id = ?1", [replacement])?;
        Ok(())
    }).await.unwrap();
    assert!(core.reopen_draft(draft_id).await.is_err());
    assert!(core.delete_draft(draft_id).await.is_err());
    assert!(core.get_draft(draft_id).await.is_ok());

    let other_draft = core.save_draft(draft_args(2)).await.unwrap();
    let scheduled = core
        .queue_send(QueueSendArgs {
            draft_id: other_draft,
            send_at: queue().send_at,
            follow_up_at: None,
        })
        .await
        .unwrap()
        .action_id;
    let mut events = core.bus.subscribe();
    core.delete_draft(other_draft).await.unwrap();
    assert!(
        matches!(events.try_recv().unwrap(), CoreEvent::ActionState {
        action_id, kind, state, error: None, message_key: None,
    } if action_id == scheduled && kind == "send" && state == "cancelled")
    );
    core.db
        .read(move |conn| {
            let state: String = conn.query_row(
                "SELECT state FROM pending_actions WHERE id = ?1",
                [scheduled],
                |r| r.get(0),
            )?;
            assert_eq!(state, "cancelled");
            Ok(())
        })
        .await
        .unwrap();

    core.db.write(|conn| {
        conn.execute_batch(
            "INSERT INTO messages (id, account_id, thread_id, subject, date, is_outgoing)
             VALUES (990, 1, 1, 'sent original', 0, 1);
             INSERT INTO message_bodies (message_id, text_body) VALUES (1, 'received body'), (990, 'sent body');
             INSERT INTO attachments (message_id, part_id, filename)
             VALUES (1, '2', 'received.txt'), (990, '2', 'sent.txt');",
        )?;
        Ok(())
    }).await.unwrap();
    for stale_id in [1, 990, 999] {
        let mut args = draft_args(2);
        args.draft_id = Some(stale_id);
        assert!(core.save_draft(args).await.is_err());
        assert!(
            core.queue_send(QueueSendArgs {
                draft_id: stale_id,
                send_at: queue().send_at,
                follow_up_at: None,
            })
            .await
            .is_err()
        );
    }
    core.db
        .read(|conn| {
            for (id, body, filename) in [
                (1, "received body", "received.txt"),
                (990, "sent body", "sent.txt"),
            ] {
                let stored: (String, String) = conn.query_row(
                    "SELECT b.text_body, a.filename FROM message_bodies b
                 JOIN attachments a ON a.message_id = b.message_id WHERE b.message_id = ?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                assert_eq!(stored, (body.to_owned(), filename.to_owned()));
            }
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn changing_remote_draft_sender_keeps_the_source_identity_in_its_account() {
    for source_message_id in [Some("server-draft@example.invalid"), None] {
        let tmp = tempfile::tempdir().unwrap();
        let core = Core::start(Paths::for_tests(tmp.path())).await.unwrap();
        core.db
            .write(|conn| {
                conn.execute_batch(
                    "INSERT INTO accounts
                       (id,email,provider,auth_kind,username,imap_host,imap_port,smtp_host,smtp_port,created_at)
                       VALUES (1,'first@example.invalid','imap','password','first','localhost',993,'localhost',465,0),
                              (2,'second@example.invalid','imap','password','second','localhost',993,'localhost',465,0);
                     INSERT INTO folders (id,account_id,imap_name,role,uidvalidity)
                       VALUES (1,1,'Drafts','drafts',91), (2,2,'Drafts','drafts',92),
                              (3,1,'Trash','trash',93), (4,2,'Trash','trash',94);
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
        let original = core.save_draft(args).await.unwrap();
        core.db
            .write(move |conn| {
                conn.execute(
                    "UPDATE messages SET uid = 42, message_id = ?2 WHERE id = ?1",
                    rusqlite::params![original, source_message_id],
                )?;
                conn.execute(
                    "INSERT INTO message_refs (message_id, ref_message_id)
                     VALUES (?1, 'original@example.invalid')",
                    [original],
                )?;
                Ok(())
            })
            .await
            .unwrap();

        let mut edited = core.get_draft(original).await.unwrap();
        edited.account_id = 2;
        edited.in_reply_to_message_id = None;
        edited.body_text = "edited draft".into();
        edited.body_html = Some("<p>edited draft</p>".into());
        edited.bcc = vec![comail_core::models::Address {
            name: None,
            email: "blind@example.invalid".into(),
        }];
        let draft_id = core.save_draft(edited.clone()).await.unwrap();
        assert_ne!(draft_id, original);
        let reopened = core.get_draft(draft_id).await.unwrap();
        assert_eq!(reopened.account_id, 2);
        assert_eq!(reopened.in_reply_to_message_id, Some(1));
        assert_eq!(reopened.body_text, edited.body_text);
        assert_eq!(reopened.body_html, edited.body_html);
        assert_eq!(reopened.bcc, edited.bcc);
        assert_eq!(core.save_draft(reopened).await.unwrap(), draft_id);

        let action_id = core
            .queue_send(QueueSendArgs {
                draft_id,
                send_at: Some(now_ms() + 86_400_000),
                follow_up_at: None,
            })
            .await
            .unwrap()
            .action_id;
        core.db
            .read(move |conn| {
                let message = |id| {
                    conn.query_row(
                        "SELECT account_id, folder_id, uid, message_id, from_addr
                         FROM messages WHERE id = ?1",
                        [id],
                        |r| {
                            Ok((
                                r.get::<_, i64>(0)?,
                                r.get::<_, i64>(1)?,
                                r.get::<_, Option<i64>>(2)?,
                                r.get::<_, Option<String>>(3)?,
                                r.get::<_, String>(4)?,
                            ))
                        },
                    )
                };
                let (account, folder, uid, message_id, from) = message(draft_id)?;
                assert_eq!((account, folder, uid, message_id), (2, 2, None, None));
                assert_eq!(from, "second@example.invalid");
                let reference: String = conn.query_row(
                    "SELECT ref_message_id FROM message_refs WHERE message_id = ?1",
                    [draft_id],
                    |r| r.get(0),
                )?;
                assert_eq!(reference, "original@example.invalid");

                let (account, folder, uid, message_id, _) = message(original)?;
                assert_eq!(account, 1);
                assert_eq!(message_id.as_deref(), source_message_id);
                if let Some(source_message_id) = source_message_id {
                    assert_eq!((folder, uid), (3, None));
                    let action_id = conn.query_row(
                        "SELECT id FROM pending_actions WHERE message_id = ?1 AND kind = 'trash'",
                        [original],
                        |r| r.get(0),
                    )?;
                    let trash = comail_core::db::repo::actions::get(conn, action_id)?.unwrap();
                    assert_eq!(trash.account_id, 1);
                    assert_eq!(trash.payload["srcFolderId"], 1);
                    assert_eq!(trash.payload["srcUid"], 42);
                    assert_eq!(trash.payload["srcUidValidity"], 91);
                    assert_eq!(trash.payload["srcMessageId"], source_message_id);
                    assert_eq!(trash.payload["targetFolderId"], 3);
                } else {
                    assert_eq!((folder, uid), (1, Some(42)));
                    assert!(!comail_core::db::repo::actions::has_pending_for_message(
                        conn, original
                    )?);
                }

                let send = comail_core::db::repo::actions::get(conn, action_id)?.unwrap();
                assert_eq!(send.account_id, 2);
                assert_eq!(send.message_id, Some(draft_id));
                Ok(())
            })
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn imported_drafts_require_complete_content_before_editing_or_sending() {
    let tmp = tempfile::tempdir().unwrap();
    let core = Core::start(Paths::for_tests(tmp.path())).await.unwrap();
    core.db
        .write(|conn| {
            conn.execute_batch(
                "INSERT INTO accounts
                   (id,email,provider,auth_kind,username,imap_host,imap_port,smtp_host,smtp_port,created_at)
                   VALUES (1,'first@example.invalid','imap','password','first','localhost',993,'localhost',465,0),
                          (2,'second@example.invalid','imap','password','second','localhost',993,'localhost',465,0);
                 INSERT INTO folders (id,account_id,imap_name,role,uidvalidity)
                   VALUES (1,1,'Drafts','drafts',91), (2,2,'Drafts','drafts',92),
                          (3,1,'Trash','trash',93);
                 INSERT INTO threads (id,account_id,subject_norm) VALUES (1,1,'imported');
                 INSERT INTO messages
                   (id,account_id,thread_id,folder_id,uid,message_id,subject,date,is_draft,body_state)
                   VALUES (10,1,1,1,10,'body@example.invalid','missing body',0,1,'none'),
                          (11,1,1,1,11,'files@example.invalid','original files',0,1,'cached'),
                          (12,1,1,1,12,'bcc@example.invalid','unknown Bcc',0,1,'cached'),
                          (13,1,1,1,13,'plain@example.invalid','complete draft',0,1,'cached'),
                          (14,1,1,1,14,'to@example.invalid','unknown To',0,1,'cached'),
                          (15,1,1,1,15,'cc@example.invalid','unknown Cc',0,1,'cached');
                 INSERT INTO message_bodies (message_id,text_body)
                   VALUES (11,'original body'), (12,'original body'), (13,'original body'),
                          (14,'original body'), (15,'original body');
                 INSERT INTO attachments (message_id,part_id,filename,is_inline)
                   VALUES (11,'2','original.png',1);
                 UPDATE messages SET bcc_json = 'null' WHERE id = 12;
                 UPDATE messages SET to_json = 'null' WHERE id = 14;
                 UPDATE messages SET cc_json = 'null' WHERE id = 15;",
            )?;
            let bcc = vec![comail_core::models::Address {
                name: None,
                email: "blind@example.invalid".into(),
            }];
            conn.execute(
                "UPDATE messages SET bcc_json = ?1 WHERE id = 13",
                [serde_json::to_string(&bcc)?],
            )?;
            Ok(())
        })
        .await
        .unwrap();

    for draft_id in [10, 11, 12, 14, 15] {
        let mut stale = draft_args(2);
        stale.draft_id = Some(draft_id);
        let send = QueueSendArgs {
            draft_id,
            send_at: Some(now_ms() + 86_400_000),
            follow_up_at: None,
        };
        let errors = [
            core.get_draft(draft_id).await.unwrap_err(),
            core.reopen_draft(draft_id).await.unwrap_err(),
            core.save_draft(stale).await.unwrap_err(),
            core.queue_send(send).await.unwrap_err(),
        ];
        for error in errors {
            assert!(error.to_string().contains("Open the original draft"));
        }
    }

    core.db
        .read(|conn| {
            let retained: i64 = conn.query_row(
                "SELECT COUNT(*) FROM messages WHERE id IN (10, 11, 12, 14, 15)
                 AND id = uid AND account_id = 1 AND folder_id = 1",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(retained, 5);
            let body: String = conn.query_row(
                "SELECT text_body FROM message_bodies WHERE message_id = 11",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(body, "original body");
            let filename: String = conn.query_row(
                "SELECT filename FROM attachments WHERE message_id = 11",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(filename, "original.png");
            let (messages, actions): (i64, i64) = conn.query_row(
                "SELECT (SELECT COUNT(*) FROM messages), (SELECT COUNT(*) FROM pending_actions)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!((messages, actions), (6, 0));
            Ok(())
        })
        .await
        .unwrap();

    let mut plain = core.reopen_draft(13).await.unwrap();
    assert_eq!(plain.body_text, "original body");
    assert_eq!(plain.bcc[0].email, "blind@example.invalid");
    plain.account_id = 2;
    let moved = core.save_draft(plain).await.unwrap();
    assert_ne!(moved, 13);
    let reopened = core.get_draft(moved).await.unwrap();
    assert_eq!(reopened.account_id, 2);
    assert_eq!(reopened.body_text, "original body");
    assert_eq!(reopened.bcc[0].email, "blind@example.invalid");
}
