//! Secrets live in the OS keyring (Secret Service on Linux), never in SQLite.
//! Keyring entries are keyed "comail:<account_id>:<slot>".

use crate::error::{CoreError, Result};
use std::collections::HashMap;
use std::path::Path;

const SERVICE: &str = "comail";

pub enum Slot {
    Password,
    RefreshToken,
    AccessToken,
    /// App-level AI API key (stored under account id 0).
    AiApiKey,
    /// Generic-CalDAV app password (Google CalDAV reuses the OAuth tokens).
    CaldavPassword,
    /// CardDAV app password (read-only contact sync).
    CarddavPassword,
    /// Bearer token for the local MCP server (stored under account id 0).
    McpToken,
    /// OpenRouter decision API key (stored under account id 0). Unset falls
    /// back to [`Slot::AiApiKey`], which is the same OpenRouter key for most setups.
    DecisionApiKey,
    /// OpenAI Decisions API key (account id 0).
    DecisionOpenAiKey,
    /// Key for a custom decision endpoint (account id 0).
    DecisionCustomKey,
    /// Bearer token one rule's webhook sends, by rule id (account id 0).
    WebhookToken(String),
    /// Refresh token of the connected Zoom account (account id 0).
    ZoomRefreshToken,
}

impl Slot {
    fn name(&self) -> std::borrow::Cow<'static, str> {
        let fixed = match self {
            Slot::Password => "password",
            Slot::RefreshToken => "refresh_token",
            Slot::AccessToken => "access_token",
            Slot::AiApiKey => "ai_api_key",
            Slot::CaldavPassword => "caldav_password",
            Slot::CarddavPassword => "carddav_password",
            Slot::McpToken => "mcp_token",
            Slot::DecisionApiKey => "decision_api_key",
            Slot::DecisionOpenAiKey => "decision_api_key_openai",
            Slot::DecisionCustomKey => "decision_api_key_custom",
            Slot::ZoomRefreshToken => "zoom_refresh_token",
            Slot::WebhookToken(rule_id) => return format!("webhook_token:{rule_id}").into(),
        };
        fixed.into()
    }
}

#[cfg(any(windows, test))]
mod chunks;

#[cfg(not(windows))]
fn entry(account_id: i64, slot: &Slot) -> Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, &slot_key(account_id, slot)).map_err(Into::into)
}

#[cfg(windows)]
struct WindowsSlot(String);

#[cfg(windows)]
impl WindowsSlot {
    // The native keyring only commits one entry at a time. Every Comail
    // process must finish reading or replacing a chunked value before the
    // other bank can be reused. The lock file contains no credential data.
    fn locked<T>(
        account_id: i64,
        slot: &Slot,
        action: impl FnOnce(&Self) -> Result<T>,
    ) -> Result<T> {
        let dir = crate::config::Paths::default_dirs().data_dir;
        std::fs::create_dir_all(&dir)?;
        let lock = std::fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("keyring.lock"))?;
        lock.lock()?;
        action(&Self(slot_key(account_id, slot)))
    }

    fn entry(&self, suffix: &str) -> Result<keyring::Entry> {
        keyring::Entry::new(SERVICE, &format!("{}{suffix}", self.0)).map_err(Into::into)
    }
}

#[cfg(windows)]
impl chunks::Entries for WindowsSlot {
    fn get(&self, suffix: &str) -> Result<Option<String>> {
        match self.entry(suffix)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
    fn set(&self, suffix: &str, value: &str) -> Result<()> {
        self.entry(suffix)?.set_password(value).map_err(Into::into)
    }
    fn remove(&self, suffix: &str) -> Result<()> {
        delete_if_present(&self.entry(suffix)?)
    }
}

/// Fallback for machines without a Secret Service (headless boxes, tests):
/// COMAIL_CREDENTIALS_INSECURE_FILE=<path> stores secrets as plaintext JSON.
/// The OS keyring is always preferred; never set this on a desktop.
fn insecure_file() -> Option<std::path::PathBuf> {
    std::env::var("COMAIL_CREDENTIALS_INSECURE_FILE")
        .ok()
        .filter(|p| !p.is_empty())
        .map(std::path::PathBuf::from)
}

fn file_map(path: &Path) -> Result<HashMap<String, String>> {
    match std::fs::read(path) {
        Ok(data) => Ok(serde_json::from_slice(&data)?),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(err) => Err(err.into()),
    }
}

fn update_file(path: &Path, edit: impl FnOnce(&mut HashMap<String, String>) -> bool) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    // Keep the lock separate from the JSON file: the atomic replacement below
    // changes its inode. Concurrent writers must all lock the same file.
    let mut lock_path = path.as_os_str().to_os_string();
    lock_path.push(".lock");
    let lock = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path)?;
    lock.lock()?;
    let mut map = file_map(path)?;
    if edit(&mut map) {
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(temp.as_file_mut(), &map)?;
        temp.as_file().sync_all()?;
        temp.persist(path).map_err(|err| err.error)?;
    }
    Ok(())
}

fn slot_key(account_id: i64, slot: &Slot) -> String {
    format!("{account_id}:{}", slot.name())
}

/// Keyring calls are blocking (D-Bus on Linux); call from spawn_blocking in async paths.
pub fn store(account_id: i64, slot: Slot, secret: &str) -> Result<()> {
    if let Some(path) = insecure_file() {
        return update_file(&path, |map| {
            map.insert(slot_key(account_id, &slot), secret.to_string());
            true
        });
    }
    #[cfg(windows)]
    return WindowsSlot::locked(account_id, &slot, |entries| chunks::store(entries, secret));
    #[cfg(not(windows))]
    entry(account_id, &slot)?
        .set_password(secret)
        .map_err(Into::into)
}

pub fn load(account_id: i64, slot: Slot) -> Result<String> {
    if let Some(path) = insecure_file() {
        return file_map(&path)?
            .remove(&slot_key(account_id, &slot))
            .ok_or_else(|| CoreError::Auth("no stored credential".into()));
    }
    #[cfg(windows)]
    return WindowsSlot::locked(account_id, &slot, chunks::load);
    #[cfg(not(windows))]
    match entry(account_id, &slot)?.get_password() {
        Ok(secret) => Ok(secret),
        Err(keyring::Error::NoEntry) => Err(CoreError::Auth("no stored credential".into())),
        Err(error) => Err(error.into()),
    }
}

pub fn delete_all(account_id: i64) {
    if let Some(path) = insecure_file() {
        let _ = update_file(&path, |map| {
            let before = map.len();
            let prefix = format!("{account_id}:");
            map.retain(|key, _| !key.starts_with(&prefix));
            map.len() != before
        });
        return;
    }
    for slot in [
        Slot::Password,
        Slot::RefreshToken,
        Slot::AccessToken,
        Slot::CaldavPassword,
        Slot::CarddavPassword,
    ] {
        let _ = delete(account_id, slot);
    }
}

fn delete_if_present(entry: &keyring::Entry) -> Result<()> {
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(err) => Err(err.into()),
    }
}

/// Remove one stored secret; missing entries are fine.
pub fn delete(account_id: i64, slot: Slot) -> Result<()> {
    if let Some(path) = insecure_file() {
        return update_file(&path, |map| {
            map.remove(&slot_key(account_id, &slot)).is_some()
        });
    }
    #[cfg(windows)]
    return WindowsSlot::locked(account_id, &slot, chunks::delete);
    #[cfg(not(windows))]
    delete_if_present(&entry(account_id, &slot)?)
}

pub async fn delete_async(account_id: i64, slot: Slot) -> Result<()> {
    tokio::task::spawn_blocking(move || delete(account_id, slot))
        .await
        .map_err(|err| CoreError::Other(err.to_string()))?
}

pub async fn store_async(account_id: i64, slot: Slot, secret: String) -> Result<()> {
    tokio::task::spawn_blocking(move || store(account_id, slot, &secret))
        .await
        .map_err(|e| CoreError::Other(e.to_string()))?
}

pub async fn load_async(account_id: i64, slot: Slot) -> Result<String> {
    tokio::task::spawn_blocking(move || load(account_id, slot))
        .await
        .map_err(|e| CoreError::Other(e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webhook_tokens_get_one_entry_per_rule() {
        assert_eq!(slot_key(0, &Slot::McpToken), "0:mcp_token");
        assert_eq!(
            slot_key(0, &Slot::WebhookToken("automation-a1".into())),
            "0:webhook_token:automation-a1"
        );
        assert_ne!(
            slot_key(0, &Slot::WebhookToken("a".into())),
            slot_key(0, &Slot::WebhookToken("b".into()))
        );
    }

    #[test]
    fn keyring_deletion_is_idempotent_and_reports_denied_access() {
        let entry =
            keyring::Entry::new_with_credential(Box::new(keyring::mock::MockCredential::default()));
        entry.set_password("fixture").unwrap();
        let credential = entry
            .get_credential()
            .downcast_ref::<keyring::mock::MockCredential>()
            .unwrap();
        credential.set_error(keyring::Error::Invalid("fixture".into(), "denied".into()));
        assert!(matches!(
            delete_if_present(&entry),
            Err(CoreError::Keyring(_))
        ));
        assert_eq!(entry.get_password().unwrap(), "fixture");
        delete_if_present(&entry).unwrap();
        assert!(matches!(entry.get_password(), Err(keyring::Error::NoEntry)));
        delete_if_present(&entry).unwrap();
    }
}
