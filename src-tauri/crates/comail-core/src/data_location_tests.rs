use super::*;
use tempfile::TempDir;

/// A default folder with a little comail data in it, plus the files that
/// always stay in the default folder and one file comail doesn't own.
fn seed_data(dir: &Path) {
    fs::create_dir_all(dir.join("mail/1")).unwrap();
    fs::create_dir_all(dir.join("attachments/1/decoded/7")).unwrap();
    fs::create_dir_all(dir.join("draft_attachments/abc")).unwrap();
    fs::create_dir_all(dir.join("logs")).unwrap();
    fs::write(dir.join("mail/1/42-x.eml"), b"Subject: hi\r\n\r\nbody").unwrap();
    fs::write(
        dir.join("attachments/1/decoded/7/report.pdf"),
        vec![7u8; 300_000],
    )
    .unwrap();
    fs::write(dir.join("draft_attachments/abc/notes.txt"), b"staged").unwrap();
    fs::write(dir.join("logs/comail.log"), b"log line").unwrap();
    fs::write(dir.join("keyring.lock"), b"").unwrap();
    fs::write(dir.join("not-ours.txt"), b"user file").unwrap();
    let conn = rusqlite::Connection::open(dir.join(DB_FILE)).unwrap();
    conn.pragma_update(None, "journal_mode", "WAL").unwrap();
    conn.execute_batch("CREATE TABLE t (v TEXT); INSERT INTO t VALUES ('a'), ('b'), ('c');")
        .unwrap();
}

fn rows(db: &Path) -> i64 {
    let conn = rusqlite::Connection::open(db).unwrap();
    conn.query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0))
        .unwrap()
}

fn schedule(default: &Path, to: Option<&Path>, mode: MoveMode, delete_old: bool) {
    write_pointer(
        default,
        &Pointer {
            data_dir: read_pointer(default).unwrap().data_dir,
            pending_move: Some(PendingMove {
                to: to.map(Path::to_path_buf),
                mode,
                delete_old,
            }),
        },
    )
    .unwrap();
}

// ---- pointer --------------------------------------------------------------

#[test]
fn missing_pointer_means_default_and_default_pointer_removes_file() {
    let root = TempDir::new().unwrap();
    assert_eq!(read_pointer(root.path()).unwrap(), Pointer::default());

    let pointer = Pointer {
        data_dir: Some(root.path().join("elsewhere")),
        pending_move: Some(PendingMove {
            to: None,
            mode: MoveMode::Copy,
            delete_old: true,
        }),
    };
    write_pointer(root.path(), &pointer).unwrap();
    assert_eq!(read_pointer(root.path()).unwrap(), pointer);
    assert!(!root.path().join(format!("{POINTER_FILE}.tmp")).exists());

    write_pointer(root.path(), &Pointer::default()).unwrap();
    assert!(!root.path().join(POINTER_FILE).exists());
}

#[test]
fn damaged_pointer_falls_back_to_default_and_is_kept() {
    let root = TempDir::new().unwrap();
    fs::write(root.path().join(POINTER_FILE), b"{not json").unwrap();
    let (paths, report) = resolve_at_startup(root.path());
    assert_eq!(paths.data_dir, root.path());
    assert!(matches!(
        report.notice,
        Some(Notice::PointerUnreadable { .. })
    ));
    assert!(report.fell_back());
    // Left for the user (or "Reset") to fix; never silently overwritten.
    assert_eq!(
        fs::read(root.path().join(POINTER_FILE)).unwrap(),
        b"{not json"
    );
}

#[test]
fn resolves_default_and_custom_folders() {
    let root = TempDir::new().unwrap();
    let default = root.path().join("default");
    let custom = root.path().join("custom");
    fs::create_dir_all(&default).unwrap();
    let (paths, report) = resolve_at_startup(&default);
    assert_eq!(paths.data_dir, default);
    assert_eq!(report.notice, None);

    seed_data(&custom);
    write_pointer(
        &default,
        &Pointer {
            data_dir: Some(custom.clone()),
            pending_move: None,
        },
    )
    .unwrap();
    let (paths, report) = resolve_at_startup(&default);
    assert_eq!(paths.data_dir, custom);
    assert_eq!(report.configured_dir.as_deref(), Some(custom.as_path()));
    assert_eq!(report.notice, None);
}

#[test]
fn missing_custom_folder_falls_back_without_creating_it() {
    let root = TempDir::new().unwrap();
    let default = root.path().join("default");
    seed_data(&default);
    let gone = root.path().join("unplugged-drive/comail");
    write_pointer(
        &default,
        &Pointer {
            data_dir: Some(gone.clone()),
            pending_move: None,
        },
    )
    .unwrap();

    let (paths, report) = resolve_at_startup(&default);
    assert_eq!(paths.data_dir, default, "uses the default folder's data");
    match report.notice {
        Some(Notice::Unavailable { configured, .. }) => assert_eq!(configured, gone),
        other => panic!("unexpected notice {other:?}"),
    }
    assert!(!gone.exists(), "never creates an empty mailbox there");
    assert_eq!(
        read_pointer(&default).unwrap().data_dir,
        Some(gone),
        "the pointer survives so the folder is used again once it's back"
    );
}

#[test]
fn custom_folder_without_a_database_is_unavailable() {
    let root = TempDir::new().unwrap();
    let default = root.path().join("default");
    let custom = root.path().join("custom");
    fs::create_dir_all(&default).unwrap();
    fs::create_dir_all(custom.join("mail")).unwrap();
    write_pointer(
        &default,
        &Pointer {
            data_dir: Some(custom.clone()),
            pending_move: Some(PendingMove {
                to: None,
                mode: MoveMode::Copy,
                delete_old: true,
            }),
        },
    )
    .unwrap();
    let (paths, report) = resolve_at_startup(&default);
    assert_eq!(paths.data_dir, default);
    assert!(matches!(report.notice, Some(Notice::Unavailable { .. })));
    // The move can't run from unreachable data, and isn't retried forever.
    assert_eq!(read_pointer(&default).unwrap().pending_move, None);
    assert!(custom.join("mail").is_dir());
}

// ---- moves ----------------------------------------------------------------

#[test]
fn pending_copy_moves_verifies_switches_then_removes_old_copy() {
    let root = TempDir::new().unwrap();
    let default = root.path().join("default");
    let target = root.path().join("big-drive/comail");
    seed_data(&default);
    fs::create_dir_all(&target).unwrap();
    let eml = fs::read(default.join("mail/1/42-x.eml")).unwrap();
    schedule(&default, Some(target.as_path()), MoveMode::Copy, true);

    let (paths, report) = resolve_at_startup(&default);
    assert_eq!(paths.data_dir, target);
    match &report.notice {
        Some(Notice::Moved {
            from,
            to,
            old_removed,
            cleanup_error,
        }) => {
            assert_eq!((from, to), (&default, &target));
            assert!(*old_removed);
            assert_eq!(*cleanup_error, None);
        }
        other => panic!("unexpected notice {other:?}"),
    }
    let pointer = read_pointer(&default).unwrap();
    assert_eq!(pointer.data_dir.as_deref(), Some(target.as_path()));
    assert_eq!(pointer.pending_move, None);

    assert_eq!(rows(&target.join(DB_FILE)), 3);
    assert_eq!(fs::read(target.join("mail/1/42-x.eml")).unwrap(), eml);
    assert_eq!(
        fs::read(target.join("attachments/1/decoded/7/report.pdf"))
            .unwrap()
            .len(),
        300_000
    );
    assert!(target.join("draft_attachments/abc/notes.txt").is_file());
    assert!(!target.join(INCOMPLETE_MARKER).exists());
    assert!(
        !target.join("logs").exists(),
        "logs stay in the default folder"
    );

    // Old copy gone, but only what comail owns.
    for name in ["comail.db", "mail", "attachments", "draft_attachments"] {
        assert!(!default.join(name).exists(), "{name} should be removed");
    }
    for name in [
        "logs/comail.log",
        "keyring.lock",
        "not-ours.txt",
        POINTER_FILE,
    ] {
        assert!(default.join(name).exists(), "{name} must stay");
    }

    // Next launch: stays put, nothing to report.
    let (paths, report) = resolve_at_startup(&default);
    assert_eq!(paths.data_dir, target);
    assert_eq!(report.notice, None);
}

#[test]
fn move_can_keep_the_old_copy_and_move_back_to_default() {
    let root = TempDir::new().unwrap();
    let default = root.path().join("default");
    let target = root.path().join("elsewhere");
    seed_data(&default);
    fs::create_dir_all(&target).unwrap();
    schedule(&default, Some(target.as_path()), MoveMode::Copy, false);
    let (_, report) = resolve_at_startup(&default);
    assert!(matches!(
        report.notice,
        Some(Notice::Moved {
            old_removed: false,
            ..
        })
    ));
    assert_eq!(rows(&default.join(DB_FILE)), 3, "old copy kept");

    // Back to default: the old copy there is comail data, so it can only be
    // switched to, not overwritten.
    let check = check_target(&default, &target, None).unwrap();
    assert_eq!(check.mode, MoveMode::UseExisting);
    remove_data_entries(&default).unwrap();
    let check = check_target(&default, &target, None).unwrap();
    assert_eq!((check.mode, check.is_default), (MoveMode::Copy, true));

    schedule(&default, None, MoveMode::Copy, true);
    let (paths, report) = resolve_at_startup(&default);
    assert_eq!(paths.data_dir, default);
    assert!(matches!(report.notice, Some(Notice::Moved { .. })));
    assert!(
        !default.join(POINTER_FILE).exists(),
        "default needs no pointer"
    );
    assert_eq!(rows(&default.join(DB_FILE)), 3);
    assert!(!target.join(DB_FILE).exists());
    assert!(target.is_dir(), "the user's folder itself is left in place");
}

#[test]
fn switching_to_existing_data_copies_and_deletes_nothing() {
    let root = TempDir::new().unwrap();
    let default = root.path().join("default");
    let other = root.path().join("synced/comail");
    seed_data(&default);
    seed_data(&other);
    let conn = rusqlite::Connection::open(other.join(DB_FILE)).unwrap();
    conn.execute("INSERT INTO t VALUES ('d')", []).unwrap();
    drop(conn);
    schedule(&default, Some(other.as_path()), MoveMode::UseExisting, true);

    let (paths, report) = resolve_at_startup(&default);
    assert_eq!(paths.data_dir, other);
    assert!(matches!(
        report.notice,
        Some(Notice::SwitchedToExisting { .. })
    ));
    assert_eq!(rows(&other.join(DB_FILE)), 4);
    assert_eq!(rows(&default.join(DB_FILE)), 3, "previous data untouched");
}

#[test]
fn failed_copy_keeps_the_old_folder_and_leaves_destination_files_alone() {
    let root = TempDir::new().unwrap();
    let default = root.path().join("default");
    let target = root.path().join("busy");
    seed_data(&default);
    // Something already sits where the copy would write.
    fs::create_dir_all(target.join("mail")).unwrap();
    fs::write(target.join("mail/keep.txt"), b"precious").unwrap();
    schedule(&default, Some(target.as_path()), MoveMode::Copy, true);

    let (paths, report) = resolve_at_startup(&default);
    assert_eq!(paths.data_dir, default);
    assert!(matches!(report.notice, Some(Notice::MoveFailed { .. })));
    assert_eq!(read_pointer(&default).unwrap(), Pointer::default());
    assert_eq!(fs::read(target.join("mail/keep.txt")).unwrap(), b"precious");
    assert!(!target.join(DB_FILE).exists());
    assert_eq!(rows(&default.join(DB_FILE)), 3);
}

#[cfg(unix)]
#[test]
fn copy_error_midway_removes_the_partial_copy() {
    use std::os::unix::fs::PermissionsExt;
    let root = TempDir::new().unwrap();
    let source = root.path().join("source");
    let target = root.path().join("target");
    seed_data(&source);
    let locked = source.join("mail/1/unreadable.eml");
    fs::write(&locked, b"x").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::open(&locked).is_ok() {
        return; // running as root: permissions can't make it fail
    }

    assert!(copy_data(&source, &target).is_err());
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(!has_data_entries(&target), "partial copy removed");
    assert!(!target.join(INCOMPLETE_MARKER).exists());
    assert_eq!(rows(&source.join(DB_FILE)), 3, "source untouched");
    assert!(source.join("mail/1/42-x.eml").is_file());
}

#[test]
fn interrupted_copy_is_cleared_and_retried() {
    let root = TempDir::new().unwrap();
    let source = root.path().join("source");
    let target = root.path().join("target");
    seed_data(&source);
    // A previous launch died mid-copy.
    fs::create_dir_all(target.join("mail/1")).unwrap();
    fs::write(target.join("mail/1/half.eml"), b"trunc").unwrap();
    fs::write(target.join(DB_FILE), b"partial").unwrap();
    fs::write(target.join(INCOMPLETE_MARKER), b"").unwrap();
    assert_eq!(inspect(&target).unwrap(), FolderState::IncompleteMove);
    assert!(check_usable(&target).is_err(), "never run from a half copy");

    let stats = copy_data(&source, &target).unwrap();
    assert_eq!(stats, data_usage(&source));
    assert!(!target.join("mail/1/half.eml").exists());
    assert_eq!(rows(&target.join(DB_FILE)), 3);
    assert_eq!(inspect(&target).unwrap(), FolderState::ComailData);
}

#[test]
fn verify_catches_differences() {
    let root = TempDir::new().unwrap();
    let (a, b) = (root.path().join("a"), root.path().join("b"));
    fs::create_dir_all(a.join("sub")).unwrap();
    fs::write(a.join("sub/f"), vec![1u8; (1 << 20) + 5]).unwrap();
    let mut stats = CopyStats::default();
    copy_tree(&a, &b, Path::new("a"), &mut stats).unwrap();
    let mut verified = CopyStats::default();
    verify_tree(&a, &b, &mut verified).unwrap();
    assert_eq!(stats, verified);

    // Same size, one byte different past the first chunk.
    let mut bytes = fs::read(b.join("sub/f")).unwrap();
    bytes[(1 << 20) + 2] = 9;
    fs::write(b.join("sub/f"), bytes).unwrap();
    assert!(verify_tree(&a, &b, &mut CopyStats::default()).is_err());

    fs::remove_file(b.join("sub/f")).unwrap();
    assert!(verify_tree(&a, &b, &mut CopyStats::default()).is_err());
}

// ---- choosing a destination ----------------------------------------------

#[test]
fn check_target_rules() {
    let root = TempDir::new().unwrap();
    let default = root.path().join("default");
    seed_data(&default);

    let empty = root.path().join("empty");
    fs::create_dir_all(&empty).unwrap();
    fs::write(empty.join(".DS_Store"), b"").unwrap();
    let check = check_target(&default, &default, Some(empty.as_path())).unwrap();
    assert_eq!(
        check,
        TargetCheck {
            target: empty.clone(),
            is_default: false,
            mode: MoveMode::Copy
        }
    );

    // A folder with the user's own files gets a comail subfolder.
    let docs = root.path().join("docs");
    fs::create_dir_all(&docs).unwrap();
    fs::write(docs.join("cv.pdf"), b"").unwrap();
    let check = check_target(&default, &default, Some(docs.as_path())).unwrap();
    assert_eq!(check.target, docs.join("comail"));
    assert_eq!(check.mode, MoveMode::Copy);
    assert!(!docs.join("comail").exists(), "checking creates nothing");
    // Scheduling passes the suggested subfolder back; it doesn't exist yet.
    let again = check_target(&default, &default, Some(check.target.as_path())).unwrap();
    assert_eq!(again, check);
    fs::create_dir_all(docs.join("comail")).unwrap();
    fs::write(docs.join("comail/other"), b"").unwrap();
    assert_eq!(
        check_target(&default, &default, Some(docs.as_path())),
        Err(TargetError::NotEmpty)
    );

    // A previous comail data folder is switched to.
    let previous = root.path().join("previous");
    seed_data(&previous);
    assert_eq!(
        check_target(&default, &default, Some(previous.as_path()))
            .unwrap()
            .mode,
        MoveMode::UseExisting
    );

    assert_eq!(
        check_target(&default, &default, Some(default.as_path())),
        Err(TargetError::SameFolder)
    );
    assert_eq!(
        check_target(&default, &default, None),
        Err(TargetError::SameFolder)
    );
    let inside = default.join("mail");
    assert_eq!(
        check_target(&default, &default, Some(inside.as_path()))
            .unwrap_err()
            .code(),
        "data_location_nested"
    );
    assert_eq!(
        check_target(&default, &default, Some(Path::new("relative/dir"))),
        Err(TargetError::NotAbsolute)
    );
    assert_eq!(
        check_target(
            &default,
            &default,
            Some(root.path().join("nope/deeper").as_path())
        ),
        Err(TargetError::Missing)
    );
}

#[test]
fn schedule_and_cancel_round_trip() {
    let root = TempDir::new().unwrap();
    let default = root.path().join("default");
    let target = root.path().join("target");
    seed_data(&default);
    fs::create_dir_all(&target).unwrap();
    let (_, report) = resolve_at_startup(&default);

    let pending = schedule_move(&report, Some(target.as_path()), true).unwrap();
    assert_eq!(
        pending,
        PendingMove {
            to: Some(target.clone()),
            mode: MoveMode::Copy,
            delete_old: true
        }
    );
    assert_eq!(read_pointer(&default).unwrap().pending_move, Some(pending));
    cancel_move(&default).unwrap();
    assert_eq!(read_pointer(&default).unwrap(), Pointer::default());

    // While running from a fallback, moving is refused; forgetting works.
    let fallback = LocationReport {
        notice: Some(Notice::Unavailable {
            configured: target.clone(),
            reason: "gone".into(),
        }),
        ..report
    };
    assert!(schedule_move(&fallback, Some(target.as_path()), true).is_err());
    write_pointer(
        &default,
        &Pointer {
            data_dir: Some(target),
            pending_move: None,
        },
    )
    .unwrap();
    forget_custom(&default).unwrap();
    assert_eq!(read_pointer(&default).unwrap(), Pointer::default());
}

// ---- stored paths ---------------------------------------------------------

fn path_db() -> rusqlite::Connection {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE app_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE messages (id INTEGER PRIMARY KEY, raw_path TEXT);
         CREATE TABLE attachments (id INTEGER PRIMARY KEY, file_path TEXT);
         CREATE TABLE draft_attachments (id INTEGER PRIMARY KEY, file_path TEXT NOT NULL);",
    )
    .unwrap();
    conn
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

#[test]
fn stored_paths_follow_the_data_folder() {
    let root = TempDir::new().unwrap();
    let old = root.path().join("old");
    let new = root.path().join("new");
    fs::create_dir_all(&old).unwrap();
    fs::create_dir_all(&new).unwrap();
    let old_canon = fs::canonicalize(&old).unwrap();
    let new_canon = fs::canonicalize(&new).unwrap();
    let sibling = root.path().join("old2/mail/1/x.eml");

    let mut conn = path_db();
    conn.execute(
        "INSERT INTO messages (id, raw_path) VALUES (1, ?1), (2, ?2), (3, NULL)",
        [s(&old.join("mail/1/a.eml")), s(&sibling)],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO attachments (id, file_path) VALUES (1, ?1)",
        [s(&old.join("attachments/1/decoded/9/r.pdf"))],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO draft_attachments (id, file_path) VALUES (1, ?1)",
        [s(&old_canon.join("draft_attachments/t/n.txt"))],
    )
    .unwrap();

    // First run only records where the paths were written.
    assert_eq!(rebase_stored_paths(&mut conn, &old).unwrap(), 0);
    assert_eq!(rebase_stored_paths(&mut conn, &old).unwrap(), 0);

    let changed = rebase_stored_paths(&mut conn, &new).unwrap();
    let get = |sql: &str| -> Option<String> { conn.query_row(sql, [], |r| r.get(0)).unwrap() };
    assert_eq!(
        get("SELECT raw_path FROM messages WHERE id = 1"),
        Some(s(&new.join("mail/1/a.eml")))
    );
    assert_eq!(
        get("SELECT raw_path FROM messages WHERE id = 2"),
        Some(s(&sibling))
    );
    assert_eq!(get("SELECT raw_path FROM messages WHERE id = 3"), None);
    assert_eq!(
        get("SELECT file_path FROM attachments WHERE id = 1"),
        Some(s(&new.join("attachments/1/decoded/9/r.pdf")))
    );
    assert_eq!(
        get("SELECT file_path FROM draft_attachments WHERE id = 1"),
        Some(s(&new_canon.join("draft_attachments/t/n.txt")))
    );
    assert_eq!(changed, 3);
    assert_eq!(rebase_stored_paths(&mut conn, &new).unwrap(), 0);
}

#[test]
fn rebase_runs_against_the_real_schema() {
    let root = TempDir::new().unwrap();
    let (a, b) = (root.path().join("a"), root.path().join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    let db = a.join(DB_FILE);
    drop(crate::db::Db::open(&db).unwrap());
    let mut conn = rusqlite::Connection::open(&db).unwrap();
    assert_eq!(rebase_stored_paths(&mut conn, &a).unwrap(), 0);
    assert_eq!(rebase_stored_paths(&mut conn, &b).unwrap(), 0);
}

// ---- changing over to a server --------------------------------------------

/// The old data (three rows) and the new copy (one row) beside it.
fn seed_swap(root: &Path) -> (PathBuf, PathBuf) {
    seed_data(root);
    let staging = root.join(".server-copy");
    fs::create_dir_all(staging.join("draft_attachments/new")).unwrap();
    fs::write(staging.join("draft_attachments/new/a.txt"), b"new").unwrap();
    let conn = rusqlite::Connection::open(staging.join(DB_FILE)).unwrap();
    conn.pragma_update(None, "journal_mode", "WAL").unwrap();
    conn.execute_batch("CREATE TABLE t (v TEXT); INSERT INTO t VALUES ('new');")
        .unwrap();
    (staging, root.join("backup"))
}

fn assert_swapped(root: &Path, staging: &Path, backup: &Path) {
    assert_eq!(rows(&root.join(DB_FILE)), 1);
    assert_eq!(rows(&backup.join(DB_FILE)), 3);
    assert!(root.join("draft_attachments/new/a.txt").is_file());
    assert!(!root.join("draft_attachments/abc").exists());
    assert!(backup.join("draft_attachments/abc/notes.txt").is_file());
    assert!(backup.join("mail/1/42-x.eml").is_file());
    assert!(!root.join("mail").exists());
    assert!(!staging.exists());
    assert!(!root.join(SWAP_FILE).exists());
    // Not part of a mailbox.
    assert!(root.join("not-ours.txt").is_file());
    assert!(root.join("logs/comail.log").is_file());
}

#[test]
fn a_new_copy_takes_the_old_datas_place() {
    let root = TempDir::new().unwrap();
    let (staging, backup) = seed_swap(root.path());
    swap(root.path(), &staging, &backup).unwrap();
    assert_swapped(root.path(), &staging, &backup);
    // Nothing is left to finish, and an existing backup is never written into.
    finish_swap(root.path()).unwrap();
    assert!(swap(root.path(), &staging, &backup).is_err());
    assert_swapped(root.path(), &staging, &backup);
}

/// However many files had been moved when the computer went off, the next start
/// completes it, and no database meets another one's files.
#[test]
fn an_interrupted_exchange_is_completed_wherever_it_stopped() {
    let entries: Vec<&str> = swapped().collect();
    for cleared in [false, true] {
        for done in 0..=entries.len() {
            let root = TempDir::new().unwrap();
            let (staging, backup) = seed_swap(root.path());
            checkpoint(&staging.join(DB_FILE)).unwrap();
            checkpoint(&root.path().join(DB_FILE)).unwrap();
            fs::create_dir_all(&backup).unwrap();
            let shift = |from: &Path, to: &Path, names: &[&str]| {
                for name in names {
                    if from.join(name).exists() {
                        fs::rename(from.join(name), to.join(name)).unwrap();
                    }
                }
            };
            match cleared {
                false => shift(root.path(), &backup, &entries[..done]),
                true => {
                    shift(root.path(), &backup, &entries);
                    shift(&staging, root.path(), &entries[..done]);
                }
            }
            let journal = Swap {
                staging: staging.clone(),
                backup: backup.clone(),
                cleared,
            };
            write_swap(root.path(), &journal).unwrap();
            finish_swap(root.path()).unwrap();
            assert_swapped(root.path(), &staging, &backup);
        }
    }
}

#[test]
fn an_exchange_without_a_new_copy_changes_nothing() {
    let root = TempDir::new().unwrap();
    seed_data(root.path());
    let (staging, backup) = (root.path().join(".server-copy"), root.path().join("backup"));
    assert!(swap(root.path(), &staging, &backup).is_err());
    assert!(!backup.exists());
    assert_eq!(rows(&root.path().join(DB_FILE)), 3);
}

#[test]
fn erasing_leaves_what_is_not_mail() {
    let root = TempDir::new().unwrap();
    let (staging, backup) = seed_swap(root.path());
    swap(root.path(), &staging, &backup).unwrap();
    fs::create_dir_all(root.path().join("models")).unwrap();
    erase(root.path()).unwrap();
    assert!(!root.path().join(DB_FILE).exists());
    assert!(!root.path().join("draft_attachments").exists());
    assert_eq!(rows(&backup.join(DB_FILE)), 3);
    assert!(root.path().join("models").is_dir());
    assert!(root.path().join("not-ours.txt").is_file());
}
