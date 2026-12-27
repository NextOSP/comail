//! Secrets live in the OS keyring (Secret Service on Linux), never in SQLite.
//! Keyring entries are keyed "comail:<account_id>:<slot>".
//!
//! Each [`crate::Core`] holds its own [`Credentials`], because account ids are
//! only unique inside one database: a host running several Cores must give
//! each a store of its own. The default is [`SystemStore`].

use crate::error::{CoreError, Result};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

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
    /// This device's login at the person's own server (account id 0).
    ServerToken,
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
            Slot::ServerToken => "server_token",
            Slot::WebhookToken(rule_id) => return format!("webhook_token:{rule_id}").into(),
        };
        fixed.into()
    }
}

/// Where a Core keeps its secrets. Keys are `<account_id>:<slot>`. Calls may
/// block; [`Credentials`] runs them off the async threads.
pub trait CredentialStore: Send + Sync {
    fn store(&self, key: &str, secret: &str) -> Result<()>;
    /// `None` when nothing is stored under `key`.
    fn load(&self, key: &str) -> Result<Option<String>>;
    /// Removing a missing entry is fine.
    fn delete(&self, key: &str) -> Result<()>;
}

/// A handle to one Core's secrets.
#[derive(Clone)]
pub struct Credentials(Arc<dyn CredentialStore>);

impl Default for Credentials {
    fn default() -> Self {
        Self::new(SystemStore)
    }
}

impl Credentials {
    pub fn new(store: impl CredentialStore + 'static) -> Self {
        Self(Arc::new(store))
    }

    /// Blocking (D-Bus on Linux); use the `_async` twin in async code.
    pub fn store(&self, account_id: i64, slot: Slot, secret: &str) -> Result<()> {
        self.0.store(&slot_key(account_id, &slot), secret)
    }

    pub fn load(&self, account_id: i64, slot: Slot) -> Result<String> {
        self.0
            .load(&slot_key(account_id, &slot))?
            .ok_or_else(|| CoreError::Auth("no stored credential".into()))
    }

    /// Remove one stored secret; missing entries are fine.
    pub fn delete(&self, account_id: i64, slot: Slot) -> Result<()> {
        self.0.delete(&slot_key(account_id, &slot))
    }

    /// By full name, for secrets on their way between computers.
    pub(crate) fn load_key(&self, key: &str) -> Result<Option<String>> {
        self.0.load(key)
    }

    pub(crate) fn store_key(&self, key: &str, secret: &str) -> Result<()> {
        self.0.store(key, secret)
    }

    pub(crate) fn delete_key(&self, key: &str) -> Result<()> {
        self.0.delete(key)
    }

    /// Forget everything stored for one account.
    pub fn delete_all(&self, account_id: i64) {
        for slot in [
            Slot::Password,
            Slot::RefreshToken,
            Slot::AccessToken,
            Slot::CaldavPassword,
            Slot::CarddavPassword,
        ] {
            let _ = self.delete(account_id, slot);
        }
    }

    pub async fn store_async(&self, account_id: i64, slot: Slot, secret: String) -> Result<()> {
        let this = self.clone();
        blocking(move || this.store(account_id, slot, &secret)).await
    }

    pub async fn load_async(&self, account_id: i64, slot: Slot) -> Result<String> {
        let this = self.clone();
        blocking(move || this.load(account_id, slot)).await
    }

    pub async fn delete_async(&self, account_id: i64, slot: Slot) -> Result<()> {
        let this = self.clone();
        blocking(move || this.delete(account_id, slot)).await
    }
}

async fn blocking<T: Send + 'static>(
    call: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(call)
        .await
        .map_err(|err| CoreError::Other(err.to_string()))?
}

#[cfg(any(windows, test))]
mod chunks;

#[cfg(not(any(windows, target_os = "android")))]
fn entry(key: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, key).map_err(Into::into)
}

#[cfg(windows)]
struct WindowsSlot(String);

#[cfg(windows)]
impl WindowsSlot {
    // The native keyring only commits one entry at a time. Every Comail
    // process must finish reading or replacing a chunked value before the
    // other bank can be reused. The lock file contains no credential data.
    fn locked<T>(key: &str, action: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        let dir = crate::config::Paths::default_dirs().data_dir;
        std::fs::create_dir_all(&dir)?;
        let lock = std::fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("keyring.lock"))?;
        lock.lock()?;
        action(&Self(key.to_string()))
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

pub(crate) fn slot_key(account_id: i64, slot: &Slot) -> String {
    format!("{account_id}:{}", slot.name())
}

/// The OS keyring, or the plaintext file named by
/// `COMAIL_CREDENTIALS_INSECURE_FILE`. Shared by the whole process.
///
/// Android has no backend here: `keyring` would fall back to an in-memory mock
/// that accepts a password and then loses it, so every call fails instead and
/// the app has to supply its own [`CredentialStore`].
pub struct SystemStore;

#[cfg(target_os = "android")]
fn unsupported<T>() -> Result<T> {
    Err(CoreError::Keyring(
        "no credential store was set up for this device".into(),
    ))
}

impl CredentialStore for SystemStore {
    fn store(&self, key: &str, secret: &str) -> Result<()> {
        if let Some(path) = insecure_file() {
            return update_file(&path, |map| {
                map.insert(key.to_string(), secret.to_string());
                true
            });
        }
        #[cfg(target_os = "android")]
        return unsupported();
        #[cfg(windows)]
        return WindowsSlot::locked(key, |entries| chunks::store(entries, secret));
        #[cfg(not(any(windows, target_os = "android")))]
        entry(key)?.set_password(secret).map_err(Into::into)
    }

    fn load(&self, key: &str) -> Result<Option<String>> {
        if let Some(path) = insecure_file() {
            return Ok(file_map(&path)?.remove(key));
        }
        #[cfg(target_os = "android")]
        return unsupported();
        #[cfg(windows)]
        return match WindowsSlot::locked(key, chunks::load) {
            Ok(secret) => Ok(Some(secret)),
            Err(CoreError::Auth(_)) => Ok(None),
            Err(error) => Err(error),
        };
        #[cfg(not(any(windows, target_os = "android")))]
        match entry(key)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn delete(&self, key: &str) -> Result<()> {
        if let Some(path) = insecure_file() {
            return update_file(&path, |map| map.remove(key).is_some());
        }
        #[cfg(target_os = "android")]
        return unsupported();
        #[cfg(windows)]
        return WindowsSlot::locked(key, chunks::delete);
        #[cfg(not(any(windows, target_os = "android")))]
        delete_if_present(&entry(key)?)
    }
}

#[cfg(not(target_os = "android"))]
fn delete_if_present(entry: &keyring::Entry) -> Result<()> {
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(err) => Err(err.into()),
    }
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
