#[path = "migrations/legacy_calendar_edits.rs"]
mod legacy_calendar_edits;

use crate::error::Result;
use rusqlite::Connection;

const MIGRATIONS: &[&str] = &[
    include_str!("migrations/001_init.sql"),
    include_str!("migrations/002_perf_indexes.sql"),
    include_str!("migrations/003_unsub_attach_calendar.sql"),
    include_str!("migrations/004_embeddings.sql"),
    include_str!("migrations/005_labels.sql"),
    include_str!("migrations/006_contact_fold.sql"),
    include_str!("migrations/007_auto_labels.sql"),
    include_str!("migrations/008_calendar_rsvp.sql"),
    include_str!("migrations/009_caldav.sql"),
    include_str!("migrations/010_sender_via.sql"),
    include_str!("migrations/011_robot_automated.sql"),
    include_str!("migrations/012_sync_resilience.sql"),
    include_str!("migrations/013_fts_contentless_delete.sql"),
    include_str!("migrations/014_routing.sql"),
    include_str!("migrations/015_ai_automation_annotations.sql"),
    include_str!("migrations/016_ai_usage.sql"),
    include_str!("migrations/017_contact_accounts.sql"),
    include_str!("migrations/018_series_master.sql"),
    include_str!("migrations/019_list_unsubscribe_post.sql"),
    include_str!("migrations/020_attachment_inline_fix.sql"),
    include_str!("migrations/021_search_history.sql"),
    include_str!("migrations/022_contact_send_backfill.sql"),
    include_str!("migrations/023_split_condition.sql"),
    include_str!("migrations/024_automation_applied.sql"),
    include_str!("migrations/025_automations_all_mail.sql"),
    include_str!("migrations/026_split_ai_check.sql"),
    include_str!("migrations/027_split_count_all.sql"),
    include_str!("migrations/028_permanent_delete_visibility.sql"),
    include_str!("migrations/029_folder_role_provenance.sql"),
    include_str!("migrations/030_trash_identity_recovery.sql"),
    include_str!("migrations/031_remote_identity.sql"),
    include_str!("migrations/032_stable_identity_cursor.sql"),
    include_str!("migrations/033_folder_role_repairs.sql"),
    include_str!("migrations/034_stable_identity_attempts.sql"),
    include_str!("migrations/035_restore_non_trash_roles.sql"),
    include_str!("migrations/036_rescan_skipped_headers.sql"),
    include_str!("migrations/037_tab_override.sql"),
    include_str!("migrations/038_carddav.sql"),
    include_str!("migrations/039_account_tls.sql"),
    include_str!("migrations/040_unread_messages_index.sql"),
    include_str!("migrations/041_send_dispatch.sql"),
    include_str!("migrations/042_account_contact_names.sql"),
    include_str!("migrations/043_retry_incomplete_dav_pulls.sql"),
    include_str!("migrations/044_microsoft_calendar_config.sql"),
    include_str!("migrations/045_calendar_invite_exceptions.sql"),
    include_str!("migrations/046_calendar_scheduling.sql"),
    include_str!("migrations/047_message_reply_to.sql"),
    include_str!("migrations/048_flag_sweep.sql"),
    include_str!("migrations/049_dedicated_label_tabs.sql"),
    include_str!("migrations/050_pending_sent_copies.sql"),
    include_str!("migrations/051_unique_label_keywords.sql"),
    include_str!("migrations/052_legacy_move_recovery.sql"),
    include_str!("migrations/053_sent_attachments.sql"),
    include_str!("migrations/054_reset_message_identity.sql"),
    include_str!("migrations/055_recover_legacy_reset_rows.sql"),
    include_str!("migrations/056_unverified_move_messages.sql"),
    include_str!("migrations/057_unversioned_move_recovery.sql"),
    include_str!("migrations/058_guard_unresolved_mail_mutations.sql"),
    include_str!("migrations/059_private_sent_snapshots.sql"),
    include_str!("migrations/060_split_color.sql"),
    include_str!("migrations/061_split_subject_merges.sql"),
    include_str!("migrations/062_subject_tags.sql"),
    include_str!("migrations/063_subscriptions.sql"),
    include_str!("migrations/064_assistant_chats.sql"),
    include_str!("migrations/065_gmail_inbox_repair.sql"),
    include_str!("migrations/066_follow_ups.sql"),
    include_str!("migrations/067_draft_send_time.sql"),
    include_str!("migrations/068_emayler_provider.sql"),
    include_str!("migrations/069_online_meetings.sql"),
    include_str!("migrations/070_replication.sql"),
    include_str!("migrations/071_open_tracking.sql"),
    include_str!("migrations/072_announcements.sql"),
];

pub fn run(conn: &mut Connection) -> Result<()> {
    apply(conn, MIGRATIONS)
}

fn apply(conn: &mut Connection, migrations: &[&str]) -> Result<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    for (i, sql) in migrations.iter().enumerate() {
        let target = (i + 1) as i64;
        if version < target {
            let tx = conn.transaction()?;
            if target == 42 {
                tx.create_scalar_function(
                    "comail_fold",
                    1,
                    rusqlite::functions::FunctionFlags::SQLITE_UTF8
                        | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
                    |args| Ok(crate::search::fold(&args.get::<String>(0)?)),
                )?;
            }
            tx.execute_batch(sql)?;
            if target == 33 {
                crate::db::repo::folders::normalize_roles(&tx, None)?;
            }
            if target == 43 {
                legacy_calendar_edits::recover(&tx)?;
            }
            if target == 61 || target == 62 {
                let split = crate::sync::threading::split_subject_merges(&tx)?;
                if split > 0 {
                    tracing::info!(split, "split threads merged by subject");
                }
            }
            if target == 62 {
                crate::sync::threading::recompute_subject_keys(&tx)?;
            }
            if target == 68 {
                allow_emayler_provider(&tx)?;
            }
            tx.pragma_update(None, "user_version", target)?;
            tx.commit()?;
            tracing::info!("applied db migration {target}");
        }
    }
    Ok(())
}

/// Widens the accounts.provider CHECK to accept 'emayler', in place. SQLite's
/// documented writable_schema procedure is safe for a CHECK that only gets
/// looser (every existing row still passes); a table rebuild would cascade
/// deletes, because foreign keys are on while migrations run.
fn allow_emayler_provider(tx: &rusqlite::Transaction) -> Result<()> {
    let sql: String = tx.query_row(
        "SELECT sql FROM sqlite_schema WHERE type='table' AND name='accounts'",
        [],
        |r| r.get(0),
    )?;
    let old = "CHECK (provider IN ('imap','gmail','microsoft'))";
    if !sql.contains(old) {
        return Ok(());
    }
    let new_sql = sql.replacen(
        old,
        "CHECK (provider IN ('imap','gmail','microsoft','emayler'))",
        1,
    );
    let schema_version: i64 = tx.query_row("PRAGMA schema_version", [], |r| r.get(0))?;
    tx.pragma_update(None, "writable_schema", true)?;
    tx.execute(
        "UPDATE sqlite_schema SET sql=?1 WHERE type='table' AND name='accounts'",
        [&new_sql],
    )?;
    tx.pragma_update(None, "schema_version", schema_version + 1)?;
    tx.pragma_update(None, "writable_schema", false)?;
    Ok(())
}

#[cfg(test)]
pub(crate) fn run_through(conn: &mut Connection, version: usize) {
    apply(conn, &MIGRATIONS[..version]).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    #[test]
    fn migration_071_makes_only_a_copy_pull_everything_again() {
        for (role, pulls) in [("replica", true), ("server", false)] {
            let mut conn = Connection::open_in_memory().unwrap();
            run_through(&mut conn, 70);
            conn.execute(
                "INSERT INTO sync_state (id, role, epoch, seq, full_pull)
                 VALUES (1, ?1, 'e', 7, 0)",
                [role],
            )
            .unwrap();
            run(&mut conn).unwrap();
            let state: (Option<String>, i64, bool) = conn
                .query_row("SELECT epoch, seq, full_pull FROM sync_state", [], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .unwrap();
            let kept = (Some("e".to_owned()), 7, false);
            assert_eq!(state, if pulls { (None, 0, true) } else { kept });
        }
    }

    /// The last released version's database, with mail in it.
    #[test]
    fn migration_070_changes_nothing_for_a_computer_without_a_server() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        run_through(&mut conn, 68);
        crate::db::testutil::seed_account(&conn);
        crate::db::testutil::seed_message(&conn, "a@b.test", "Kept", true);
        let rows = |conn: &Connection| -> Vec<(String, String)> {
            conn.prepare("SELECT subject, from_addr FROM messages")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        let before = rows(&conn);
        run(&mut conn).unwrap();
        assert_eq!(rows(&conn), before);
        assert_eq!(crate::replication::schema::role(&conn).unwrap(), None);
        let triggers: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_schema
                 WHERE type = 'trigger' AND name LIKE 'sync!_%' ESCAPE '!'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            triggers, 0,
            "changes are only recorded on a server or a copy"
        );
        conn.execute("UPDATE messages SET is_read = 1", []).unwrap();
        conn.execute("DELETE FROM accounts", []).unwrap();
        let ok: String = conn
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ok, "ok");
    }

    #[test]
    fn migration_068_accepts_emayler_accounts_and_keeps_existing_mail() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        run_through(&mut conn, 67);
        crate::db::testutil::seed_account(&conn);
        crate::db::testutil::seed_message(&conn, "a@b.test", "Kept", true);
        let insert = "INSERT INTO accounts (email, provider, auth_kind, username, imap_host, imap_port, smtp_host, smtp_port, created_at) VALUES ('ada@example.com', 'emayler', 'oauth2', 'ada@example.com', 'imap.emayler.com', 993, 'smtp.emayler.com', 465, 0)";
        assert!(conn.execute(insert, []).is_err());
        run_through(&mut conn, 68);
        conn.execute(insert, []).unwrap();
        let msgs: i64 = conn
            .query_row("SELECT count(*) FROM messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(msgs, 1);
        let bad = conn.execute(
            "UPDATE accounts SET provider='other' WHERE email='ada@example.com'",
            [],
        );
        assert!(bad.is_err());
        let ok: String = conn
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ok, "ok");
    }

    #[test]
    fn migration_063_adds_unsubscribes_and_keeps_existing_mail() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_through(&mut conn, 62);
        crate::db::testutil::seed_account(&conn);
        let (_, id) = crate::db::testutil::seed_message(&conn, "news@shop.test", "Deals", true);
        conn.execute(
            "UPDATE messages SET list_unsubscribe = '<https://shop.test/u>' WHERE id = ?1",
            [id],
        )
        .unwrap();
        run(&mut conn).unwrap();
        conn.execute(
            "INSERT INTO unsubscribes (account_id, sender, method, unsubscribed_at)
             VALUES (1, 'news@shop.test', 'oneClick', 5)",
            [],
        )
        .unwrap();
        let bad_method = conn.execute(
            "INSERT INTO unsubscribes (account_id, sender, method, unsubscribed_at)
             VALUES (1, 'other@shop.test', 'carrier pigeon', 5)",
            [],
        );
        assert!(bad_method.is_err());
        let listed = crate::db::repo::subscriptions::list(&conn, None, 1000).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].latest_message_id, id);
        assert!(listed[0].unsubscribed.is_some());
    }

    #[test]
    fn migration_061_splits_threads_merged_by_subject_years_apart() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_through(&mut conn, 60);
        crate::db::testutil::seed_account(&conn);
        let (thread, recent) =
            crate::db::testutil::seed_message(&conn, "new@x.test", "Following up", false);
        let (_, old) =
            crate::db::testutil::seed_message(&conn, "old@y.test", "Re: Following up", false);
        let day = 86_400_000_i64;
        conn.execute(
            "UPDATE messages SET date = ?1 WHERE id = ?2",
            params![20_000 * day, recent],
        )
        .unwrap();
        conn.execute(
            "UPDATE messages SET thread_id = ?1, date = ?2 WHERE id = ?3",
            params![thread, 18_000 * day, old],
        )
        .unwrap();
        run(&mut conn).unwrap();
        let thread_of = |id: i64| -> i64 {
            conn.query_row("SELECT thread_id FROM messages WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .unwrap()
        };
        assert_eq!(thread_of(recent), thread);
        assert_ne!(thread_of(old), thread);
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 2);
    }

    #[test]
    fn migration_053_restores_legacy_sent_files_without_duplicating_filed_parts() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_through(&mut conn, 52);
        crate::db::testutil::seed_account(&conn);
        let (_, sent) = crate::db::testutil::seed_message(&conn, "me@test", "Sent", false);
        let (_, draft) = crate::db::testutil::seed_message(&conn, "me@test", "Draft", false);
        conn.execute(
            "UPDATE messages SET is_outgoing=1, is_draft=(id=?1)",
            [draft],
        )
        .unwrap();
        for (id, message, path) in [
            (100, sent, "first"),
            (101, sent, "second"),
            (102, draft, "draft"),
        ] {
            conn.execute(
                "INSERT INTO draft_attachments(id,draft_id,file_path,filename) VALUES(?1,?2,?3,'report.txt')",
                params![id, message, path],
            ).unwrap();
        }
        conn.execute("INSERT INTO attachments(id,message_id,filename,imap_section) VALUES(30,?1,'report.txt','2')", [sent]).unwrap();
        run(&mut conn).unwrap();
        let rows: Vec<(i64, i64)> = conn
            .prepare("SELECT id, staged_id FROM attachments ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(rows, [(30, 100), (31, 101)]);
    }

    #[test]
    fn colliding_labels_keep_local_memberships_and_queue_distinct_server_keywords() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_through(&mut conn, 46);
        crate::db::testutil::seed_account(&conn);
        let (tid, mid) = crate::db::testutil::seed_message(&conn, "s@test", "legacy", false);
        conn.execute_batch("INSERT INTO labels(id,name,keyword) VALUES
            (20,'Follow up','Follow_up'),(21,'follow_up','follow_up'),(22,'Reserved','ComailLabel21');").unwrap();
        for id in [20, 21] {
            crate::db::repo::labels::add_to_message(&conn, mid, id).unwrap();
        }
        let (other_thread, other_msg) =
            crate::db::testutil::seed_message(&conn, "oth@test", "alias only", false);
        crate::db::repo::labels::add_to_message(&conn, other_msg, 21).unwrap();
        for (id, state) in [(100, "done"), (101, "inflight"), (102, "pending")] {
            conn.execute("INSERT INTO pending_actions(id,account_id,message_id,kind,state,payload,created_at)
                VALUES(?1,1,?2,'add_label',?3,'malformed legacy payload',1000)",
                (id, mid, state)).unwrap();
        }
        run(&mut conn).unwrap();
        run(&mut conn).unwrap();
        for (id, expected_state) in [(100, "done"), (101, "failed"), (102, "failed")] {
            let row: (String, String) = conn
                .query_row(
                    "SELECT state,payload FROM pending_actions WHERE id=?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            assert_eq!(
                row,
                (expected_state.into(), "malformed legacy payload".into())
            );
        }
        let keyword = |id| {
            crate::db::repo::labels::get(&conn, id)
                .unwrap()
                .unwrap()
                .keyword
        };
        assert_eq!(keyword(20), "Follow_up");
        assert_eq!(keyword(21), "ComailLabel21_");
        assert_eq!(keyword(22), "ComailLabel21");
        assert_eq!(
            crate::db::repo::labels::for_thread(&conn, tid).unwrap(),
            vec![20, 21]
        );
        for (test_tid, test_mid, mut server) in [
            (tid, mid, vec![keyword(20)]),
            (other_thread, other_msg, vec![keyword(20)]),
        ] {
            let expected = crate::db::repo::labels::for_thread(&conn, test_tid).unwrap();
            let mut q = conn.prepare("SELECT kind, json_extract(payload,'$.keyword') FROM pending_actions WHERE message_id=?1 AND state='pending' ORDER BY id").unwrap();
            for (kind, flag) in q
                .query_map([test_mid], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
            {
                server.retain(|f| f != &flag);
                if kind == "add_label" {
                    server.push(flag);
                }
            }
            crate::db::repo::labels::reconcile_keywords(&conn, test_mid, &server).unwrap();
            assert_eq!(
                crate::db::repo::labels::for_thread(&conn, test_tid).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn migration_039_preserves_existing_account_security() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_through(&mut conn, 38);
        crate::db::testutil::seed_account(&conn);
        run(&mut conn).unwrap();
        run(&mut conn).unwrap();
        let existing = crate::db::repo::accounts::get_config(&conn, 1)
            .unwrap()
            .unwrap();
        assert_eq!(existing.imap_security, crate::models::ImapSecurity::Tls);
        assert!(existing.trusted_certificate.is_none());
    }

    #[test]
    fn migration_045_remembers_the_stored_order_of_existing_invitations() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_through(&mut conn, 44);
        crate::db::testutil::seed_account(&conn);
        let (_, msg) = crate::db::testutil::seed_message(&conn, "a@test", "Meeting", false);
        conn.execute(
            "INSERT INTO calendar_events (account_id,message_id,ical_uid,starts_at,method,status,sequence)
             VALUES (1,?1,'accepted',1,'REQUEST','CONFIRMED',4),
                    (1,?1,'cancelled',2,'CANCEL','CANCELLED',6),
                    (1,NULL,'local',3,'REQUEST','CONFIRMED',1)",
            [msg],
        ).unwrap();
        run(&mut conn).unwrap();
        let saved: Vec<(String, Option<i64>, bool)> = conn
            .prepare("SELECT ical_uid,last_invite_sequence,last_invite_cancelled FROM calendar_events ORDER BY starts_at")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
            .collect::<rusqlite::Result<_>>().unwrap();
        assert_eq!(
            saved,
            [
                ("accepted".into(), Some(4), false),
                ("cancelled".into(), Some(6), true),
                ("local".into(), None, false),
            ]
        );
    }

    #[test]
    fn migration_044_preserves_calendar_connections_and_accepts_microsoft() {
        use crate::db::repo::caldav;
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        run_through(&mut conn, 43);
        crate::db::testutil::seed_account(&conn);
        conn.execute_batch("
            INSERT INTO accounts (id,email,provider,auth_kind,username,imap_host,imap_port,smtp_host,smtp_port,created_at) VALUES
                (2,'dav@example.test','imap','password','two','h',993,'h',587,0),
                (3,'ms@example.test','imap','password','three','h',993,'h',587,0);
            INSERT INTO caldav_config (account_id,kind,base_url,username,principal_url,home_set_url,enabled,last_error) VALUES
                (1,'google','first',NULL,NULL,NULL,1,NULL),
                (2,'generic','second','dav user','principal','home',0,'offline');
            CREATE TEMP TABLE old_configs AS SELECT * FROM caldav_config;
        ").unwrap();
        run(&mut conn).unwrap();
        let missing: i64 = conn.query_row("SELECT count(*) FROM (SELECT * FROM old_configs EXCEPT SELECT * FROM caldav_config)", [], |r| r.get(0)).unwrap();
        assert_eq!(missing, 0);
        let microsoft = caldav::CaldavConfig {
            account_id: 3,
            kind: "microsoft".into(),
            base_url: "https://graph.microsoft.com/v1.0".into(),
            username: None,
            principal_url: None,
            home_set_url: None,
            enabled: true,
            last_error: None,
        };
        caldav::upsert_config(&conn, &microsoft).unwrap();
        assert_eq!(
            caldav::get_config(&conn, 3).unwrap().unwrap().kind,
            "microsoft"
        );
        conn.execute("DELETE FROM accounts WHERE id = 3", [])
            .unwrap();
        assert!(caldav::get_config(&conn, 3).unwrap().is_none());
    }

    #[test]
    fn migration_043_retries_dav_pulls_without_losing_cached_content_or_pending_writes() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_through(&mut conn, 42);
        crate::db::testutil::seed_account(&conn);
        conn.execute_batch("
            INSERT INTO calendars (id,account_id,url,ctag,sync_token,last_synced_at)
                VALUES (1,1,'https://example.test/cal/','old','token',99);
            INSERT INTO calendar_events (calendar_id,account_id,ical_uid,starts_at,summary,etag,dirty,deleted) VALUES
                (1,1,'synced',1,'Cached event','e1',0,0),
                (1,1,'edited',2,'Offline edit','e2',1,0),
                (1,1,'removed',3,'Pending deletion','e3',1,1);
            INSERT INTO address_books (id,account_id,url,ctag,sync_token,last_synced_at,enabled)
                VALUES (1,1,'https://example.test/book/','old','token',99,0);
            INSERT INTO contact_cards (id,address_book_id,href,etag,full_name,phones_json)
                VALUES (1,1,'/old.vcf','bad-tag','Old name','[]');
            INSERT INTO contact_card_emails (card_id,email,position) VALUES (1,'old@example.test',0);
        ").unwrap();
        run(&mut conn).unwrap();
        let count = |sql| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(
            count(
                "SELECT count(*) FROM calendars WHERE ctag IS NULL AND sync_token IS NULL AND last_synced_at IS NULL"
            ),
            1
        );
        assert_eq!(
            count(
                "SELECT count(*) FROM address_books WHERE ctag IS NULL AND sync_token IS NULL AND last_synced_at = 99 AND enabled = 0"
            ),
            1
        );
        assert_eq!(
            count(
                "SELECT count(*) FROM contact_cards c JOIN contact_card_emails e ON e.card_id = c.id WHERE c.etag IS NULL AND c.full_name = 'Old name' AND e.email = 'old@example.test'"
            ),
            1
        );
        assert_eq!(count("SELECT count(*) FROM calendar_events WHERE
            (summary,etag,dirty,deleted) IN (('Cached event','e1',0,0),('Offline edit','e2',1,0),('Pending deletion','e3',1,1))"), 3);
        conn.execute("UPDATE calendars SET sync_token = 'new'", [])
            .unwrap();
        run(&mut conn).unwrap();
        let resumed: String = conn
            .query_row("SELECT sync_token FROM calendars", [], |row| row.get(0))
            .unwrap();
        assert_eq!(resumed, "new");
    }

    #[test]
    fn migration_043_detaches_only_previously_queued_ambiguous_calendar_edits() {
        use crate::db::repo;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy.db");
        let mut conn = Connection::open(&path).unwrap();
        run_through(&mut conn, 42);
        crate::db::testutil::seed_account(&conn);
        let calendar =
            repo::caldav::upsert_calendar(&conn, 1, "/work/", None, None, false).unwrap();
        for (uid, description) in [
            ("unclear", "Alarm"),
            ("ordinary", "Meeting"),
            ("damaged", "Alarm"),
        ] {
            let data = format!(
                "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTART:20261130T090000Z\r\nDTEND:20261130T100000Z\r\nSUMMARY:Original\r\nDESCRIPTION:Meeting\r\nATTACH:https://example.test/agenda\r\nBEGIN:VALARM\r\nDESCRIPTION:Alarm\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
            );
            let raw = if uid == "damaged" {
                data.trim_end_matches("END:VCALENDAR\r\n")
            } else {
                &data
            };
            conn.execute("INSERT INTO calendar_events (account_id,calendar_id,ical_uid,caldav_href,etag,ical_raw,is_local,dirty,sequence,summary,description,starts_at,ends_at)
                VALUES (1,?1,?2,?3,'etag',?4,1,1,1,'My offline title',?5,1796029200000,1796032800000)",
                params![calendar,uid,format!("/work/{uid}.ics"),raw,description]).unwrap();
        }
        run(&mut conn).unwrap();
        let value = |sql| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(
            value(
                "SELECT COUNT(*) FROM calendar_events WHERE ical_uid='unclear' AND summary='Original' AND description='Meeting' AND dirty=0 AND etag='etag'"
            ),
            1
        );
        assert_eq!(
            value(
                "SELECT COUNT(*) FROM calendar_events WHERE calendar_id IS NULL AND caldav_href IS NULL AND summary='My offline title (conflict copy)' AND description='Alarm' AND dirty=0 AND is_local=1 AND ical_raw LIKE '%ATTACH:https://example.test/agenda%'"
            ),
            1
        );
        assert_eq!(
            value(
                "SELECT COUNT(*) FROM calendar_events WHERE ical_uid IN ('ordinary','damaged') AND dirty=1 AND summary='My offline title'"
            ),
            2
        );
        assert_eq!(value("SELECT COUNT(*) FROM pending_actions"), 0);
        assert_eq!(value("SELECT COUNT(*) FROM messages"), 0);
        drop(conn);
        for _ in 0..2 {
            let mut reopened = Connection::open(&path).unwrap();
            run(&mut reopened).unwrap();
            let counts = reopened.query_row(
                "SELECT (SELECT COUNT(*) FROM calendar_events),(SELECT COUNT(*) FROM pending_actions)",
                [], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?)),
            ).unwrap();
            assert_eq!(counts, (4, 0));
        }
    }

    #[test]
    fn migration_042_recovers_only_names_seen_in_each_mailbox() {
        use crate::db::{repo::contacts, testutil};
        let mut conn = Connection::open_in_memory().unwrap();
        run_through(&mut conn, 41);
        testutil::seed_account(&conn);
        conn.execute_batch(r#"
            INSERT INTO accounts (id,email,provider,auth_kind,username,imap_host,imap_port,smtp_host,smtp_port,created_at)
            VALUES (2,'second@example.test','imap','password','two','h',993,'h',587,0);
            INSERT INTO contacts (id,email,name,folded) VALUES (1,'shared@example.test','Private','private shared@example.test');
            INSERT INTO contact_accounts (contact_id,account_id) VALUES (1,1),(1,2);
            INSERT INTO messages (account_id,date,from_name,from_addr) VALUES
                (1,1,'Old name','shared@example.test'), (1,2,'Wórk name','shared@example.test');
            INSERT INTO messages (account_id,date,is_outgoing,bcc_json) VALUES
                (2,3,1,'[{"name":"Personal name","email":"shared@example.test"}]'),
                (2,4,1,'malformed');
            INSERT INTO address_books (id,account_id,url) VALUES (1,2,'https://contacts.example.test');
            INSERT INTO contact_cards (id,address_book_id,href,full_name,nickname)
                VALUES (1,1,'/s','Private','Mamá');
            INSERT INTO contact_card_emails (card_id,email,position) VALUES (1,'shared@example.test',0);
        "#).unwrap();
        run(&mut conn).unwrap();
        let suggest = |name, id| contacts::suggest(&conn, name, Some(id), 5).unwrap();
        assert_eq!(suggest("work", 1)[0].name.as_deref(), Some("Wórk name"));
        assert!(suggest("old", 1).is_empty());
        assert!(suggest("mama", 1).is_empty());
        assert!(suggest("work", 2).is_empty());
        assert_eq!(suggest("mama", 2)[0].name.as_deref(), Some("Private"));
        assert_eq!(suggest("personal", 2)[0].email, "shared@example.test");
    }

    #[test]
    fn migration_041_keeps_one_legacy_send_and_parks_possible_delivery() {
        use crate::db::{repo::actions, testutil};
        let mut conn = Connection::open_in_memory().unwrap();
        run_through(&mut conn, 40);
        testutil::seed_account(&conn);
        let (_, first) = testutil::seed_message(&conn, "sender@example.test", "first", false);
        let (_, second) = testutil::seed_message(&conn, "sender@example.test", "second", false);
        conn.execute("UPDATE messages SET is_draft = 1", [])
            .unwrap();
        let seed = |draft, at| {
            actions::enqueue(
                &conn,
                1,
                "send",
                Some(draft),
                None,
                &serde_json::json!({"draftId": draft}),
                Some(at),
            )
            .unwrap()
        };
        let scheduled = crate::now_ms() + 86_400_000;
        let first_oldest = seed(first, scheduled + 300);
        let first_duplicate = seed(first, scheduled + 100);
        let second_oldest = seed(second, scheduled + 100);
        let second_inflight = seed(second, 200);
        conn.execute(
            "UPDATE pending_actions SET state = 'inflight' WHERE id = ?1",
            [second_inflight],
        )
        .unwrap();

        run(&mut conn).unwrap();
        assert_eq!(
            actions::queue_send(&conn, first, 999).unwrap(),
            (first_oldest, 1, scheduled + 300)
        );
        assert!(actions::queue_send(&conn, second, 999).is_err());
        assert!(actions::try_cancel(&conn, first_oldest).unwrap());
        assert!(actions::due(&conn, 1, 999, 10).unwrap().is_empty());
        for id in [first_duplicate, second_oldest] {
            assert_eq!(actions::get(&conn, id).unwrap().unwrap().state, "cancelled");
        }
        assert_eq!(
            actions::get(&conn, second_inflight).unwrap().unwrap().state,
            "failed"
        );
        assert_eq!(
            crate::db::repo::messages::detail(&conn, second)
                .unwrap()
                .send_state
                .as_deref(),
            Some("unconfirmed")
        );
    }

    #[test]
    fn migration_052_skips_damaged_move_payloads_and_marks_interrupted_moves() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_through(&mut conn, 51);
        crate::db::testutil::seed_account(&conn);
        for (id, state, payload) in [
            (1, "pending", "damaged"),
            (2, "inflight", "damaged"),
            (3, "failed", "damaged"),
            (4, "done", "damaged"),
            (5, "pending", r#"{"deferrals":1}"#),
            (6, "inflight", "{}"),
            (7, "pending", "{}"),
        ] {
            conn.execute(
                "INSERT INTO pending_actions(id,account_id,kind,state,payload,created_at)
                 VALUES(?1,1,'move',?2,?3,0)",
                rusqlite::params![id, state, payload],
            )
            .unwrap();
        }
        run(&mut conn).unwrap();
        for id in [1, 2] {
            let state: String = conn
                .query_row("SELECT state FROM pending_actions WHERE id=?1", [id], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(state, "failed");
        }
        assert!(!crate::db::repo::actions::try_cancel(&conn, 1).unwrap());
        let payloads = conn
            .prepare("SELECT payload FROM pending_actions ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            payloads,
            [
                "damaged",
                "damaged",
                "damaged",
                "damaged",
                r#"{"deferrals":1,"movePhase":"legacy"}"#,
                r#"{"movePhase":"legacy"}"#,
                "{}"
            ]
        );
    }

    #[test]
    fn interrupted_upgrade_holds_recovered_actions_without_a_dispatch_journal() {
        use crate::db::{repo::actions, testutil};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy.sqlite");
        let mut conn = Connection::open(&path).unwrap();
        run_through(&mut conn, 40);
        testutil::seed_account(&conn);
        let (_, draft) = testutil::seed_message(&conn, "sender@example.test", "draft", false);
        conn.execute("UPDATE messages SET is_draft = 1 WHERE id = ?1", [draft])
            .unwrap();
        let future_duplicate = actions::enqueue(
            &conn,
            1,
            "send",
            Some(draft),
            None,
            &serde_json::json!({"draftId": draft}),
            Some(crate::now_ms() + 86_400_000),
        )
        .unwrap();
        let send = actions::enqueue(
            &conn,
            1,
            "send",
            Some(draft),
            None,
            &serde_json::json!({"draftId": draft}),
            Some(100),
        )
        .unwrap();
        let moved = actions::enqueue(
            &conn, 1, "move", None, None,
            &serde_json::json!({"srcFolderId": 1, "targetFolderId": 2, "srcUid": 5, "srcUidValidity": 7}), None,
        ).unwrap();
        conn.execute(
            "UPDATE pending_actions SET state = 'inflight' WHERE id IN (?1, ?2)",
            [send, moved],
        )
        .unwrap();
        conn.execute(
            "UPDATE pending_actions SET state = 'pending', not_before = ?1 WHERE state = 'inflight'",
            [crate::now_ms()],
        ).unwrap();

        run_through(&mut conn, 41);
        drop(conn);
        let mut conn = Connection::open(&path).unwrap();
        run_through(&mut conn, 52);
        drop(conn);
        let mut conn = Connection::open(&path).unwrap();
        run(&mut conn).unwrap();

        let send_state = conn
            .query_row(
                "SELECT state, send_phase FROM pending_actions WHERE id = ?1",
                [send],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .unwrap();
        assert_eq!(send_state, ("failed".into(), Some("dispatching".into())));
        assert_eq!(
            actions::get(&conn, future_duplicate)
                .unwrap()
                .unwrap()
                .state,
            "cancelled"
        );
        let moved = actions::get(&conn, moved).unwrap().unwrap();
        assert_eq!(moved.payload["movePhase"], "legacy");
    }

    #[test]
    fn dispatch_migration_leaves_current_queue_entries_eligible() {
        use crate::db::{repo::actions, testutil};
        let mut conn = Connection::open_in_memory().unwrap();
        run_through(&mut conn, 52);
        testutil::seed_account(&conn);
        let (_, draft) = testutil::seed_message(&conn, "sender@example.test", "draft", false);
        conn.execute("UPDATE messages SET is_draft = 1 WHERE id = ?1", [draft])
            .unwrap();
        let (send, _, _) = actions::queue_send(&conn, draft, 100).unwrap();
        let moved = actions::enqueue(
            &conn, 1, "move", None, None,
            &serde_json::json!({"srcFolderId": 1, "targetFolderId": 2, "srcUid": 5, "srcUidValidity": 7}), None,
        ).unwrap();

        run(&mut conn).unwrap();

        assert_eq!(actions::get(&conn, send).unwrap().unwrap().state, "pending");
        assert!(
            actions::get(&conn, moved)
                .unwrap()
                .unwrap()
                .payload
                .get("movePhase")
                .is_none()
        );
    }

    #[test]
    fn migration_038_adds_carddav_storage_without_touching_contacts() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        run_through(&mut conn, 37);
        crate::db::testutil::seed_account(&conn);
        conn.execute(
            "INSERT INTO contacts (id, email, name, folded, send_count, recv_count, last_interacted)
             VALUES (1, 'bao@acme.com', 'Bao', 'bao bao@acme.com', 3, 1, 50)",
            [],
        )
        .unwrap();
        run(&mut conn).unwrap();

        let (name, book_name, sends): (String, Option<String>, i64) = conn
            .query_row(
                "SELECT name, book_name, send_count FROM contacts WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((name.as_str(), book_name, sends), ("Bao", None, 3));

        // The new tables cascade from the account down to card emails.
        conn.execute_batch(
            "INSERT INTO carddav_config (account_id, base_url) VALUES (1, 'https://dav.example.com/');
             INSERT INTO address_books (id, account_id, url) VALUES (5, 1, 'https://dav.example.com/ab/');
             INSERT INTO contact_cards (id, address_book_id, href) VALUES (7, 5, '/ab/a.vcf');
             INSERT INTO contact_card_emails (card_id, email, position) VALUES (7, 'bao@acme.com', 0);",
        )
        .unwrap();
        conn.execute("DELETE FROM accounts WHERE id = 1", [])
            .unwrap();
        for table in [
            "carddav_config",
            "address_books",
            "contact_cards",
            "contact_card_emails",
        ] {
            let n: i64 = conn
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 0, "{table} should cascade");
        }
    }

    #[test]
    fn migration_036_rewinds_scan_markers_to_saved_mail() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        run_through(&mut conn, 35);
        crate::db::testutil::seed_account(&conn);
        conn.execute_batch(
            "UPDATE accounts SET provider = 'microsoft' WHERE id = 1;
             INSERT INTO accounts (id, email, provider, auth_kind, username,
                 imap_host, imap_port, smtp_host, smtp_port, created_at)
             VALUES (2,'g@test.dev','gmail','oauth2','g','h',993,'h',587,0);
             -- 1: scanned past its newest saved message. 2: history walk in
             -- progress below its oldest saved message. 3: nothing saved.
             -- 4: up to date. 5: a Gmail folder, untouched.
             UPDATE folders SET last_seen_uid = 222, backfill_cursor = 1, backfill_done = 1
             WHERE id = 1;
             INSERT INTO folders (id, account_id, imap_name, last_seen_uid, backfill_cursor,
                                  backfill_done)
             VALUES (2,1,'Archive',90,40,0),
                    (3,1,'Sent Items',500,1,1),
                    (4,1,'Junk Email',30,1,1),
                    (5,2,'[Gmail]/All Mail',900,1,1);
             INSERT INTO messages (account_id, folder_id, uid, date) VALUES
                 (1,1,100,0),(1,1,120,0),
                 (1,2,60,0),(1,2,90,0),
                 (1,3,NULL,0),
                 (1,4,30,0),
                 (2,5,10,0);",
        )
        .unwrap();
        run(&mut conn).unwrap();
        let state =
            |id: i64| {
                conn.query_row(
                "SELECT last_seen_uid, backfill_cursor, backfill_done FROM folders WHERE id = ?1",
                params![id],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, bool>(2)?)),
            )
            .unwrap()
            };
        assert_eq!(state(1), (120, Some(1), true));
        assert_eq!(state(2), (90, Some(60), false));
        assert_eq!(state(3), (0, None, false));
        assert_eq!(state(4), (30, Some(1), true));
        assert_eq!(state(5), (900, Some(1), true));
    }

    #[test]
    fn migration_033_normalizes_strict_accounts_and_persists_repair_sources() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        run_through(&mut conn, 32);
        crate::db::testutil::seed_account(&conn);
        conn.execute(
            "UPDATE accounts SET imap_host='imap.gmail.com' WHERE id=1",
            [],
        )
        .unwrap();
        conn.execute_batch(
            "INSERT INTO folders(id,account_id,imap_name,role,role_source,uidvalidity,last_seen_uid)
             VALUES (7,1,'Trash','trash','name',42,123),
                    (8,1,'Deleted Items','trash','legacy',43,124),
                    (9,1,'[Gmail]/Bin','trash','gmail_name',44,125),
                    (10,1,'Server Bin','trash','special_use',45,126),
                    (11,1,'[Gmail]/Sent Mail','sent','gmail_name',46,127);",
        ).unwrap();
        run(&mut conn).unwrap();
        run(&mut conn).unwrap();
        for id in [7, 8, 9] {
            let folder = crate::db::repo::folders::get(&conn, id).unwrap().unwrap();
            assert!(folder.role.is_none());
            assert_eq!(folder.uidvalidity, Some(35 + id));
            assert_eq!(folder.last_seen_uid, 116 + id);
            assert_eq!(
                conn.query_row(
                    "SELECT role FROM folder_role_repairs WHERE folder_id=?1",
                    [id],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
                "trash"
            );
        }
        assert_eq!(
            crate::db::repo::folders::by_role(&conn, 1, "trash")
                .unwrap()
                .unwrap()
                .id,
            10
        );
        assert_eq!(
            crate::db::repo::folders::by_role(&conn, 1, "sent")
                .unwrap()
                .unwrap()
                .id,
            11
        );
        assert_eq!(
            conn.query_row("SELECT count(*) FROM folder_role_repairs", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            3
        );
    }

    #[test]
    fn migration_035_restores_non_trash_roles_only_when_still_unassigned() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        run_through(&mut conn, 34);
        crate::db::testutil::seed_account(&conn);
        conn.execute_batch(
            "INSERT INTO folders(id,account_id,imap_name,role,role_source)
             VALUES (10,1,'Sent',NULL,'legacy'),
                    (11,1,'Trash',NULL,'legacy'),
                    (12,1,'Drafts','archive','special_use'),
                    (13,1,'Archive',NULL,'legacy'),
                    (14,1,'Spam',NULL,'legacy');
             INSERT INTO folder_role_repairs(folder_id,role,completed)
             VALUES (10,'sent',1),(11,'trash',0),(12,'drafts',1),
                    (13,'archive',0),(14,'spam',1);",
        )
        .unwrap();
        run(&mut conn).unwrap();
        for (id, expected) in [
            (10, Some("sent")),
            (11, None),
            (12, Some("archive")),
            (13, Some("archive")),
            (14, Some("spam")),
        ] {
            assert_eq!(
                crate::db::repo::folders::get(&conn, id)
                    .unwrap()
                    .unwrap()
                    .role
                    .as_deref(),
                expected
            );
        }
        assert_eq!(
            conn.query_row(
                "SELECT role || ':' || completed FROM folder_role_repairs WHERE folder_id=11",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "trash:0"
        );
        assert_eq!(
            conn.query_row("SELECT count(*) FROM folder_role_repairs", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            5
        );
        run(&mut conn).unwrap();
        assert_eq!(
            crate::db::repo::folders::get(&conn, 10)
                .unwrap()
                .unwrap()
                .role
                .as_deref(),
            Some("sent")
        );
    }

    #[test]
    fn migration_033_rolls_back_schema_and_version_if_normalization_fails() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_through(&mut conn, 32);
        crate::db::testutil::seed_account(&conn);
        conn.execute_batch(
            "UPDATE accounts SET provider='gmail' WHERE id=1;
             INSERT INTO folders(account_id,imap_name,role,role_source)
             VALUES (1,'Trash','trash','name'), (1,'Server Bin','trash','special_use');
             CREATE TRIGGER reject_role_update BEFORE UPDATE OF role ON folders
             BEGIN SELECT RAISE(ABORT, 'fixture rejects normalization'); END;",
        )
        .unwrap();
        assert!(run(&mut conn).is_err());
        assert_eq!(
            conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            32
        );
        assert!(
            !conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='folder_role_repairs')",
                    [],
                    |r| r.get::<_, bool>(0)
                )
                .unwrap()
        );
        assert_eq!(
            conn.query_row(
                "SELECT role FROM folders WHERE imap_name='Trash'",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "trash"
        );
        conn.execute_batch("DROP TRIGGER reject_role_update")
            .unwrap();
        run(&mut conn).unwrap();
        assert_eq!(
            conn.query_row("SELECT count(*) FROM folder_role_repairs", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }

    #[test]
    fn migration_031_upgrades_applied_v1_without_losing_pending_delete() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_through(&mut conn, 30);
        crate::db::testutil::seed_account(&conn);
        let (_, mid) = crate::db::testutil::seed_message(&conn, "old@test", "legacy", false);
        conn.execute(
            "INSERT INTO trash_identity_recovery(message_id) VALUES(?1)",
            [mid],
        )
        .unwrap();
        conn.execute("UPDATE messages SET uid=NULL WHERE id=?1", [mid])
            .unwrap();
        conn.execute("INSERT INTO pending_actions(account_id,message_id,kind,payload,created_at) VALUES(1,?1,'delete_permanently','{}',0)", [mid]).unwrap();
        run(&mut conn).unwrap();
        run(&mut conn).unwrap();
        assert_eq!(
            conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            MIGRATIONS.len() as i64
        );
        assert!(!conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='trash_identity_recovery')", [], |r| r.get::<_, bool>(0)).unwrap());
        assert!(!conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='idx_actions_permanent_delete_identity')", [], |r| r.get::<_, bool>(0)).unwrap());
        assert_eq!(
            conn.query_row("SELECT count(*) FROM messages WHERE id=?1", [mid], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            conn.query_row("SELECT count(*) FROM visible_messages", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        conn.execute("UPDATE pending_actions SET state='failed'", [])
            .unwrap();
        assert_eq!(
            conn.query_row("SELECT count(*) FROM visible_messages", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }

    #[test]
    fn migration_029_keeps_legacy_role_evidence_unknown() {
        let mut c = Connection::open_in_memory().unwrap();
        run_through(&mut c, 28);
        crate::db::testutil::seed_account(&c);
        c.execute("UPDATE accounts SET provider='gmail' WHERE id=1", [])
            .unwrap();
        c.execute_batch(
            "INSERT INTO folders(id,account_id,imap_name,role,uidvalidity,last_seen_uid)
            VALUES (7,1,'Deleted Items','trash',42,123),
                   (11,1,'Trash','trash',43,124),
                   (13,1,'[Gmail]/Th&APk-ng r&AOE-c','trash',44,125);",
        )
        .unwrap();
        run(&mut c).unwrap();
        let inbox = crate::db::repo::folders::get(&c, 1).unwrap().unwrap();
        assert_eq!(
            inbox.role_source,
            crate::db::repo::folders::RoleSource::Inbox
        );
        for (id, generation, last_uid) in [(7, 42, 123), (11, 43, 124), (13, 44, 125)] {
            let folder = crate::db::repo::folders::get(&c, id).unwrap().unwrap();
            assert_eq!(folder.role.as_deref(), Some("trash"));
            assert_eq!(
                folder.role_source,
                crate::db::repo::folders::RoleSource::Legacy
            );
            assert_eq!(
                (folder.uidvalidity, folder.last_seen_uid),
                (Some(generation), last_uid)
            );
            assert!(!crate::db::repo::folders::is_permanent_delete_trash(&c, id).unwrap());
        }
        assert_eq!(
            crate::db::repo::folders::by_role(&c, 1, "trash")
                .unwrap()
                .unwrap()
                .id,
            13
        );
    }

    #[test]
    fn migration_012_is_additive_and_preserves_legacy_cache_fields() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        run_through(&mut conn, 11);
        conn.execute(
            "INSERT INTO accounts (id, email, provider, auth_kind, username,
             imap_host, imap_port, smtp_host, smtp_port, created_at)
             VALUES (1, 'me@test.dev', 'imap', 'password', 'me', 'h', 993, 'h', 587, 0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO folders (id, account_id, imap_name, role)
             VALUES (1, 1, 'INBOX', 'inbox')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO threads (id, account_id, subject_norm) VALUES (1, 1, 'legacy')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages (
               id, account_id, thread_id, folder_id, uid, subject, date, raw_path, body_state
             ) VALUES (1, 1, 1, 1, 7, 'Legacy', 1, '/cache/legacy.eml', 'cached')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO attachments (
               id, message_id, part_id, filename, file_path
             ) VALUES (1, 1, 'legacy-2', 'report.pdf', '/cache/report.pdf')",
            [],
        )
        .unwrap();

        let tx = conn.transaction().unwrap();
        tx.execute_batch(MIGRATIONS[11]).unwrap();
        tx.pragma_update(None, "user_version", 12).unwrap();
        tx.commit().unwrap();
        assert_eq!(
            conn.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            12
        );
        let message_columns: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name = 'mime_plan_json'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let attachment_columns: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('attachments') WHERE name = 'imap_section'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!((message_columns, attachment_columns), (1, 1));

        let legacy: (String, String, String) = conn
            .query_row(
                "SELECT m.raw_path, a.part_id, a.file_path
                 FROM messages m JOIN attachments a ON a.message_id = m.id
                 WHERE m.id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            legacy,
            (
                "/cache/legacy.eml".into(),
                "legacy-2".into(),
                "/cache/report.pdf".into()
            )
        );

        conn.execute("UPDATE attachments SET imap_section = '2' WHERE id = 1", [])
            .unwrap();
        let duplicate = conn.execute(
            "INSERT INTO attachments (message_id, part_id, imap_section) VALUES (1, 'new', '2')",
            params![],
        );
        assert!(
            duplicate.is_err(),
            "IMAP section must be unique per message"
        );
    }

    #[test]
    fn migration_013_rebuilds_fts_with_real_delete_support() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        run_through(&mut conn, 12);
        conn.execute(
            "INSERT INTO accounts (id, email, provider, auth_kind, username,
             imap_host, imap_port, smtp_host, smtp_port, created_at)
             VALUES (1, 'me@test.dev', 'imap', 'password', 'me', 'h', 993, 'h', 587, 0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO folders (id, account_id, imap_name, role)
             VALUES (1, 1, 'INBOX', 'inbox')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO threads (id, account_id, subject_norm) VALUES (1, 1, 'legacy')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages (
               id, account_id, thread_id, folder_id, uid, subject, from_addr,
               to_json, cc_json, date, snippet
             ) VALUES (
               1, 1, 1, 1, 7, 'Legacy', 'sender@test.dev', '[]', '[]', 1,
               'rebuiltuniqueterm'
             )",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages_fts (rowid, subject, from_text, to_text, body)
             VALUES (1, 'Legacy', 'sender@test.dev', '', 'staleuniqueterm')",
            [],
        )
        .unwrap();

        run(&mut conn).unwrap();
        let matches = |term: &str| {
            conn.query_row(
                "SELECT COUNT(*) FROM messages_fts WHERE messages_fts MATCH ?1",
                params![term],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
        };
        assert_eq!(matches("staleuniqueterm"), 0);
        assert_eq!(matches("rebuiltuniqueterm"), 1);
        conn.execute("DELETE FROM messages_fts WHERE rowid = 1", [])
            .unwrap();
        assert_eq!(matches("rebuiltuniqueterm"), 0);
    }

    #[test]
    fn migration_015_adds_local_automation_annotations() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        run_through(&mut conn, 14);
        run(&mut conn).unwrap();
        let columns: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('messages')
                 WHERE name IN ('local_subject_prefix', 'local_body_note')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(columns, 2);
    }

    #[test]
    fn migration_022_counts_mail_sent_from_comail() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        run_through(&mut conn, 21);
        conn.execute_batch(
            "INSERT INTO accounts (id, email, provider, auth_kind, username,
               imap_host, imap_port, smtp_host, smtp_port, created_at)
             VALUES (1, 'me@test.dev', 'imap', 'password', 'me', 'h', 993, 'h', 587, 0);
             INSERT INTO threads (id, account_id, subject_norm) VALUES (1, 1, 's');
             INSERT INTO contacts (id, email, name, send_count, recv_count, last_interacted)
             VALUES (1, 'bao@acme.com', 'Bao', 0, 4, 10);
             INSERT INTO contact_accounts (contact_id, account_id, send_count, recv_count, last_interacted)
             VALUES (1, 1, 0, 4, 10);
             -- two sends to bao (one via bcc), one to a never-harvested address,
             -- and an unsent draft that must not count.
             INSERT INTO messages (id, account_id, thread_id, subject, date, is_outgoing, is_draft, to_json, bcc_json)
             VALUES (1, 1, 1, 's', 100, 1, 0, '[{\"email\":\"Bao@acme.com\"}]', '[]'),
                    (2, 1, 1, 's', 200, 1, 0, '[{\"name\":\"Kim\",\"email\":\"kim@acme.com\"}]',
                                             '[{\"email\":\"bao@acme.com\"}]'),
                    (3, 1, 1, 's', 300, 1, 1, '[{\"email\":\"bao@acme.com\"}]', '[]');",
        )
        .unwrap();
        let tx = conn.transaction().unwrap();
        tx.execute_batch(MIGRATIONS[21]).unwrap();
        tx.commit().unwrap();

        let row = |sql: &str| -> (i64, i64, i64) {
            conn.query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
        };
        assert_eq!(
            row(
                "SELECT send_count, recv_count, last_interacted FROM contacts WHERE email = 'bao@acme.com'"
            ),
            (2, 4, 200)
        );
        assert_eq!(
            row(
                "SELECT send_count, recv_count, last_interacted FROM contact_accounts WHERE contact_id = 1"
            ),
            (2, 4, 200)
        );
        assert_eq!(
            row("SELECT ca.send_count, ca.recv_count, ca.last_interacted
                 FROM contacts c JOIN contact_accounts ca ON ca.contact_id = c.id
                 WHERE c.email = 'kim@acme.com' AND c.name = 'Kim'"),
            (1, 0, 200)
        );
    }
}
