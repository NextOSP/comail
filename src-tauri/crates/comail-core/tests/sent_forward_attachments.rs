//! A Sent message retains its staged files while it waits for IMAP filing and
//! after the server assigns a UID, even if the account is offline.
use comail_core::{
    Core,
    config::Paths,
    db::repo::messages::{self, NewAttachment},
    mime::PlannedAttachment,
    models::{DraftAttachmentIn, SaveDraftArgs},
};
use std::fs;

#[tokio::test]
async fn sent_files_can_be_opened_and_forwarded_offline_before_and_after_filing() {
    let tmp = tempfile::tempdir().unwrap();
    let core = Core::start(Paths::for_tests(&tmp.path().join("data")))
        .await
        .unwrap();
    // Seed after start so there is no account worker or network connection.
    core.db.write(|conn| {
        conn.execute_batch(
            "INSERT INTO accounts (id,email,provider,auth_kind,username,imap_host,imap_port,smtp_host,smtp_port,created_at)
             VALUES (1,'me@example.test','imap','password','me','127.0.0.1',1,'127.0.0.1',1,0);
             INSERT INTO folders(id,account_id,imap_name,role) VALUES (1,1,'Drafts','drafts'), (2,1,'Sent','sent');"
        )?;
        Ok(())
    }).await.unwrap();
    let originals = tmp.path().join("originals");
    fs::create_dir(&originals).unwrap();
    let mut attachments = vec![];
    for bytes in ["first", "second"] {
        let file = originals.join(bytes);
        fs::write(&file, bytes).unwrap();
        attachments.push(DraftAttachmentIn {
            file_path: file.to_str().unwrap().into(),
            filename: "report.txt".into(),
        });
    }
    let args = SaveDraftArgs {
        draft_id: None,
        account_id: 1,
        to: vec![],
        cc: vec![],
        bcc: vec![],
        subject: "reports".into(),
        body_text: "Attached".into(),
        body_html: None,
        mode: "new".into(),
        in_reply_to_message_id: None,
        attachments,
        planned_send_at: None,
        planned_done: false,
        track_opens: None,
    };
    let sent = core.save_draft(args.clone()).await.unwrap();
    fs::remove_dir_all(originals).unwrap();
    core.db.write(move |conn| {
        // Reproduce the persisted SMTP acceptance state, including on upgrade.
        conn.execute("UPDATE messages SET folder_id=NULL,uid=NULL,is_draft=0,is_outgoing=1,is_read=1 WHERE id=?1", [sent])?;
        conn.execute("DELETE FROM drafts_meta WHERE message_id=?1", [sent])?;
        Ok(())
    }).await.unwrap();

    let mut accepted_ids = None;
    for filed in [false, true] {
        if filed {
            core.db
                .write(move |conn| {
                    conn.execute("UPDATE messages SET folder_id=2,uid=17 WHERE id=?1", [sent])?;
                    // Run the same two metadata updates as a selective Sent sync
                    // followed by a full parse of that server copy.
                    let planned = [("2", 5), ("3", 6)].map(|(section, size)| PlannedAttachment {
                        section: section.into(),
                        filename: Some("report.txt".into()),
                        mime_type: "application/octet-stream".into(),
                        size,
                        content_id: None,
                        is_inline: false,
                        transfer_encoding: "base64".into(),
                    });
                    messages::upsert_planned_attachments(conn, sent, &planned)?;
                    let parsed = [("1", 5), ("2", 6)].map(|(part, size)| NewAttachment {
                        message_id: sent,
                        part_id: Some(part),
                        filename: Some("report.txt"),
                        mime_type: Some("application/octet-stream"),
                        size: Some(size),
                        content_id: None,
                        is_inline: false,
                    });
                    messages::replace_attachments(conn, sent, &parsed)?;
                    Ok(())
                })
                .await
                .unwrap();
        }
        let source = core.prepare_compose_source(sent, true).await.unwrap();
        assert_eq!(source.attachments.len(), 2, "filed={filed}");
        let thread = core.get_thread(source.thread_id).await.unwrap();
        let message = thread.messages.iter().find(|m| m.id == sent).unwrap();
        let ids = |atts: &[comail_core::models::AttachmentMeta]| {
            atts.iter()
                .map(|a| a.id)
                .collect::<std::collections::BTreeSet<_>>()
        };
        assert_eq!(ids(&message.attachments), ids(&source.attachments));
        assert_eq!(ids(&message.attachments).len(), 2);
        if let Some(previous) = accepted_ids.replace(ids(&source.attachments)) {
            assert_eq!(previous, ids(&source.attachments));
        }
        let mut forwarded = Vec::new();
        let mut downloaded = Vec::new();
        for attachment in source.attachments {
            assert_eq!(attachment.filename.as_deref(), Some("report.txt"));
            let path = core.get_attachment(attachment.id).await.unwrap();
            let content = fs::read_to_string(&path).unwrap();
            if filed {
                assert_eq!(attachment.size, Some(content.len() as i64));
            }
            downloaded.push(content);
            forwarded.push(DraftAttachmentIn {
                file_path: path,
                filename: attachment.filename.unwrap(),
            });
        }
        downloaded.sort();
        assert_eq!(downloaded, ["first", "second"]);
        let forward = core
            .save_draft(SaveDraftArgs {
                mode: "forward".into(),
                in_reply_to_message_id: Some(sent),
                attachments: forwarded,
                ..args.clone()
            })
            .await
            .unwrap();
        let reopened = core.reopen_draft(forward).await.unwrap();
        assert_eq!(reopened.attachments.len(), 2);
        let mut reopened_bytes: Vec<_> = reopened
            .attachments
            .iter()
            .map(|a| {
                assert_eq!(a.filename, "report.txt");
                fs::read_to_string(&a.file_path).unwrap()
            })
            .collect();
        reopened_bytes.sort();
        assert_eq!(reopened_bytes, downloaded);
    }
}
