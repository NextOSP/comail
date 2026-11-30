use super::*;
use serde_json::{Value, json};

struct Fixture {
    _root: tempfile::TempDir,
    ctx: SyncCtx,
    action: repo::actions::PendingAction,
    message_id: i64,
}

async fn fixture(overrides: Value) -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let paths = crate::config::Paths::for_tests(root.path());
    let db = crate::db::Db::open(&paths.db_file()).unwrap();
    let (action, message_id) = db.write(move |conn| {
        crate::db::testutil::seed_account(conn);
        conn.execute("INSERT INTO folders (id, account_id, imap_name, role, uidvalidity) VALUES (2,1,'Trash','trash',9)", [])?;
        let (thread_id, message_id) = crate::db::testutil::seed_message(conn, "sender@test.dev", "move", false);
        // Sync has already relinked a later optimistic destination. Its UID
        // must never be used in the original source folder or cleared again.
        conn.execute("UPDATE messages SET folder_id = 2, uid = 900, message_id = '<source@test.dev>' WHERE id = ?1", [message_id])?;
        let mut payload = json!({"srcFolderId": 1, "targetFolderId": 2, "srcUid": null,
            "srcUidValidity": null, "srcMessageId": "<source@test.dev>"});
        for (key, value) in overrides.as_object().unwrap() {
            payload[key] = value.clone();
        }
        let id = repo::actions::enqueue(conn, 1, "trash", Some(message_id), Some(thread_id), &payload, None)?;
        assert!(repo::actions::try_claim(conn, id)?);
        Ok((repo::actions::get(conn, id)?.unwrap(), message_id))
    }).await.unwrap();
    Fixture {
        _root: root,
        ctx: SyncCtx {
            db,
            bus: crate::events::EventBus::new(),
            paths: std::sync::Arc::new(paths),
            tokens: crate::oauth::tokens::TokenProvider::new(),
        },
        action,
        message_id,
    }
}

struct FakeRemote {
    validity: Option<i64>,
    exists: bool,
    target_selected: bool,
    matches: Vec<u32>,
    selected: Vec<String>,
    searched: Vec<String>,
    checked: Vec<u32>,
    moved: Vec<(u32, String)>,
    fail_move: bool,
    copy: bool,
    target_next: i64,
    fail_delete: bool,
    deleted: Vec<u32>,
    destination: Option<u32>,
    verified: bool,
    db: crate::db::Db,
    action_id: i64,
}

impl FakeRemote {
    fn new(fixture: &Fixture) -> Self {
        Self {
            validity: Some(9),
            exists: true,
            target_selected: false,
            matches: vec![41],
            selected: vec![],
            searched: vec![],
            checked: vec![],
            moved: vec![],
            fail_move: false,
            copy: false,
            target_next: 50,
            fail_delete: false,
            deleted: Vec::new(),
            destination: Some(501),
            verified: true,
            db: fixture.ctx.db.clone(),
            action_id: fixture.action.id,
        }
    }
}

impl MoveRemote for FakeRemote {
    async fn select_source(&mut self, folder: &str) -> Result<Option<i64>> {
        self.selected.push(folder.to_string());
        self.target_selected = folder == "Trash";
        Ok(self.validity)
    }

    async fn uid_exists(&mut self, uid: u32) -> Result<bool> {
        if self.target_selected {
            return Ok(self.verified && self.destination == Some(uid));
        }
        self.checked.push(uid);
        Ok(self.exists)
    }

    async fn search_key(&mut self, key: &crate::provider::RemoteKey) -> Result<Vec<u32>> {
        self.searched.push(match key {
            crate::provider::RemoteKey::Header { message_id, .. } => format!(
                "<{}>",
                message_id.trim_start_matches('<').trim_end_matches('>')
            ),
            crate::provider::RemoteKey::GmailMsgId(id) => format!("Gmail object {id}"),
            crate::provider::RemoteKey::EmailId(_) => panic!("unsupported key"),
        });
        Ok(self.matches.clone())
    }

    async fn move_plan(&mut self) -> Result<imap::MovePlan> {
        Ok(if self.copy {
            imap::MovePlan::CopyDeleteExpunge
        } else {
            imap::MovePlan::Move
        })
    }
    async fn target_status(&mut self, _: &str) -> Result<(Option<i64>, Option<i64>)> {
        self.target_selected = true;
        Ok((self.validity, Some(self.target_next)))
    }
    async fn delete_copied_source(&mut self, uid: u32) -> Result<()> {
        self.deleted.push(uid);
        if self.fail_delete {
            return Err(CoreError::Imap("lost STORE acknowledgement".into()));
        }
        self.exists = false;
        Ok(())
    }
    async fn transfer_uid(
        &mut self,
        _: imap::MovePlan,
        uid: u32,
        target: &str,
    ) -> Result<Option<imap::CopiedUid>> {
        let action_id = self.action_id;
        let stored = self
            .db
            .read(move |conn| Ok(repo::actions::get(conn, action_id)?.unwrap()))
            .await?;
        assert_eq!(stored.state, "inflight");
        assert_eq!(stored.payload["srcUid"], uid);
        assert_eq!(stored.payload["srcUidValidity"], self.validity.unwrap());
        self.moved.push((uid, target.to_string()));
        if self.fail_move {
            Err(CoreError::Imap("lost UID MOVE acknowledgement".into()))
        } else {
            Ok(self.destination.map(|uid| imap::CopiedUid {
                validity: self.validity.unwrap() as u32,
                uid,
            }))
        }
    }
}

#[tokio::test]
async fn null_uid_chained_move_resolves_and_persists_before_remote_write() {
    let mut fixture = fixture(json!({})).await;
    let mid = fixture.message_id;
    let original = fixture.action.id;
    fixture.action = fixture.ctx.db.write(move |conn| {
        // The cached row already points to a third folder. Only the first
        // action's receipt identifies the message in the intermediate mailbox.
        conn.execute("INSERT INTO folders(id,account_id,imap_name,uidvalidity) VALUES(3,1,'Later',9)", [])?;
        conn.execute("UPDATE messages SET folder_id=3 WHERE id=?1", [mid])?;
        conn.execute("UPDATE pending_actions SET payload=json_set(payload,'$.srcFolderId',3,'$.targetFolderId',1,'$.moveCopiedUid',41,'$.moveCopiedUidValidity',9) WHERE id=?1", [original])?;
        repo::actions::set_state(conn, original, "done", None)?;
        let id = repo::actions::enqueue(conn, 1, "move", Some(mid), None,
            &json!({"srcFolderId":1,"targetFolderId":2,"srcUid":null,"srcUidValidity":9}), None)?;
        assert!(repo::actions::try_claim(conn, id)?);
        Ok(repo::actions::get(conn, id)?.unwrap())
    }).await.unwrap();
    let mut remote = FakeRemote::new(&fixture);
    remote.matches = vec![42];
    move_action(&fixture.ctx, &mut remote, &fixture.action)
        .await
        .unwrap();
    assert_eq!(remote.selected, ["INBOX", "Trash"]);
    assert!(remote.searched.is_empty());
    assert_eq!(remote.checked, [41]);
    assert_eq!(remote.moved, [(41, "Trash".into())]);
    let message_id = fixture.message_id;
    let row = fixture
        .ctx
        .db
        .read(move |conn| Ok(repo::messages::get_row(conn, message_id)?.unwrap()))
        .await
        .unwrap();
    assert_eq!(row.folder_id, Some(3));
    assert_eq!(row.uid, Some(900));
}

#[tokio::test]
async fn an_older_move_receipt_cannot_skip_the_preceding_move() {
    let fixture = fixture(json!({})).await;
    let mid = fixture.message_id;
    let oldest = fixture.action.id;
    let action = fixture.ctx.db.write(move |conn| {
        conn.execute("UPDATE pending_actions SET payload=json_set(payload,'$.srcFolderId',2,'$.targetFolderId',1,'$.moveCopiedUid',41,'$.moveCopiedUidValidity',9) WHERE id=?1", [oldest])?;
        repo::actions::set_state(conn, oldest, "done", None)?;
        let newer = repo::actions::enqueue(conn, 1, "archive", Some(mid), None,
            &json!({"srcFolderId":1,"targetFolderId":2,"moveCopiedUid":42,"moveCopiedUidValidity":9}), None)?;
        repo::actions::set_state(conn, newer, "done", None)?;
        let id = repo::actions::enqueue(conn, 1, "move", Some(mid), None,
            &json!({"srcFolderId":1,"targetFolderId":2,"srcUidValidity":9}), None)?;
        assert!(repo::actions::try_claim(conn, id)?);
        Ok(repo::actions::get(conn, id)?.unwrap())
    }).await.unwrap();
    let mut remote = FakeRemote::new(&fixture);
    remote.action_id = action.id;
    assert!(matches!(
        move_action(&fixture.ctx, &mut remote, &action).await,
        Err(CoreError::ActionDeferred(_))
    ));
    assert!(remote.checked.is_empty() && remote.moved.is_empty());
}

#[tokio::test]
async fn legacy_null_validity_cannot_borrow_a_uid_from_matching_headers() {
    let fixture = fixture(json!({"srcUid": 7, "srcMessageId": null})).await;
    let mut remote = FakeRemote::new(&fixture);
    assert!(matches!(
        move_action(&fixture.ctx, &mut remote, &fixture.action).await,
        Err(CoreError::ActionDeferred(_))
    ));
    assert!(remote.checked.is_empty());
    assert!(remote.searched.is_empty() && remote.moved.is_empty());
}

#[tokio::test]
async fn captured_uid_requires_matching_epoch_and_remote_existence() {
    let fixture = fixture(json!({"srcUid": 7, "srcUidValidity": 9})).await;
    let mut remote = FakeRemote::new(&fixture);
    move_action(&fixture.ctx, &mut remote, &fixture.action)
        .await
        .unwrap();
    assert_eq!(remote.checked, [7]);
    assert!(remote.searched.is_empty());
    assert_eq!(remote.moved[0].0, 7);
}

#[tokio::test]
async fn missing_captured_uid_cannot_move_a_unique_header_match_in_the_same_epoch() {
    let fixture = fixture(json!({"srcUid": 7, "srcUidValidity": 9})).await;
    let mut remote = FakeRemote::new(&fixture);
    remote.exists = false;
    let outcome = move_action(&fixture.ctx, &mut remote, &fixture.action).await;
    assert_eq!(
        outcome.unwrap_err().message_key(),
        Some("move_location_unknown")
    );
    assert_eq!(remote.checked, [7]);
    assert!(remote.searched.is_empty() && remote.moved.is_empty() && remote.deleted.is_empty());
}

#[tokio::test]
async fn stable_provider_key_can_find_source_after_captured_uid_disappears() {
    let fixture = fixture(json!({"srcUid": 7, "srcUidValidity": 9})).await;
    let mid = fixture.message_id;
    fixture
        .ctx
        .db
        .write(move |conn| {
            conn.execute("UPDATE messages SET gm_msgid='12345678' WHERE id=?1", [mid])?;
            Ok(())
        })
        .await
        .unwrap();
    let mut remote = FakeRemote::new(&fixture);
    remote.exists = false;
    move_action(&fixture.ctx, &mut remote, &fixture.action)
        .await
        .unwrap();
    assert_eq!(remote.checked, [7]);
    assert_eq!(remote.searched, ["Gmail object 12345678"]);
    assert_eq!(remote.moved, [(41, "Trash".into())]);
}

#[tokio::test]
async fn queued_move_older_than_live_source_epoch_cannot_use_identical_headers() {
    let fixture = fixture(json!({"srcUid": 7, "srcUidValidity": 8})).await;
    let mut remote = FakeRemote::new(&fixture);
    let outcome = move_action(&fixture.ctx, &mut remote, &fixture.action).await;
    assert_eq!(
        outcome.unwrap_err().message_key(),
        Some("move_location_unknown")
    );
    assert!(remote.checked.is_empty() && remote.searched.is_empty() && remote.moved.is_empty());
}

#[tokio::test]
async fn pending_mutations_created_before_reset_cannot_reuse_a_live_impostor() {
    let fixture = fixture(json!({"srcUid": 7, "srcUidValidity": 9})).await;
    let mid = fixture.message_id;
    let flag = fixture
        .ctx
        .db
        .write(move |c| {
            let id = repo::actions::enqueue(
                c,
                1,
                "star",
                Some(mid),
                None,
                &json!({"folderId":1,"uid":7,"uidValidity":9}),
                None,
            )?;
            c.execute("UPDATE messages SET folder_id=1,uid=7 WHERE id=?1", [mid])?;
            repo::folders::reset_uid_mappings(c, 1)?;
            assert!(repo::messages::remote_mutation_blocked(c, mid)?);
            Ok(repo::actions::get(c, id)?.unwrap())
        })
        .await
        .unwrap();
    let mut remote = FakeRemote::new(&fixture);
    remote.matches = vec![7];
    assert_eq!(
        move_action(&fixture.ctx, &mut remote, &fixture.action)
            .await
            .unwrap_err()
            .message_key(),
        Some("move_location_unknown")
    );
    assert_eq!(
        resolve_remote(&fixture.ctx, &mut remote, &flag)
            .await
            .unwrap_err()
            .message_key(),
        Some("move_location_unknown")
    );
    assert!(remote.selected.is_empty() && remote.moved.is_empty());
}

#[tokio::test]
async fn uidless_move_without_receipt_does_not_search_headers_or_finish() {
    for matches in [vec![], vec![41], vec![41, 42]] {
        let fixture = fixture(json!({})).await;
        let mut remote = FakeRemote::new(&fixture);
        remote.matches = matches;
        let outcome = move_action(&fixture.ctx, &mut remote, &fixture.action).await;
        assert!(matches!(outcome, Err(CoreError::ActionDeferred(_))));
        assert!(remote.searched.is_empty() && remote.moved.is_empty());
        record_outcomes(
            &fixture.ctx,
            std::slice::from_ref(&fixture.action),
            &outcome,
        )
        .await
        .unwrap();
        let id = fixture.action.id;
        let stored = fixture
            .ctx
            .db
            .read(move |conn| Ok(repo::actions::get(conn, id)?.unwrap()))
            .await
            .unwrap();
        assert_eq!(stored.state, "pending");
        assert_eq!(stored.attempts, 0);
    }
}

#[tokio::test]
async fn invalid_uid_and_validity_values_reject_before_any_remote_command() {
    for key in ["srcUid", "srcUidValidity"] {
        for invalid in [
            json!(-1),
            json!(0),
            json!(4294967296_u64),
            json!(1.5),
            json!("7"),
        ] {
            let mut overrides = json!({});
            overrides[key] = invalid;
            let fixture = fixture(overrides).await;
            let mut remote = FakeRemote::new(&fixture);
            let error = move_action(&fixture.ctx, &mut remote, &fixture.action)
                .await
                .unwrap_err();
            assert!(matches!(error, CoreError::ActionRejected(_)));
            assert!(terminal_failure("trash", 1, &error));
            assert!(remote.selected.is_empty());
            assert!(remote.moved.is_empty());
        }
    }
}

#[tokio::test]
async fn missing_uidvalidity_from_select_cannot_authorize_a_write() {
    for validity in [None, Some(0), Some(-1), Some(4294967296)] {
        let fixture = fixture(json!({"srcUid": 7, "srcUidValidity": 9})).await;
        let mut remote = FakeRemote::new(&fixture);
        remote.validity = validity;
        assert!(matches!(
            move_action(&fixture.ctx, &mut remote, &fixture.action).await,
            Err(CoreError::ActionDeferred(_))
        ));
        assert!(remote.moved.is_empty());
        assert!(remote.checked.is_empty());
    }
}

#[tokio::test]
async fn missing_local_fk_requires_remote_identity_not_silent_success() {
    let mut fixture = fixture(json!({"srcMessageId": null})).await;
    fixture.action.message_id = None;
    let mut remote = FakeRemote::new(&fixture);
    assert!(matches!(
        move_action(&fixture.ctx, &mut remote, &fixture.action).await,
        Err(CoreError::ActionDeferred(_))
    ));
    assert!(remote.moved.is_empty());
    fixture.action.payload["srcMessageId"] = json!("<source@test.dev>");
    assert!(matches!(
        move_action(&fixture.ctx, &mut remote, &fixture.action).await,
        Err(CoreError::ActionDeferred(_))
    ));
    fixture.action.payload["srcUid"] = json!(7);
    fixture.action.payload["srcUidValidity"] = json!(9);
    move_action(&fixture.ctx, &mut remote, &fixture.action)
        .await
        .unwrap();
    assert_eq!(remote.moved[0].0, 7);
}

#[tokio::test]
async fn missing_folder_is_deferred_not_done() {
    let fixture = fixture(json!({"srcFolderId": 999})).await;
    let mut remote = FakeRemote::new(&fixture);
    assert!(matches!(
        move_action(&fixture.ctx, &mut remote, &fixture.action).await,
        Err(CoreError::ActionDeferred(_))
    ));
    assert!(remote.selected.is_empty());
    assert!(remote.moved.is_empty());
}

#[tokio::test]
async fn source_and_target_must_belong_to_action_account() {
    for key in ["srcFolderId", "targetFolderId"] {
        let mut fixture = fixture(json!({})).await;
        fixture.ctx.db.write(|conn| {
            conn.execute("INSERT INTO accounts (id, email, provider, auth_kind, username, imap_host, imap_port, smtp_host, smtp_port, created_at) VALUES (2,'other@test.dev','imap','password','other','h',993,'h',587,0)", [])?;
            conn.execute("INSERT INTO folders (id, account_id, imap_name) VALUES (3,2,'Foreign')", [])?;
            Ok(())
        }).await.unwrap();
        fixture.action.payload[key] = json!(3);
        let mut remote = FakeRemote::new(&fixture);
        assert!(matches!(
            move_action(&fixture.ctx, &mut remote, &fixture.action).await,
            Err(CoreError::ActionRejected(_))
        ));
        assert!(remote.selected.is_empty());
        assert!(remote.moved.is_empty());
    }
}

#[tokio::test]
async fn lost_ack_and_absent_source_preserves_cached_mail_without_destination_guess() {
    let fixture = fixture(json!({"srcUid": 7, "srcUidValidity": 9})).await;
    let mut remote = FakeRemote::new(&fixture);
    remote.fail_move = true;
    let outcome = move_action(&fixture.ctx, &mut remote, &fixture.action).await;
    assert!(matches!(outcome, Err(CoreError::Imap(_))));
    record_outcomes(
        &fixture.ctx,
        std::slice::from_ref(&fixture.action),
        &outcome,
    )
    .await
    .unwrap();
    let id = fixture.action.id;
    let retry = fixture
        .ctx
        .db
        .write(move |conn| {
            assert!(repo::actions::try_claim(conn, id)?);
            Ok(repo::actions::get(conn, id)?.unwrap())
        })
        .await
        .unwrap();
    remote.exists = false;
    remote.matches.clear();
    let outcome = move_action(&fixture.ctx, &mut remote, &retry).await;
    assert_eq!(
        outcome.as_ref().unwrap_err().message_key(),
        Some("move_location_unknown")
    );
    record_outcomes(&fixture.ctx, &[retry], &outcome)
        .await
        .unwrap();
    let stored = fixture
        .ctx
        .db
        .read(move |conn| Ok(repo::actions::get(conn, id)?.unwrap()))
        .await
        .unwrap();
    assert_eq!(stored.state, "failed");
    assert_eq!(stored.attempts, 1);
    assert_eq!(remote.moved.len(), 1);
    assert_eq!(remote.selected, ["INBOX", "INBOX"]);
}

#[tokio::test]
async fn invalid_identity_or_missing_target_never_mutates_remote() {
    for overrides in [
        json!({"srcMessageId": "<>"}),
        json!({"srcMessageId": "a\r\nUID MOVE 9 Trash"}),
        json!({"srcMessageId": "x".repeat(999)}),
        json!({"srcMessageId": 42}),
        json!({"srcFolderId": null}),
        json!({"targetFolderId": null}),
        json!({"targetFolderId": 1}),
    ] {
        let fixture = fixture(overrides).await;
        let mut remote = FakeRemote::new(&fixture);
        assert!(matches!(
            move_action(&fixture.ctx, &mut remote, &fixture.action).await,
            Err(CoreError::ActionRejected(_))
        ));
        assert!(remote.selected.is_empty());
        assert!(remote.moved.is_empty());
    }
}

#[tokio::test]
async fn action_losing_claim_cannot_mutate_or_emit_a_fake_pending_state() {
    let fixture = fixture(json!({})).await;
    let id = fixture.action.id;
    fixture
        .ctx
        .db
        .write(move |conn| repo::actions::set_state(conn, id, "cancelled", None))
        .await
        .unwrap();
    let mut events = fixture.ctx.bus.subscribe();
    let mut remote = FakeRemote::new(&fixture);
    let outcome = move_action(&fixture.ctx, &mut remote, &fixture.action).await;
    assert!(matches!(outcome, Err(CoreError::ActionDeferred(_))));
    assert!(remote.moved.is_empty());
    record_outcomes(&fixture.ctx, &[fixture.action], &outcome)
        .await
        .unwrap();
    let stored = fixture
        .ctx
        .db
        .read(move |conn| Ok(repo::actions::get(conn, id)?.unwrap()))
        .await
        .unwrap();
    assert_eq!(stored.state, "cancelled");
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn destination_uid_is_adopted_only_for_unresolved_target() {
    let fixture = fixture(json!({"srcUid":7,"srcUidValidity":9})).await;
    let message = fixture.message_id;
    fixture
        .ctx
        .db
        .write(move |conn| {
            conn.execute("UPDATE messages SET uid=NULL WHERE id=?1", [message])?;
            Ok(())
        })
        .await
        .unwrap();
    let mut remote = FakeRemote::new(&fixture);
    move_action(&fixture.ctx, &mut remote, &fixture.action)
        .await
        .unwrap();
    let row = fixture
        .ctx
        .db
        .read(move |conn| repo::messages::get_row(conn, message))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.uid, Some(501));
}

#[tokio::test]
async fn terminal_move_failure_restores_source_and_thread_folder() {
    let fixture = fixture(json!({"srcUid":7,"srcUidValidity":9})).await;
    let mid = fixture.message_id;
    fixture
        .ctx
        .db
        .write(move |c| {
            c.execute("UPDATE messages SET uid=NULL WHERE id=?1", [mid])?;
            c.execute("UPDATE folders SET uidvalidity=9 WHERE id=1", [])?;
            Ok(())
        })
        .await
        .unwrap();
    record_outcomes(
        &fixture.ctx,
        std::slice::from_ref(&fixture.action),
        &Err(CoreError::ActionRejected("NO rejected".into())),
    )
    .await
    .unwrap();
    let message = fixture.message_id;
    fixture
        .ctx
        .db
        .read(move |conn| {
            let row = repo::messages::get_row(conn, message)?.unwrap();
            assert_eq!(row.folder_id, Some(1));
            assert_eq!(row.uid, Some(7));
            let count: i64 = conn.query_row(
                "SELECT message_count FROM threads WHERE id=?1",
                [row.thread_id.unwrap()],
                |r| r.get(0),
            )?;
            assert_eq!(count, 1);
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn expired_move_deferral_rolls_back_using_persisted_source() {
    let fixture = fixture(json!({"srcUid":7,"srcUidValidity":9,"deferrals":31})).await;
    let mid = fixture.message_id;
    fixture
        .ctx
        .db
        .write(move |c| {
            c.execute("UPDATE messages SET uid=NULL WHERE id=?1", [mid])?;
            c.execute("UPDATE folders SET uidvalidity=9 WHERE id=1", [])?;
            Ok(())
        })
        .await
        .unwrap();
    record_outcomes(
        &fixture.ctx,
        std::slice::from_ref(&fixture.action),
        &Err(CoreError::ActionDeferred("waiting".into())),
    )
    .await
    .unwrap();
    let message = fixture.message_id;
    let action = fixture.action.id;
    fixture
        .ctx
        .db
        .read(move |conn| {
            assert_eq!(repo::actions::get(conn, action)?.unwrap().state, "failed");
            let row = repo::messages::get_row(conn, message)?.unwrap();
            assert_eq!((row.folder_id, row.uid), (Some(1), Some(7)));
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn missing_copyuid_preserves_cache_even_if_one_destination_shares_its_headers() {
    for hits in [vec![61], vec![], vec![61, 62]] {
        let fixture = fixture(json!({"srcUid":7,"srcUidValidity":9})).await;
        let message = fixture.message_id;
        fixture
            .ctx
            .db
            .write(move |conn| {
                conn.execute("UPDATE messages SET uid=NULL WHERE id=?1", [message])?;
                Ok(())
            })
            .await
            .unwrap();
        let mut remote = FakeRemote::new(&fixture);
        remote.destination = None;
        remote.matches = hits.clone();
        assert_eq!(
            move_action(&fixture.ctx, &mut remote, &fixture.action)
                .await
                .unwrap_err()
                .message_key(),
            Some("move_location_unknown")
        );
        assert_eq!(remote.selected, ["INBOX", "Trash"]);
        let row = fixture
            .ctx
            .db
            .read(move |conn| repo::messages::get_row(conn, message))
            .await
            .unwrap()
            .unwrap();
        assert_eq!((row.folder_id, row.uid), (None, None));
    }
}

#[tokio::test]
async fn unrelated_destination_cannot_replace_an_invalid_copyuid_receipt() {
    let fixture = fixture(json!({"srcUid":7,"srcUidValidity":9})).await;
    let mut remote = FakeRemote::new(&fixture);
    remote.verified = false;
    remote.matches = vec![61];
    assert_eq!(
        move_action(&fixture.ctx, &mut remote, &fixture.action)
            .await
            .unwrap_err()
            .message_key(),
        Some("move_location_unknown")
    );
    let mid = fixture.message_id;
    fixture
        .ctx
        .db
        .read(move |conn| {
            let row = repo::messages::get_row(conn, mid)?.unwrap();
            assert_eq!((row.folder_id, row.uid), (None, None));
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn lost_move_ack_does_not_bind_followup_actions_to_an_independent_target() {
    let fixture = fixture(json!({"srcUid":7,"srcUidValidity":9})).await;
    let mid = fixture.message_id;
    fixture
        .ctx
        .db
        .write(move |conn| {
            conn.execute(
                "UPDATE messages SET uid=NULL,size=100,internal_date=7000 WHERE id=?1",
                [mid],
            )?;
            repo::actions::enqueue(
                conn,
                1,
                "star",
                Some(mid),
                None,
                &json!({"folderId":2,"uid":501,"uidValidity":9}),
                None,
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let mut remote = FakeRemote::new(&fixture);
    remote.fail_move = true;
    let outcome = move_action(&fixture.ctx, &mut remote, &fixture.action).await;
    record_outcomes(
        &fixture.ctx,
        std::slice::from_ref(&fixture.action),
        &outcome,
    )
    .await
    .unwrap();
    let id = fixture.action.id;
    let retry = fixture
        .ctx
        .db
        .write(move |c| {
            assert!(!repo::actions::try_cancel(c, id)?);
            assert!(repo::actions::try_claim(c, id)?);
            Ok(repo::actions::get(c, id)?.unwrap())
        })
        .await
        .unwrap();
    remote.exists = false;
    // A different message arrived after dispatch. Even matching metadata
    // cannot authorize a later flag change on this independent arrival.
    remote.matches = vec![3, 501];
    let outcome = move_action(&fixture.ctx, &mut remote, &retry).await;
    assert_eq!(
        outcome.as_ref().unwrap_err().message_key(),
        Some("move_location_unknown")
    );
    record_outcomes(&fixture.ctx, &[retry], &outcome)
        .await
        .unwrap();
    assert_eq!(remote.moved.len(), 1);
    assert!(remote.deleted.is_empty());
    let queued = fixture
        .ctx
        .db
        .read(move |c| {
            let row = repo::messages::get_row(c, mid)?.unwrap();
            assert_eq!((row.folder_id, row.uid), (None, None));
            assert!(repo::messages::move_location_unverified(c, mid)?);
            assert!(repo::messages::by_message_id(c, 1, "<source@test.dev>")?.is_none());
            assert!(repo::messages::message_id_candidates(c, 1, "<source@test.dev>")?.is_empty());
            assert!(
                repo::actions::enqueue(c, 1, "trash", Some(mid), None, &json!({}), None).is_err()
            );
            let queued_id = c.query_row(
                "SELECT id FROM pending_actions WHERE kind='star' AND message_id=?1",
                [mid],
                |r| r.get::<_, i64>(0),
            )?;
            Ok(repo::actions::get(c, queued_id)?.unwrap())
        })
        .await
        .unwrap();
    assert_eq!(queued.state, "failed");
    let selects = remote.selected.len();
    assert_eq!(
        resolve_remote(&fixture.ctx, &mut remote, &queued)
            .await
            .unwrap_err()
            .message_key(),
        Some("move_location_unknown")
    );
    assert_eq!(remote.selected.len(), selects);
}

#[tokio::test]
async fn immutable_provider_id_can_relink_an_unconfirmed_move_after_source_disappears() {
    let fixture = fixture(json!({"srcUid":7,"srcUidValidity":9,"movePhase":"moving",
        "moveTargetUidValidity":9,"moveTargetUidNext":50}))
    .await;
    let mid = fixture.message_id;
    fixture
        .ctx
        .db
        .write(move |c| {
            c.execute(
                "UPDATE messages SET uid=NULL,gm_msgid='12345678' WHERE id=?1",
                [mid],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let mut remote = FakeRemote::new(&fixture);
    remote.exists = false;
    remote.matches = vec![12, 61];
    move_action(&fixture.ctx, &mut remote, &fixture.action)
        .await
        .unwrap();
    assert_eq!(remote.searched, ["Gmail object 12345678"]);
    assert!(remote.moved.is_empty() && remote.deleted.is_empty());
    fixture
        .ctx
        .db
        .read(move |c| {
            let row = repo::messages::get_row(c, mid)?.unwrap();
            assert_eq!((row.folder_id, row.uid), (Some(2), Some(61)));
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn retried_atomic_move_keeps_its_receipt_for_the_next_action() {
    let fixture = fixture(json!({"srcUid":7,"srcUidValidity":9,"movePhase":"moving",
        "moveTargetUidValidity":9,"moveTargetUidNext":50}))
    .await;
    let mut remote = FakeRemote::new(&fixture);
    move_action(&fixture.ctx, &mut remote, &fixture.action)
        .await
        .unwrap();
    assert_eq!(remote.moved, [(7, "Trash".into())]);
    let id = fixture.action.id;
    let stored = fixture
        .ctx
        .db
        .read(move |conn| repo::actions::get(conn, id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.payload["movePhase"], "moved");
    assert_eq!(stored.payload["moveCopiedUid"], 501);
    assert_eq!(stored.payload["moveCopiedUidValidity"], 9);
}

#[tokio::test]
async fn confirmed_destination_receipt_survives_a_later_source_reset() {
    let fixture = fixture(json!({"srcUid":7,"srcUidValidity":8,"movePhase":"copied",
        "moveTargetUidValidity":9,"moveTargetUidNext":50,"moveCopiedUid":501,"moveCopiedUidValidity":9})).await;
    let mid = fixture.message_id;
    fixture
        .ctx
        .db
        .write(move |c| {
            c.execute("UPDATE messages SET uid=NULL WHERE id=?1", [mid])?;
            Ok(())
        })
        .await
        .unwrap();
    let mut remote = FakeRemote::new(&fixture);
    move_action(&fixture.ctx, &mut remote, &fixture.action)
        .await
        .unwrap();
    assert!(remote.checked.is_empty() && remote.deleted.is_empty() && remote.moved.is_empty());
    fixture
        .ctx
        .db
        .read(move |c| {
            let row = repo::messages::get_row(c, mid)?.unwrap();
            assert_eq!((row.folder_id, row.uid), (Some(2), Some(501)));
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn fallback_retries_source_cleanup_without_repeating_copy() {
    let fixture = fixture(json!({"srcUid":7,"srcUidValidity":9})).await;
    let mut remote = FakeRemote::new(&fixture);
    remote.copy = true;
    remote.fail_delete = true;
    let outcome = move_action(&fixture.ctx, &mut remote, &fixture.action).await;
    record_outcomes(
        &fixture.ctx,
        std::slice::from_ref(&fixture.action),
        &outcome,
    )
    .await
    .unwrap();
    let id = fixture.action.id;
    let retry = fixture
        .ctx
        .db
        .write(move |c| {
            assert!(repo::actions::try_claim(c, id)?);
            Ok(repo::actions::get(c, id)?.unwrap())
        })
        .await
        .unwrap();
    assert_eq!(retry.payload["movePhase"], "copied");
    remote.fail_delete = false;
    move_action(&fixture.ctx, &mut remote, &retry)
        .await
        .unwrap();
    assert_eq!(remote.moved.len(), 1);
    assert_eq!(remote.deleted, [7, 7]);
}

async fn assert_source_kept(payload: Value, matches: Vec<u32>, next_uid: i64) {
    let fixture = fixture(payload).await;
    let mid = fixture.message_id;
    fixture
        .ctx
        .db
        .write(move |c| {
            c.execute(
                "UPDATE messages SET size=100,internal_date=7000,uid=NULL WHERE id=?1",
                [mid],
            )?;
            c.execute("UPDATE folders SET uidvalidity=9,backfill_done=1", [])?;
            Ok(())
        })
        .await
        .unwrap();
    let mut remote = FakeRemote::new(&fixture);
    remote.copy = true;
    remote.matches = matches;
    remote.target_next = next_uid;
    let outcome = move_action(&fixture.ctx, &mut remote, &fixture.action).await;
    let error = outcome.as_ref().unwrap_err();
    assert!(matches!(error.underlying(), CoreError::ActionRejected(_)));
    assert_eq!(error.message_key(), Some("move_copy_interrupted"));
    assert!(!needs_fresh_session(error));
    assert!(remote.moved.is_empty() && remote.deleted.is_empty());
    let action_id = fixture.action.id;
    let mut events = fixture.ctx.bus.subscribe();
    record_outcomes(&fixture.ctx, &[fixture.action], &outcome)
        .await
        .unwrap();
    assert!(
        matches!(events.try_recv().unwrap(), CoreEvent::ActionState {
        action_id: id, state, error: Some(detail), message_key: Some("move_copy_interrupted"), ..
    } if id == action_id && state == "failed" && detail == error.to_string())
    );
    fixture
        .ctx
        .db
        .read(move |c| {
            let row = repo::messages::get_row(c, mid)?.unwrap();
            assert_eq!((row.folder_id, row.uid), (Some(1), Some(7)));
            let stored = repo::actions::get(c, action_id)?.unwrap();
            assert_eq!(stored.state, "failed");
            assert_eq!(stored.payload["movePhase"], "source_retained");
            assert_eq!(
                c.query_row(
                    "SELECT count(*) FROM folders WHERE id IN (1,2) AND backfill_done=0",
                    [],
                    |r| r.get::<_, u32>(0)
                )?,
                2
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn unacknowledged_copy_with_matching_id_size_and_date_preserves_original() {
    // Search can identify one or several independent arrivals with the same
    // headers, size and date. None is a receipt for this transfer.
    for matches in [vec![10, 61], vec![10, 61, 62]] {
        assert_source_kept(
            json!({"srcUid":7,"srcUidValidity":9,"movePhase":"copying",
            "moveTargetUidValidity":9,"moveTargetUidNext":50}),
            matches,
            63,
        )
        .await;
    }
}

#[tokio::test]
async fn interrupted_legacy_move_restores_original_including_empty_target_after_upgrade() {
    for matches in [vec![], vec![41]] {
        assert_source_kept(
            json!({"srcUid":7,"srcUidValidity":9,"movePhase":"legacy"}),
            matches,
            50,
        )
        .await;
    }
}

#[tokio::test]
async fn interrupted_copy_with_unchanged_destination_watermark_keeps_verified_source() {
    assert_source_kept(
        json!({"srcUid":7,"srcUidValidity":9,"movePhase":"copying",
        "moveTargetUidValidity":9,"moveTargetUidNext":50}),
        vec![],
        50,
    )
    .await;
}

#[tokio::test]
async fn confirmed_copy_with_missing_or_stale_receipt_keeps_source_after_restart() {
    for receipt in [
        json!({}),
        json!({"moveCopiedUid":61,"moveCopiedUidValidity":8}),
    ] {
        let mut action = json!({"srcUid":7,"srcUidValidity":9,"movePhase":"copied",
            "moveTargetUidValidity":9,"moveTargetUidNext":50});
        action
            .as_object_mut()
            .unwrap()
            .extend(receipt.as_object().unwrap().clone());
        assert_source_kept(action, vec![61], 63).await;
    }
}

#[tokio::test]
async fn tagged_copyuid_identifies_moved_mail_even_without_message_id() {
    let fixture = fixture(json!({"srcUid":7,"srcUidValidity":9,"srcMessageId":null})).await;
    let mid = fixture.message_id;
    fixture
        .ctx
        .db
        .write(move |c| {
            c.execute(
                "UPDATE messages SET uid=NULL,message_id=NULL WHERE id=?1",
                [mid],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let mut remote = FakeRemote::new(&fixture);
    move_action(&fixture.ctx, &mut remote, &fixture.action)
        .await
        .unwrap();
    let row = fixture
        .ctx
        .db
        .read(move |c| repo::messages::get_row(c, mid))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((row.folder_id, row.uid), (Some(2), Some(501)));
}
