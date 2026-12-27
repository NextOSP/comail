use std::path::PathBuf;
use std::process::Command;

use comail_core::Core;
use comail_core::accounts::credentials::{Credentials, Slot};
use comail_core::config::Paths;

#[test]
fn clearing_the_chat_key_preserves_other_credentials() {
    // The core selects its credential backend from the environment. Set it
    // before starting the child, never in a process running parallel tests.
    let child_root = "COMAIL_TEST_AI_CREDENTIALS_ROOT";
    let file_env = "COMAIL_CREDENTIALS_INSECURE_FILE";
    let Some(root) = std::env::var_os(child_root).map(PathBuf::from) else {
        let root = tempfile::tempdir().unwrap();
        let result = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "clearing_the_chat_key_preserves_other_credentials",
            ])
            .env(child_root, root.path())
            .env(file_env, root.path().join("keys.json"))
            .status()
            .unwrap();
        assert!(result.success());
        return;
    };
    let file = root.join("keys.json");
    assert_eq!(
        std::env::var_os(file_env).as_deref(),
        Some(file.as_os_str())
    );

    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let core = Core::start(Paths::for_tests(&root)).await.unwrap();
        Credentials::default()
            .store(0, Slot::McpToken, "local fixture")
            .unwrap();
        Credentials::default()
            .store(1, Slot::Password, "mail fixture")
            .unwrap();
        let (chat, decision) = tokio::join!(
            core.set_ai_key("chat fixture".into()),
            core.set_decision_key("openrouter".into(), "decision fixture".into()),
        );
        chat.unwrap();
        decision.unwrap();
        assert!(core.ai_status().await.unwrap().configured);

        core.set_ai_key(" ".into()).await.unwrap();
        core.set_ai_key(String::new()).await.unwrap();
        assert!(!core.ai_status().await.unwrap().configured);
        assert!(Credentials::default().load(0, Slot::AiApiKey).is_err());
        assert_eq!(
            Credentials::default().load(0, Slot::McpToken).unwrap(),
            "local fixture"
        );
        assert_eq!(
            Credentials::default()
                .load(0, Slot::DecisionApiKey)
                .unwrap(),
            "decision fixture"
        );
        assert_eq!(
            Credentials::default().load(1, Slot::Password).unwrap(),
            "mail fixture"
        );

        std::fs::write(&file, b"damaged disposable store").unwrap();
        assert!(core.set_ai_key(String::new()).await.is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"damaged disposable store");
    });
}
