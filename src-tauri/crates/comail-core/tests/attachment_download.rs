use comail_core::Core;
use comail_core::config::Paths;
use comail_core::db::repo;
use comail_core::mime::{MimePlan, PlannedAttachment};

#[tokio::test]
async fn reopen_selective_attachments_without_a_connection() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths::for_tests(tmp.path());
    let core = Core::start(paths.clone()).await.unwrap();
    // Each part had the same wire length. Partial MIME headers left the
    // encoded payload verbatim. Empty headers also left an extra CRLF.
    let bytes = [0, 1, 2, 255];
    let encoded = b"AAEC/w==";
    let mut plan = MimePlan {
        version: 1,
        ..MimePlan::default()
    };
    let mut files = Vec::new();
    for (id, payload) in [
        (1, encoded.as_slice()),
        (2, bytes.as_slice()),
        (3, b"\r\nAAEC/w==".as_slice()),
        (4, b"DU@b@@!!".as_slice()),
    ] {
        let dir = paths.attachments_dir(1).join(id.to_string());
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("item.bin");
        std::fs::write(&file, payload).unwrap();
        files.push(file);
        plan.attachments.push(PlannedAttachment {
            section: id.to_string(),
            filename: Some("item.bin".into()),
            mime_type: "application/octet-stream".into(),
            transfer_encoding: "base64".into(),
            size: encoded.len() as u32,
            is_inline: false,
            content_id: None,
        });
    }

    let original_good = files[1].clone();
    core.db.write(move |conn| {
        conn.execute_batch(
            "INSERT INTO accounts (id,email,provider,auth_kind,username,imap_host,imap_port,smtp_host,smtp_port,created_at)
                VALUES (1,'me@example.test','imap','password','me','example.test',993,'example.test',465,0);
             INSERT INTO threads (id, account_id) VALUES (1, 1);
             INSERT INTO messages (id, account_id, thread_id, date) VALUES (1, 1, 1, 0);"
        )?;
        repo::messages::set_mime_plan(conn, 1, Some(&plan))?;
        let ids = repo::messages::upsert_planned_attachments(conn, 1, &plan.attachments)?;
        for (id, file) in ids.into_iter().zip(files) {
            conn.execute("UPDATE attachments SET file_path = ? WHERE id = ?", rusqlite::params![file.to_str().unwrap(), id])?;
        }
        Ok(())
    }).await.unwrap();

    let repaired = core.get_attachment(1).await.unwrap();
    assert_eq!(std::fs::read(&repaired).unwrap(), bytes);
    assert_eq!(core.get_attachment(1).await.unwrap(), repaired);
    assert_eq!(
        core.get_attachment(2).await.unwrap(),
        original_good.to_str().unwrap()
    );
    let repaired_empty_header = core.get_attachment(3).await.unwrap();
    assert_eq!(std::fs::read(repaired_empty_header).unwrap(), bytes);
    assert!(core.get_attachment(4).await.is_err());
    let exported = tmp.path().join("exported.bin");
    core.save_attachment(1, exported.to_str().unwrap().into())
        .await
        .unwrap();
    assert_eq!(std::fs::read(exported).unwrap(), bytes);
}
