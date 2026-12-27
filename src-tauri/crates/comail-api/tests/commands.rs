use comail_api::{COMMANDS, Policy, SERVER_COMMANDS, dispatch, policy};
use comail_core::accounts::credentials::{CredentialStore, Credentials};
use comail_core::config::Paths;
use comail_core::error::Result;
use comail_core::{Core, CoreOptions};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// Commands the desktop app answers itself (`generate_handler!` in
/// `src-tauri/src/lib.rs`).
const DESKTOP: &[&str] = &[
    "autostart_enabled",
    "cinema_close",
    "data_location_cancel",
    "data_location_check",
    "data_location_forget",
    "data_location_schedule",
    "data_location_status",
    "data_location_usage",
    "focus_main_window",
    "main_window_stays_hidden",
    "mcp_install_client",
    "open_attachment",
    "open_compose_window",
    "open_data_dir",
    "open_logs_dir",
    "print_page",
    "set_autostart",
    "set_tray_unread",
    "take_compose_payload",
    "take_pending_mailtos",
];

/// Every command the interface can call is answered somewhere, and only once.
/// A new one has to be given a policy before this passes.
#[test]
fn every_interface_command_has_one_home() {
    let types = include_str!("../../../../src/ipc/types.ts");
    let (_, body) = types.split_once("export interface Commands {").unwrap();
    let (body, _) = body.split_once("\n}").unwrap();
    let called: BTreeSet<&str> = body
        .lines()
        .filter_map(|line| line.strip_prefix("  ")?.split_once('('))
        .map(|(name, _)| name)
        .filter(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || "_0123456789".contains(c))
        })
        .collect();
    let mut shared: BTreeSet<&str> = COMMANDS.iter().map(|(name, _)| *name).collect();
    let desktop: BTreeSet<&str> = DESKTOP.iter().copied().collect();
    assert_eq!(shared.len(), COMMANDS.len(), "a command is declared twice");
    for name in SERVER_COMMANDS {
        assert!(called.contains(name), "nothing calls {name}");
        assert!(shared.insert(name), "{name} is declared twice");
        assert_eq!(policy(name), Some(Policy::DeviceOnly));
    }
    assert!(shared.is_disjoint(&desktop));
    let missing: Vec<_> = called
        .iter()
        .filter(|name| !shared.contains(*name) && !desktop.contains(*name))
        .collect();
    assert!(missing.is_empty(), "no host answers {missing:?}");
}

/// A server must refuse whatever reads or writes a path the client names.
#[test]
fn commands_with_file_paths_stay_on_the_device() {
    for name in [
        "get_attachment",
        "save_attachment",
        "export_settings",
        "inspect_settings_file",
        "import_settings",
        "mcp_get_token",
    ] {
        assert_eq!(policy(name), Some(Policy::DeviceOnly), "{name}");
    }
    assert_eq!(policy("print_page"), None);
}

struct NoSecrets;
impl CredentialStore for NoSecrets {
    fn store(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
    fn load(&self, _: &str) -> Result<Option<String>> {
        Ok(None)
    }
    fn delete(&self, _: &str) -> Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn dispatch_speaks_the_interfaces_json() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::start_with(
        Paths::for_tests(dir.path()),
        CoreOptions {
            credentials: Credentials::new(NoSecrets),
            local_embeddings: false,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let call =
        async |command: &str, args: Value| dispatch(&core, command, &args, Box::new(|_| {})).await;
    let json = |text: String| serde_json::from_str::<Value>(&text).unwrap();

    // Optional arguments may be left out, and no arguments may be null.
    let page = json(
        call("list_threads", json!({ "view": "inbox" }))
            .await
            .unwrap(),
    );
    assert_eq!(page["threads"], json!([]));
    assert_eq!(
        json(call("list_accounts", Value::Null).await.unwrap()),
        json!([])
    );

    let saved = call(
        "save_snippet",
        json!({ "snippet": { "name": "Hi", "bodyText": "Hello" } }),
    )
    .await
    .unwrap();
    assert_eq!(json(saved)["bodyText"], "Hello");
    // Commands without a reply answer null, as they did before.
    assert_eq!(
        call("sync_now", json!({ "accountId": null }))
            .await
            .unwrap(),
        "null"
    );

    // Errors keep the shape the interface localizes.
    let error = json(
        call("get_thread", json!({ "threadId": 7 }))
            .await
            .unwrap_err(),
    );
    assert!(
        error["code"].is_string() && error["message"].is_string(),
        "{error}"
    );
    let error = json(call("get_thread", json!({})).await.unwrap_err());
    assert!(
        error["message"].as_str().unwrap().contains("threadId"),
        "{error}"
    );
    assert!(call("print_page", json!({})).await.is_err());
}
