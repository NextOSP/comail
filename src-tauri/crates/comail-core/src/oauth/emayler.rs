//! Emayler mailbox lookup after sign-in. The OAuth identity is the person's
//! Emayler login, which can be any address (often a Gmail one), so the IMAP
//! username and From address come from the mailbox the user picked on the
//! consent screen, listed by `/v1/oauth/mail-config`.

use crate::error::{CoreError, Result};

pub const MAIL_CONFIG_URL: &str = "https://api.emayler.com/v1/oauth/mail-config";

#[derive(Debug, PartialEq, Eq)]
pub struct Mailbox {
    pub address: String,
    pub display_name: Option<String>,
}

#[derive(serde::Deserialize)]
struct MailConfig {
    #[serde(default)]
    mailboxes: Vec<RawMailbox>,
}

#[derive(serde::Deserialize)]
struct RawMailbox {
    address: String,
    #[serde(default)]
    display_name: Option<String>,
}

/// The single mailbox the grant covers. One account per sign-in: Emayler
/// rotates refresh tokens on every use, so two accounts sharing one grant
/// would race each other and the server would revoke it.
pub fn selected_mailbox(body: &str) -> Result<Mailbox> {
    let cfg: MailConfig = serde_json::from_str(body)
        .map_err(|e| CoreError::Auth(format!("emayler mail-config parse: {e}")))?;
    if cfg.mailboxes.len() > 1 {
        return Err(CoreError::Auth(
            "Slim Email connects one Emayler mailbox at a time. Sign in again and select only one mailbox.".into(),
        )
        .localized("emayler_one_mailbox"));
    }
    let m = cfg
        .mailboxes
        .into_iter()
        .find(|m| m.address.contains('@'))
        .ok_or_else(|| {
            CoreError::Auth(
                "no Emayler mailbox was shared: sign in again and select a mailbox".into(),
            )
            .localized("emayler_no_mailbox")
        })?;
    Ok(Mailbox {
        address: m.address.trim().to_string(),
        display_name: m
            .display_name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty()),
    })
}

pub async fn fetch_mailbox(access_token: &str) -> Result<Mailbox> {
    let resp = reqwest::Client::builder()
        .user_agent("slim-email")
        .timeout(std::time::Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| CoreError::Network(format!("emayler http client: {e}")))?
        .get(MAIL_CONFIG_URL)
        .bearer_auth(access_token)
        .send()
        .await
        .map_err(|e| CoreError::Network(format!("emayler mail-config: {}", e.without_url())))?;
    let status = resp.status();
    let body = resp.text().await.map_err(|e| {
        CoreError::Network(format!("emayler mail-config body: {}", e.without_url()))
    })?;
    if !status.is_success() {
        return Err(CoreError::Auth(format!(
            "emayler mail-config failed ({})",
            status.as_u16()
        )));
    }
    selected_mailbox(&body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_selected_mailbox() {
        let body = r#"{"imap":{"host":"imap.emayler.com"},"mailboxes":[
            {"id":"mbx_1","address":" ada@example.com ","display_name":"Ada"}]}"#;
        assert_eq!(
            selected_mailbox(body).unwrap(),
            Mailbox {
                address: "ada@example.com".into(),
                display_name: Some("Ada".into())
            }
        );
    }

    #[test]
    fn never_silently_chooses_a_sender() {
        let body = r#"{"mailboxes":[{"address":"a@example.com"},{"address":"b@example.com"}]}"#;
        let error = selected_mailbox(body).unwrap_err();
        assert_eq!(error.message_key(), Some("emayler_one_mailbox"));
    }

    #[test]
    fn no_shared_mailbox_is_an_error() {
        let error = selected_mailbox(r#"{"mailboxes":[]}"#).unwrap_err();
        assert_eq!(error.message_key(), Some("emayler_no_mailbox"));
        assert!(selected_mailbox(r#"{}"#).is_err());
    }
}
