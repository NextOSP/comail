//! Give each test a disposable credential store before the test process starts.

use std::process::Command;

/// The parent runs this exact case in a child and checks its exit status.
/// Only the child executes the test body. Each child has its own credentials.
pub fn in_test_process(test_fn: impl FnOnce(), local_tls: bool) -> bool {
    // libtest names omit the integration binary’s crate name.
    let (_, test) = std::any::type_name_of_val(&test_fn)
        .split_once("::")
        .unwrap();
    const CHILD_TEST: &str = "COMAIL_ISOLATED_TEST";
    if std::env::var(CHILD_TEST).as_deref() == Ok(test) {
        assert!(std::env::var_os("COMAIL_CREDENTIALS_INSECURE_FILE").is_some());
        return true;
    }
    let dir = tempfile::tempdir().expect("create test credential directory");
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", test, "--include-ignored", "--nocapture"])
        .env(CHILD_TEST, test)
        .env(
            "COMAIL_CREDENTIALS_INSECURE_FILE",
            dir.path().join("keys.json"),
        );
    if local_tls {
        command.env("COMAIL_TLS_INSECURE", "1");
    }
    assert!(
        command.status().expect("run isolated test").success(),
        "{test} failed"
    );
    false
}
