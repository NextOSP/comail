//! Moving a computer's mail to a server, with everything that can go wrong. A
//! scheduled message must be owned by exactly one side at any time, or by none
//! while nobody knows.

mod support;

use comail_api::connection::Connection;
use comail_api::moving::{
    BACKUP, End, Mover, Phase, Progress, Wish, build_copy, discard_given_up, remembered, switch,
};
use comail_core::config::Paths;
use comail_core::moving::local::Stage;
use comail_core::{Core, SyncRole};
use comail_protocol::error::ErrorCode;
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::*;

struct World {
    dir: tempfile::TempDir,
    keychain: Keychain,
    server_keychain: Keychain,
    core: Core,
    server: Arc<Near>,
    changes: tokio::sync::RwLock<()>,
    wish: Wish,
    told: Mutex<Vec<Progress>>,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let (keychain, server_keychain) = (Keychain::default(), Keychain::default());
    World {
        core: computer(&dir.path().join("computer"), &keychain).await,
        server: Near::new(&dir.path().join("server"), &server_keychain).await,
        dir,
        keychain,
        server_keychain,
        changes: Default::default(),
        wish: Default::default(),
        told: Default::default(),
    }
}

impl World {
    /// Run or resume a move, with `watch` hearing every report.
    async fn go(&self, resume: bool, watch: impl Fn(&Progress) + Send + Sync) -> End {
        let report = |progress: Progress| {
            watch(&progress);
            self.told.lock().unwrap().push(progress);
        };
        let mut mover = Mover::new(
            &self.core,
            &*self.server,
            "Desk".into(),
            &self.wish,
            &self.changes,
            &report,
        );
        mover.ask_first = Duration::from_millis(20);
        let work = async {
            match resume {
                true => mover.resume().await.unwrap().expect("a move is open").0,
                false => mover.run().await.0,
            }
        };
        tokio::time::timeout(Duration::from_secs(60), work)
            .await
            .expect("the move ends")
    }

    async fn restart(&mut self) {
        stop(self.core.clone()).await;
        self.core = start(
            &self.dir.path().join("computer"),
            &self.keychain,
            SyncRole::Standalone,
        )
        .await;
    }

    async fn assert_untouched(&self, context: &str) {
        assert_eq!(will_send(&self.core).await, ["scheduled"], "{context}");
        assert_eq!(self.core.open_move().await.unwrap(), None, "{context}");
        assert!(will_send(self.server.core()).await.is_empty(), "{context}");
        assert_eq!(
            number(self.server.core(), "SELECT COUNT(*) FROM accounts").await,
            0,
            "{context}"
        );
        assert!(self.server_keychain.names().is_empty(), "{context}");
        assert!(self.keychain.holds("mail password"), "{context}");
    }

    async fn assert_moved(&self, context: &str) {
        assert_eq!(
            will_send(self.server.core()).await,
            ["scheduled"],
            "{context}"
        );
        assert!(will_send(&self.core).await.is_empty(), "{context}");
        assert!(self.server_keychain.holds("mail password"), "{context}");
    }

    fn connection(&self) -> Connection {
        Connection {
            url: "https://home.test".into(),
            fingerprint: None,
            server_id: self.server.id.clone(),
            server_key: "00".into(),
            device_id: "desk".into(),
            login: "me".into(),
        }
    }

    /// Change over to the server, and return the new engine.
    async fn change_over(&mut self) -> Core {
        let data = self.dir.path().join("computer");
        let backup = data.join("backup");
        let keychain = self.keychain.clone();
        let start_copy = move |paths: Paths| -> comail_api::moving::Starting {
            let options = options(&keychain, SyncRole::Replica);
            Box::pin(Core::start_with(paths, options))
        };
        let connection = self.connection();
        build_copy(
            &self.core,
            &data,
            &backup,
            &connection,
            self.server.clone(),
            &start_copy,
        )
        .await
        .unwrap();
        stop(self.core.clone()).await;
        switch(&data, &backup).unwrap();
        assert!(backup.join("comail.db").is_file());
        let core = start(&data, &self.keychain, SyncRole::Replica).await;
        core.forget_noted().await.unwrap();
        core
    }
}

#[tokio::test]
async fn everything_moves_and_the_server_sends() {
    let mut w = world().await;
    let end = w.go(false, |_| {}).await;
    assert!(matches!(end, End::Moved), "{end:?}");
    w.assert_moved("after the move").await;
    let phases: Vec<Phase> = w.told.lock().unwrap().iter().map(|p| p.phase).collect();
    let mut once = phases.clone();
    once.dedup();
    assert_eq!(
        once,
        [
            Phase::Pausing,
            Phase::Uploading,
            Phase::Confirming,
            Phase::Switching
        ]
    );
    let copy = w.change_over().await;
    assert_eq!(subjects(&copy).await, ["scheduled", "with a file"]);
    assert_eq!(copy.missing_draft_files().await.unwrap(), []);
    assert_eq!(number(&copy, "SELECT COUNT(*) FROM snippets").await, 1);
    assert_eq!(copy.open_move().await.unwrap(), None);
    // Filed under a number that means another account now.
    assert!(!w.keychain.holds("mail password"));
    let backup = remembered(&copy, BACKUP).await.unwrap().unwrap();
    assert!(backup.ends_with("backup"));
    // The old data is complete, and never sends what the server has.
    let old = start(
        std::path::Path::new(&backup),
        &Keychain::default(),
        SyncRole::Standalone,
    )
    .await;
    assert_eq!(subjects(&old).await, ["scheduled", "with a file"]);
    assert!(will_send(&old).await.is_empty());
    stop(old).await;
    stop(copy).await;
}

#[tokio::test]
async fn a_failure_at_any_step_leaves_the_computer_as_it_was() {
    let faults = [
        Fault::Lost,
        Fault::AnswerLost,
        Fault::Refused(ErrorCode::StorageFull),
        Fault::Refused(ErrorCode::Unauthorized),
    ];
    for step in ["begin", "put_file", "bundle", "secrets"] {
        let w = world().await;
        for fault in &faults {
            let context = format!("{step}: {fault:?}");
            w.server.fail(step, fault.clone());
            let End::Failed(problem) = w.go(false, |_| {}).await else {
                panic!("{context} must end the move");
            };
            let expected = match fault {
                Fault::Refused(ErrorCode::StorageFull) => "storage_full",
                Fault::Refused(_) => "unauthorized",
                _ => "unreachable",
            };
            assert_eq!(problem.code, expected, "{context}");
            assert!(w.server.faults.lock().unwrap().is_empty(), "{context}");
            w.assert_untouched(&context).await;
        }
        // And it can still be done.
        assert!(matches!(w.go(false, |_| {}).await, End::Moved), "{step}");
        w.assert_moved(step).await;
    }
}

#[tokio::test]
async fn a_failed_move_is_undone_even_when_the_server_does_not_hear_it() {
    let w = world().await;
    w.server.fail("secrets", Fault::AnswerLost);
    w.server.fail("cancel", Fault::Lost);
    assert!(matches!(w.go(false, |_| {}).await, End::Failed(_)));
    assert_eq!(will_send(&w.core).await, ["scheduled"]);
    // What was uploaded waits there, and does nothing.
    assert!(will_send(w.server.core()).await.is_empty());
    assert_eq!(
        number(w.server.core(), "SELECT COUNT(*) FROM accounts").await,
        0
    );
    assert!(matches!(w.go(false, |_| {}).await, End::Moved));
    w.assert_moved("the second time").await;
}

#[tokio::test]
async fn cancelling_undoes_everything() {
    let w = world().await;
    let end = w
        .go(false, |p| {
            if p.phase == Phase::Uploading && p.done > 0 {
                assert!(p.can_cancel);
                w.wish.cancel();
            }
        })
        .await;
    assert!(matches!(end, End::Cancelled), "{end:?}");
    w.assert_untouched("cancelled").await;
}

#[tokio::test]
async fn a_lost_confirmation_is_asked_for_until_it_comes() {
    for fault in [
        Fault::Lost,
        Fault::AnswerLost,
        Fault::Refused(ErrorCode::Internal),
    ] {
        let w = world().await;
        for _ in 0..3 {
            w.server.fail("commit", fault.clone());
        }
        let end = w.go(false, |_| {}).await;
        assert!(matches!(end, End::Moved), "{fault:?}: {end:?}");
        w.assert_moved(&format!("{fault:?}")).await;
        let told = w.told.lock().unwrap();
        let waiting: Vec<_> = told.iter().filter(|p| p.error.is_some()).collect();
        assert_eq!(waiting.len(), 3);
        for progress in waiting {
            assert_eq!(progress.phase, Phase::Switching);
            assert!(!progress.can_cancel);
            assert_eq!(progress.error.as_ref().unwrap().code, "unreachable");
            assert_eq!(progress.held.len(), 1);
            assert_eq!(progress.held[0].subject, "scheduled");
        }
    }
}

#[tokio::test]
async fn while_the_answer_is_missing_only_the_moved_messages_wait() {
    let mut w = world().await;
    for _ in 0..1000 {
        w.server.fail("commit", Fault::AnswerLost);
    }
    let waiting = tokio::time::timeout(Duration::from_secs(5), w.go(false, |_| {})).await;
    assert!(waiting.is_err(), "it goes on asking");
    // The server has it. The computer doesn't know, and holds it.
    assert_eq!(will_send(w.server.core()).await, ["scheduled"]);
    schedule(&w.core, "written since").await;
    assert_eq!(will_send(&w.core).await, ["written since"]);

    // The same after a restart.
    w.restart().await;
    let open = w.core.open_move().await.unwrap().unwrap();
    assert_eq!(open.stage, Stage::Committing);
    assert_eq!(will_send(&w.core).await, ["written since"]);
    w.server.faults.lock().unwrap().clear();
    assert!(matches!(w.go(true, |_| {}).await, End::Moved));

    // What was written meanwhile goes along, once.
    let server = w.server.clone();
    let copy = w.change_over().await;
    let replica = comail_api::replica::Replica::new(copy.clone(), server.clone(), None);
    replica.sync().await.unwrap();
    assert_eq!(
        will_send(server.core()).await,
        ["scheduled", "written since"]
    );
    assert_eq!(
        subjects(&copy).await,
        ["scheduled", "with a file", "written since"]
    );
    stop(copy).await;
}

#[tokio::test]
async fn giving_up_never_sends_what_the_server_may_have_sent() {
    let w = world().await;
    for _ in 0..1000 {
        w.server.fail("commit", Fault::AnswerLost);
    }
    let end = w
        .go(false, |p| {
            if p.error.is_some() {
                w.wish.give_up();
            }
        })
        .await;
    let End::Failed(problem) = end else {
        panic!("{end:?}");
    };
    assert_eq!(problem.code, "gave_up");
    assert!(will_send(&w.core).await.is_empty());
    assert_eq!(subjects(&w.core).await, ["scheduled", "with a file"]);
    let left = "SELECT COUNT(*) FROM pending_actions WHERE state = 'failed' AND left_as = 'unsure'";
    assert_eq!(number(&w.core, left).await, 1);
    // Everything else works again.
    schedule(&w.core, "afterwards").await;
    assert_eq!(will_send(&w.core).await, ["afterwards"]);

    // The server is told as soon as it answers.
    w.server.fail("abandon", Fault::Lost);
    discard_given_up(&w.core, &*w.server).await.unwrap();
    assert_eq!(w.core.moves_given_up().await.unwrap().len(), 1);
    discard_given_up(&w.core, &*w.server).await.unwrap();
    assert!(w.core.moves_given_up().await.unwrap().is_empty());
    assert!(will_send(w.server.core()).await.is_empty());
    assert_eq!(
        number(w.server.core(), "SELECT COUNT(*) FROM accounts").await,
        0
    );
    assert!(!w.server_keychain.holds("mail password"));
}

#[tokio::test]
async fn an_app_closed_before_handing_over_goes_on_as_before() {
    let mut w = world().await;
    w.core.begin_move("cut-off").await.unwrap();
    assert!(will_send(&w.core).await.is_empty());
    w.restart().await;
    assert!(will_send(&w.core).await.is_empty(), "until it is settled");
    let end = w.go(true, |_| {}).await;
    assert!(matches!(end, End::Failed(_)), "{end:?}");
    w.assert_untouched("after the restart").await;
}

#[tokio::test]
async fn a_refused_takeover_is_undone() {
    let w = world().await;
    // The server forgot the upload, and says so.
    w.server
        .fail("commit", Fault::Refused(ErrorCode::WrongState));
    let end = w.go(false, |_| {}).await;
    assert!(matches!(end, End::Failed(_)), "{end:?}");
    w.assert_untouched("refused").await;
}

#[tokio::test]
async fn the_server_commits_a_move_once() {
    let w = world().await;
    w.server.fail("commit", Fault::AnswerLost);
    assert!(matches!(w.go(false, |_| {}).await, End::Moved));
    let commits = |w: &World| {
        let seen = w.server.seen.lock().unwrap();
        seen.iter().filter(|s| **s == "commit").count()
    };
    assert_eq!(commits(&w), 2);
    assert_eq!(
        number(w.server.core(), "SELECT COUNT(*) FROM accounts").await,
        1
    );
    let sends = "SELECT COUNT(*) FROM pending_actions WHERE kind = 'send'";
    assert_eq!(number(w.server.core(), sends).await, 1);
    // A cancel that was on its way changes nothing any more.
    let id = w.core.open_move().await.unwrap().unwrap().id;
    assert!(w.server.core().move_cancel(&id).await.is_err());
    w.assert_moved("after a late cancel").await;
}

#[tokio::test]
async fn a_copy_that_could_not_be_built_is_built_again() {
    let mut w = world().await;
    assert!(matches!(w.go(false, |_| {}).await, End::Moved));
    let data = w.dir.path().join("computer");
    let keychain = w.keychain.clone();
    let start_copy = move |paths: Paths| -> comail_api::moving::Starting {
        let options = options(&keychain, SyncRole::Replica);
        Box::pin(Core::start_with(paths, options))
    };
    w.server.fail("sync", Fault::Lost);
    let connection = w.connection();
    let backup = data.join("backup");
    let transport = w.server.clone();
    let built = build_copy(&w.core, &data, &backup, &connection, transport, &start_copy).await;
    assert!(built.is_err());
    assert!(!backup.exists());
    assert_eq!(subjects(&w.core).await, ["scheduled", "with a file"]);
    assert!(will_send(&w.core).await.is_empty(), "the server sends it");
    let copy = w.change_over().await;
    assert_eq!(subjects(&copy).await, ["scheduled", "with a file"]);
    let saved = json!({ "snippet": { "name": "new", "bodyText": "x" } });
    call(&copy, "save_snippet", saved).await;
    stop(copy).await;
}
