use comail_core::{Core, config::Paths};

#[tokio::test]
async fn legacy_reply_headers_recover_from_raw_and_refuse_unknown_addresses_offline() {
    let tmp = tempfile::tempdir().unwrap();
    let raw = tmp.path().join("original.eml");
    std::fs::write(&raw, b"From: Sender <sender@example.test>\r\nReply-To: Team <team@example.test>,\r\n Lead <lead@example.test>\r\nSubject: Status\r\n\r\nbody").unwrap();
    let logo = tmp.path().join("logo.png");
    std::fs::write(&logo, [0, 0, 0]).unwrap();
    let core = Core::start(Paths::for_tests(tmp.path())).await.unwrap();
    let path = raw.to_str().unwrap().to_owned();
    core.db.write(move |conn| {
        conn.execute_batch(
            "INSERT INTO accounts (id,email,provider,auth_kind,username,imap_host,imap_port,smtp_host,smtp_port,created_at)
             VALUES (1,'me@example.invalid','imap','password','me','localhost',993,'localhost',465,0);
             INSERT INTO threads (id,account_id,subject_norm) VALUES (1,1,'original');
             INSERT INTO messages(id,account_id,thread_id,date,subject,body_state) VALUES
             (1,1,1,0,'legacy cached','cached'),(2,1,1,0,'missing', 'none'),
             (3,1,1,0,'no Reply-To','cached'),(4,1,1,0,'html original','cached'),
             (5,1,1,0,'missing image','cached');
             UPDATE messages SET reply_to_json='[]' WHERE id=3;
             INSERT INTO message_bodies (message_id,html_body) VALUES
             (4,'<p>complete content</p><img src=\"CID:logo\">'), (5,'<img src=\"cid:missing\">');"
        )?;
        conn.execute("UPDATE messages SET raw_path=?1 WHERE id=1", [path])?;
        conn.execute("INSERT INTO attachments(message_id,part_id,mime_type,content_id,is_inline,file_path) VALUES(4,'0','image/png','logo',1,?1)", [logo.to_str().unwrap()])?;
        Ok(())
    }).await.unwrap();
    let first = core.prepare_compose_source(1, false).await.unwrap();
    let addresses = first.reply_to.unwrap();
    assert_eq!(
        addresses
            .iter()
            .map(|a| a.email.as_str())
            .collect::<Vec<_>>(),
        ["team@example.test", "lead@example.test"]
    );
    std::fs::remove_file(raw).unwrap();
    assert_eq!(
        core.prepare_compose_source(1, false)
            .await
            .unwrap()
            .reply_to
            .unwrap(),
        addresses
    );
    assert!(core.prepare_compose_source(2, false).await.is_err());
    assert!(core.prepare_compose_source(2, true).await.is_err());
    assert_eq!(
        core.prepare_compose_source(3, false)
            .await
            .unwrap()
            .reply_to,
        Some(vec![])
    );
    assert_eq!(
        core.prepare_compose_source(4, true)
            .await
            .unwrap()
            .html_body
            .as_deref(),
        Some("<p>complete content</p><img src=\"data:image/png;base64,AAAA\">")
    );
    assert!(core.prepare_compose_source(5, true).await.is_err());
}
