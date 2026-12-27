//! Settings export/import: a portable JSON file a user can keep as a backup
//! or hand to a friend ("here's my AI setup").
//!
//! Two kinds:
//! - `ai`: the AI section only (endpoint, models, tiers, decision provider,
//!   categories, automation rules, embeddings, translation) plus,
//!   optionally, the AI keys.
//! - `all`: every app setting that makes sense on another machine, plus,
//!   optionally, the AI keys and OAuth app secrets. It also carries what
//!   lives outside the settings row ([`Extras`], #204): snippets, labels,
//!   inbox splits, the interface preferences the app keeps in its webview,
//!   and each account's color, short name, theme and signatures, keyed by
//!   the account's address. An import applies an account's part only to an
//!   account here with the same address, so a friend's file changes none of
//!   it, and remaps label and split ids to this machine's.
//!
//! Never exported: the learned writing-voice profile, mail passwords/OAuth
//! tokens, the local MCP token, and rules that post to a webhook (see
//! [`crate::webhook`]): a file brings none in, and an import leaves the
//! importer's own in place. Per-account settings never travel in the
//! settings map, whose keys are this machine's account ids.
//!
//! Optional encryption: PBKDF2-HMAC-SHA256 (600k iterations) derives an
//! AES-256-GCM key from a password; the header fields are bound as AAD so a
//! file can't be relabelled (e.g. `ai` -> `all`) without failing to decrypt.
//!
//! User-facing failures are `CoreError::Other` with a stable snake_case id
//! (`not_settings_file`, `newer_version`, `damaged`, `unknown_encryption`,
//! `password_required`, `wrong_password`, `incompatible`) that the UI maps
//! to translated text.

use base64::Engine;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::pbkdf2;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::num::NonZeroU32;

use crate::accounts::credentials::{Credentials, Slot};
use crate::db::repo;
use crate::error::{CoreError, Result};
use crate::models::{
    AiAutomationRule, RouteKey, RuleCondition, Settings, Signature, SignatureDefaults, SplitRule,
};
use crate::webhook;
use rusqlite::Connection;
use std::collections::{BTreeMap, HashMap};

pub const FORMAT: &str = "comail-settings";
pub const VERSION: u32 = 1;
const PBKDF2_ITERATIONS: u32 = 600_000;
const SALT_LEN: usize = 16;
/// Upper bound when reading a file. An `ai` file is a few KB, but an `all`
/// file carries signatures, whose pictures are kept as base64 `data:` URLs,
/// so it can run to tens of MB: an 8 MiB limit turned such exports away as
/// "not a settings file" (#204). A file that isn't JSON at all is caught
/// from its first bytes instead (see [`read_file`]).
const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
/// A UTF-8 byte order mark, which some editors add when saving.
const BOM: char = '\u{feff}';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ai,
    All,
}

impl Kind {
    pub fn parse(s: &str) -> Result<Kind> {
        match s {
            "ai" => Ok(Kind::Ai),
            "all" => Ok(Kind::All),
            other => Err(CoreError::Other(format!(
                "unknown settings export kind: {other}"
            ))),
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Kind::Ai => "ai",
            Kind::All => "all",
        }
    }
}

/// Settings keys (camelCase, as serialized) that never leave this machine.
pub(crate) const NEVER_EXPORT: &[&str] = &[
    "signatures",
    "signatureList",
    "signatureDefaults",
    "accountThemes",
    "accountColors",
    "accountShortNames",
    "voiceProfile",
    "voiceLearnedAt",
];

/// The settings key (as serialized) that holds the automation rules.
const RULES_KEY: &str = "aiAutomationRules";

/// OAuth app credentials: exported only when the user includes secrets.
const SECRET_SETTINGS: &[&str] = &["googleClientSecret", "msClientSecret", "zoomClientSecret"];

pub(crate) fn in_ai_section(key: &str) -> bool {
    key.starts_with("ai")
        || key.starts_with("decision")
        || key.starts_with("embedding")
        || key.starts_with("translate")
        || key == "voiceDrafting"
        || key == "autoLabelsEnabled"
}

fn exportable(kind: Kind, key: &str, include_secrets: bool) -> bool {
    if NEVER_EXPORT.contains(&key) {
        return false;
    }
    if SECRET_SETTINGS.contains(&key) && !include_secrets {
        return false;
    }
    match kind {
        Kind::Ai => in_ai_section(key),
        Kind::All => true,
    }
}

/// Keyring secrets that travel with the file, by their name in the file.
fn secret_slots() -> [(&'static str, fn() -> Slot); 4] {
    [
        ("aiApiKey", || Slot::AiApiKey),
        ("decisionApiKey", || Slot::DecisionApiKey),
        ("decisionOpenAiKey", || Slot::DecisionOpenAiKey),
        ("decisionCustomKey", || Slot::DecisionCustomKey),
    ]
}

#[derive(Debug, Serialize, Deserialize, Default)]
struct Payload {
    settings: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    secrets: Map<String, Value>,
    /// Only in `all` files. Older files have none of it.
    #[serde(flatten)]
    extras: Extras,
}

/// What an `all` file carries beyond the settings row (#204).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Extras {
    /// Interface preferences the frontend keeps in its local storage, by
    /// storage key. The frontend chooses them and applies them on import.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub local: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub snippets: Vec<SnippetFile>,
    /// Every label, with this machine's ids, so splits and rules that name a
    /// label by id can be pointed at the importer's label of the same name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<LabelFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub splits: Vec<SplitRule>,
    /// By lowercased account address.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub accounts: BTreeMap<String, AccountPrefs>,
}

impl Extras {
    fn count(&self) -> usize {
        self.local.len()
            + self.snippets.len()
            + self.labels.iter().filter(|l| !l.is_auto).count()
            + self.splits.len()
            + self.accounts.len()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetFile {
    pub name: String,
    #[serde(default)]
    pub shortcut: Option<String>,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub body_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelFile {
    pub id: i64,
    pub name: String,
    pub color: String,
    #[serde(default)]
    pub position: i64,
    #[serde(default)]
    pub is_auto: bool,
}

/// One account's own settings, without its account id.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountPrefs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// The legacy plain-text signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signatures: Vec<Signature>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature_defaults: Option<SignatureDefaults>,
}

/// Limits on the frontend's preferences, which arrive from the webview.
const MAX_LOCAL_KEYS: usize = 64;
const MAX_LOCAL_VALUE: usize = 64 * 1024;

/// Keep only preference entries the frontend could have written: `comail`
/// keys with short string values.
pub fn clean_local(local: Map<String, Value>) -> Map<String, Value> {
    local
        .into_iter()
        .filter(|(k, v)| {
            k.starts_with("comail")
                && k.len() <= 64
                && v.as_str().is_some_and(|v| v.len() <= MAX_LOCAL_VALUE)
        })
        .take(MAX_LOCAL_KEYS)
        .collect()
}

/// Read what an `all` export carries beyond the settings row.
pub fn collect_extras(
    conn: &Connection,
    settings: &Settings,
    local: Map<String, Value>,
) -> Result<Extras> {
    let snippets = repo::snippets::list(conn)?
        .into_iter()
        .map(|s| SnippetFile {
            name: s.name,
            shortcut: s.shortcut,
            subject: s.subject,
            body_text: s.body_text,
        })
        .collect();
    let labels = repo::labels::list(conn)?
        .into_iter()
        .map(|l| LabelFile {
            id: l.id,
            name: l.name,
            color: l.color,
            position: l.position,
            is_auto: l.is_auto,
        })
        .collect();
    let splits = repo::splits::list(conn)?;
    let mut accounts = BTreeMap::new();
    for account in repo::accounts::list(conn)? {
        let key = account.id.to_string();
        let prefs = AccountPrefs {
            color: settings.account_colors.get(&key).cloned(),
            short_name: settings.account_short_names.get(&key).cloned(),
            theme: settings.account_themes.get(&key).cloned(),
            signature: settings.signatures.get(&key).cloned(),
            signatures: settings
                .signature_list
                .iter()
                .filter(|s| s.account_id == account.id)
                .cloned()
                .collect(),
            signature_defaults: settings.signature_defaults.get(&key).cloned(),
        };
        // Every account goes in, even one with nothing set: on import, its
        // colour, name and theme then replace whatever the other computer
        // had, including an override this computer never set (#204).
        accounts.insert(account.email.trim().to_lowercase(), prefs);
    }
    Ok(Extras {
        local: clean_local(local),
        snippets,
        labels,
        splits,
        accounts,
    })
}

fn set_or_clear(map: &mut HashMap<String, String>, key: &str, value: &Option<String>) {
    match value {
        Some(v) => {
            map.insert(key.to_string(), v.clone());
        }
        None => {
            map.remove(key);
        }
    }
}

/// What [`apply_extras`] changed.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ExtrasApplied {
    pub snippets: usize,
    pub labels: usize,
    pub splits: usize,
    pub accounts: usize,
    /// The file's ids and the ids here.
    pub label_map: HashMap<i64, i64>,
    pub split_map: HashMap<i64, i64>,
}

impl ExtrasApplied {
    pub fn total(&self) -> usize {
        self.snippets + self.labels + self.splits + self.accounts
    }
}

/// Point a condition's label ids at this machine's labels. False when one
/// has no counterpart here.
fn remap_condition(cond: &mut RuleCondition, labels: &HashMap<i64, i64>) -> bool {
    match cond {
        RuleCondition::All { of } | RuleCondition::Any { of } => {
            of.iter_mut().all(|c| remap_condition(c, labels))
        }
        RuleCondition::Not { cond } => remap_condition(cond, labels),
        RuleCondition::Label { id } => match labels.get(id) {
            Some(local) => {
                *id = *local;
                true
            }
            None => false,
        },
        _ => true,
    }
}

fn remap_route(
    key: RouteKey,
    labels: Option<&HashMap<i64, i64>>,
    splits: Option<&HashMap<i64, i64>>,
) -> Option<RouteKey> {
    match key {
        RouteKey::Label(id) => match labels {
            Some(map) => map.get(&id).copied().map(RouteKey::Label),
            None => Some(key),
        },
        RouteKey::Split(id) => match splits {
            Some(map) => map.get(&id).copied().map(RouteKey::Split),
            None => Some(key),
        },
        other => Some(other),
    }
}

/// Point imported automation rules at this machine's labels and splits. An
/// action whose label or split has no counterpart is dropped; a rule whose
/// condition names such a label is turned off, so it can't match the wrong
/// mail.
fn remap_rule(
    rule: &mut AiAutomationRule,
    labels: Option<&HashMap<i64, i64>>,
    splits: Option<&HashMap<i64, i64>>,
) {
    rule.actions
        .retain_mut(|action| match action.kind.as_str() {
            "add_label" | "remove_label" => match labels {
                Some(map) => match action
                    .value
                    .trim()
                    .parse::<i64>()
                    .ok()
                    .and_then(|id| map.get(&id))
                {
                    Some(local) => {
                        action.value = local.to_string();
                        true
                    }
                    None => false,
                },
                None => true,
            },
            "route_to" => match action.value.parse::<RouteKey>() {
                Ok(key) => match remap_route(key, labels, splits) {
                    Some(local) => {
                        action.value = local.to_string();
                        true
                    }
                    None => false,
                },
                Err(_) => true,
            },
            _ => true,
        });
    if let (Some(map), Some(cond)) = (labels, rule.condition.as_mut())
        && !remap_condition(cond, map)
    {
        rule.enabled = false;
    }
}

/// Apply an `all` file's [`Extras`] to the database (run in one transaction)
/// and to `merged`, the settings about to be stored. `imported_rules` are the
/// ids of the rules the file replaced, which still use the file's label and
/// split ids; `tabs_imported` says the file set the notification tabs.
/// Everything merges: nothing here is deleted.
pub fn apply_extras(
    conn: &Connection,
    extras: &Extras,
    merged: &mut Settings,
    imported_rules: &[String],
    tabs_imported: bool,
) -> Result<ExtrasApplied> {
    let mut applied = ExtrasApplied::default();

    // Labels, matched by name. A missing user label is created; a category
    // (auto label) only maps onto the one this machine already has.
    let label_map: Option<HashMap<i64, i64>> = if extras.labels.is_empty() {
        None
    } else {
        let mut local = repo::labels::list(conn)?;
        let mut map = HashMap::new();
        for file in &extras.labels {
            let name = file.name.trim();
            if name.is_empty() {
                continue;
            }
            let found = local
                .iter()
                .find(|l| l.is_auto == file.is_auto && l.name.eq_ignore_ascii_case(name))
                .cloned();
            let id = match found {
                Some(l) if !l.is_auto && l.color != file.color => {
                    repo::labels::save(conn, Some(l.id), &l.name, &file.color, l.position)?;
                    applied.labels += 1;
                    l.id
                }
                Some(l) => l.id,
                None if file.is_auto => continue,
                None => {
                    let created = repo::labels::save(conn, None, name, &file.color, file.position)?;
                    applied.labels += 1;
                    local.push(created.clone());
                    created.id
                }
            };
            map.insert(file.id, id);
        }
        Some(map)
    };
    let user_labels: Vec<i64> = repo::labels::list(conn)?
        .into_iter()
        .filter(|l| !l.is_auto)
        .map(|l| l.id)
        .collect();

    // Splits, matched by the label tab they own or by name. One whose label
    // has no counterpart here is skipped. A target that is another split is
    // set once every split exists.
    let split_map: Option<HashMap<i64, i64>> = if extras.splits.is_empty() {
        None
    } else {
        let empty = HashMap::new();
        let labels = label_map.as_ref().unwrap_or(&empty);
        let mut local = repo::splits::list(conn)?;
        let mut map = HashMap::new();
        let mut later: Vec<(SplitRule, i64)> = Vec::new();
        let mut file_splits = extras.splits.clone();
        file_splits.sort_by_key(|s| s.position);
        'splits: for mut rule in file_splits {
            if let Some(cond) = rule.condition.as_mut()
                && (!remap_condition(cond, labels) || !cond.validate(&user_labels).is_empty())
            {
                continue;
            }
            if let Some(ids) = rule.query.labels.as_mut() {
                for id in ids.iter_mut() {
                    match labels.get(id) {
                        Some(local) => *id = *local,
                        None => continue 'splits,
                    }
                }
            }
            if let Some(tab) = rule.query.label_tab_id {
                match labels.get(&tab) {
                    Some(local) => rule.query.label_tab_id = Some(*local),
                    None => continue,
                }
            }
            let split_target = match rule.target {
                Some(RouteKey::Split(id)) => {
                    rule.target = None;
                    Some(id)
                }
                Some(key) => match remap_route(key, Some(labels), None) {
                    Some(local) => {
                        rule.target = Some(local);
                        None
                    }
                    None => continue,
                },
                None => None,
            };
            let existing = local.iter().find(|l| match rule.query.label_tab_id {
                Some(tab) => l.query.label_tab_id == Some(tab),
                None => {
                    l.query.label_tab_id.is_none() && l.name.eq_ignore_ascii_case(rule.name.trim())
                }
            });
            let saved = repo::splits::save(
                conn,
                existing.map(|l| l.id),
                rule.name.trim(),
                rule.position,
                &rule.query,
                rule.condition.as_ref(),
                rule.target,
                rule.ai.as_ref(),
                rule.count_all,
            )?;
            repo::splits::set_color(conn, saved.id, rule.color.as_deref())?;
            if existing.is_none() {
                local.push(saved.clone());
            }
            map.insert(rule.id, saved.id);
            applied.splits += 1;
            if let Some(target) = split_target {
                later.push((rule, target));
            }
        }
        for (mut rule, target) in later {
            let (Some(&id), Some(&local_target)) = (map.get(&rule.id), map.get(&target)) else {
                continue;
            };
            if id == local_target {
                continue;
            }
            rule.target = Some(RouteKey::Split(local_target));
            repo::splits::save(
                conn,
                Some(id),
                rule.name.trim(),
                rule.position,
                &rule.query,
                rule.condition.as_ref(),
                rule.target,
                rule.ai.as_ref(),
                rule.count_all,
            )?;
        }
        Some(map)
    };

    for rule in merged
        .ai_automation_rules
        .iter_mut()
        .filter(|rule| imported_rules.contains(&rule.id))
    {
        remap_rule(rule, label_map.as_ref(), split_map.as_ref());
    }
    if tabs_imported {
        merged
            .notification_tabs
            .retain_mut(|tab| match tab.parse::<RouteKey>() {
                Ok(key) => match remap_route(key, label_map.as_ref(), split_map.as_ref()) {
                    Some(local) => {
                        *tab = local.to_string();
                        true
                    }
                    None => false,
                },
                Err(_) => true,
            });
    }

    // Each account's own settings, onto the account here with that address.
    if !extras.accounts.is_empty() {
        for account in repo::accounts::list(conn)? {
            let Some(prefs) = extras.accounts.get(&account.email.trim().to_lowercase()) else {
                continue;
            };
            let key = account.id.to_string();
            // How the account looks follows the file exactly: an override the
            // file doesn't have is cleared, or it would hide the imported
            // global theme and colours.
            set_or_clear(&mut merged.account_colors, &key, &prefs.color);
            set_or_clear(&mut merged.account_short_names, &key, &prefs.short_name);
            set_or_clear(&mut merged.account_themes, &key, &prefs.theme);
            if let Some(sig) = &prefs.signature {
                merged.signatures.insert(key.clone(), sig.clone());
            }
            if !prefs.signatures.is_empty() {
                merged.signature_list.retain(|s| s.account_id != account.id);
                merged
                    .signature_list
                    .extend(prefs.signatures.iter().map(|s| Signature {
                        account_id: account.id,
                        ..s.clone()
                    }));
            }
            if let Some(defaults) = &prefs.signature_defaults {
                merged.signature_defaults.insert(key, defaults.clone());
            }
            applied.accounts += 1;
        }
    }

    // Snippets, matched by shortcut, else (without one) by name.
    if !extras.snippets.is_empty() {
        let local = repo::snippets::list(conn)?;
        for file in &extras.snippets {
            let name = file.name.trim();
            if name.is_empty() {
                continue;
            }
            let shortcut = file
                .shortcut
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let existing = local.iter().find(|l| match shortcut {
                Some(sc) => l.shortcut.as_deref() == Some(sc),
                None => l.shortcut.is_none() && l.name.eq_ignore_ascii_case(name),
            });
            repo::snippets::save(
                conn,
                existing.map(|l| l.id),
                name,
                shortcut,
                file.subject.as_deref(),
                &file.body_text,
            )?;
            applied.snippets += 1;
        }
    }
    applied.label_map = label_map.unwrap_or_default();
    applied.split_map = split_map.unwrap_or_default();
    Ok(applied)
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Encryption {
    kdf: String,
    iterations: u32,
    salt: String,
    cipher: String,
    nonce: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileDoc {
    format: String,
    version: u32,
    kind: String,
    exported_at: i64,
    app_version: String,
    encrypted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    encryption: Option<Encryption>,
    /// Plain `Payload` object, or base64 ciphertext of one when encrypted.
    payload: Value,
}

/// What the import dialog shows before applying anything.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileInfo {
    pub kind: String,
    pub encrypted: bool,
    pub exported_at: i64,
    pub app_version: String,
    /// Unknown (None) until decrypted.
    pub setting_count: Option<usize>,
    pub secret_names: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSummary {
    pub kind: String,
    pub settings_applied: usize,
    pub secrets_applied: usize,
    /// Interface preferences for the frontend to write to its storage.
    pub local: Map<String, Value>,
}

/// A file opened and overlaid on the current settings, before anything is
/// stored.
pub struct Merged {
    pub settings: Settings,
    pub secrets: Vec<(Slot, String)>,
    pub applied: usize,
    pub kind: Kind,
    /// Empty unless the file is an `all` file.
    pub extras: Extras,
    /// Ids of the automation rules the file brought.
    pub imported_rules: Vec<String>,
    /// The file set the notification tabs.
    pub tabs_imported: bool,
}

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

fn derive_key(password: &str, salt: &[u8], iterations: u32) -> Result<LessSafeKey> {
    // The count comes from the file: a huge one would hang the import.
    if !(100_000..=10 * PBKDF2_ITERATIONS).contains(&iterations) {
        return Err(CoreError::Other(
            "invalid settings file: bad iterations".into(),
        ));
    }
    let iterations = NonZeroU32::new(iterations)
        .ok_or_else(|| CoreError::Other("invalid settings file: bad iterations".into()))?;
    let mut key = [0u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        iterations,
        salt,
        password.as_bytes(),
        &mut key,
    );
    let unbound = UnboundKey::new(&AES_256_GCM, &key)
        .map_err(|_| CoreError::Other("encryption setup failed".into()))?;
    Ok(LessSafeKey::new(unbound))
}

fn aad(kind: &str, exported_at: i64) -> Vec<u8> {
    format!("{FORMAT}|{VERSION}|{kind}|{exported_at}").into_bytes()
}

/// Build the export file text for `kind` from the current settings and,
/// when `include_secrets`, the AI keys in the keyring.
pub async fn export(
    credentials: &Credentials,
    settings: &Settings,
    kind: Kind,
    include_secrets: bool,
    password: Option<&str>,
    now_ms: i64,
    extras: Extras,
) -> Result<String> {
    let mut settings = settings.clone();
    settings.ai_automation_rules = webhook::unbound(&settings.ai_automation_rules);
    let Value::Object(all) = serde_json::to_value(&settings)? else {
        return Err(CoreError::Other(
            "settings did not serialize to an object".into(),
        ));
    };
    let mut payload = Payload::default();
    if kind == Kind::All {
        payload.extras = extras;
    }
    for (k, v) in all {
        if exportable(kind, &k, include_secrets) {
            payload.settings.insert(k, v);
        }
    }
    if include_secrets {
        for (name, slot) in secret_slots() {
            if let Ok(secret) = credentials.load_async(0, slot()).await
                && !secret.trim().is_empty()
            {
                payload
                    .secrets
                    .insert(name.to_string(), Value::String(secret));
            }
        }
    }

    let kind_s = kind.as_str().to_string();
    let (encrypted, encryption, payload_value) = match password.filter(|p| !p.is_empty()) {
        None => (false, None, serde_json::to_value(&payload)?),
        Some(pw) => {
            let rng = SystemRandom::new();
            let mut salt = [0u8; SALT_LEN];
            let mut nonce = [0u8; NONCE_LEN];
            rng.fill(&mut salt)
                .map_err(|_| CoreError::Other("no system randomness".into()))?;
            rng.fill(&mut nonce)
                .map_err(|_| CoreError::Other("no system randomness".into()))?;
            let key = derive_key(pw, &salt, PBKDF2_ITERATIONS)?;
            let mut buf = serde_json::to_vec(&payload)?;
            key.seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(aad(&kind_s, now_ms)),
                &mut buf,
            )
            .map_err(|_| CoreError::Other("encryption failed".into()))?;
            (
                true,
                Some(Encryption {
                    kdf: "pbkdf2-sha256".into(),
                    iterations: PBKDF2_ITERATIONS,
                    salt: b64().encode(salt),
                    cipher: "aes-256-gcm".into(),
                    nonce: b64().encode(nonce),
                }),
                Value::String(b64().encode(buf)),
            )
        }
    };

    let doc = FileDoc {
        format: FORMAT.into(),
        version: VERSION,
        kind: kind_s,
        exported_at: now_ms,
        app_version: env!("CARGO_PKG_VERSION").into(),
        encrypted,
        encryption,
        payload: payload_value,
    };
    Ok(serde_json::to_string_pretty(&doc)?)
}

fn parse_doc(text: &str) -> Result<FileDoc> {
    let doc: FileDoc = serde_json::from_str(text.trim_start_matches(BOM))
        .map_err(|_| CoreError::Other("not_settings_file".into()))?;
    if doc.format != FORMAT {
        return Err(CoreError::Other("not_settings_file".into()));
    }
    if doc.version > VERSION {
        return Err(CoreError::Other("newer_version".into()));
    }
    Kind::parse(&doc.kind)?;
    Ok(doc)
}

fn open_payload(doc: &FileDoc, password: Option<&str>) -> Result<Payload> {
    if !doc.encrypted {
        return serde_json::from_value(doc.payload.clone())
            .map_err(|_| CoreError::Other("damaged".into()));
    }
    let enc = doc
        .encryption
        .as_ref()
        .ok_or_else(|| CoreError::Other("damaged".into()))?;
    if enc.kdf != "pbkdf2-sha256" || enc.cipher != "aes-256-gcm" {
        return Err(CoreError::Other("unknown_encryption".into()));
    }
    let password = password
        .filter(|p| !p.is_empty())
        .ok_or_else(|| CoreError::Other("password_required".into()))?;
    let damaged = || CoreError::Other("damaged".into());
    let salt = b64().decode(&enc.salt).map_err(|_| damaged())?;
    let nonce: [u8; NONCE_LEN] = b64()
        .decode(&enc.nonce)
        .map_err(|_| damaged())?
        .try_into()
        .map_err(|_| damaged())?;
    let mut buf = b64()
        .decode(doc.payload.as_str().ok_or_else(damaged)?)
        .map_err(|_| damaged())?;
    let key = derive_key(password, &salt, enc.iterations)?;
    let plain = key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(aad(&doc.kind, doc.exported_at)),
            &mut buf,
        )
        .map_err(|_| CoreError::Other("wrong_password".into()))?;
    serde_json::from_slice(plain).map_err(|_| damaged())
}

/// Read a picked file as text. One whose first character (after a byte order
/// mark and whitespace) isn't `{`, so not JSON, or that is far too big, is
/// not a settings file; that is told from the first bytes, without reading
/// a whole video or mailbox.
pub fn read_file(path: &std::path::Path) -> Result<String> {
    use std::io::Read;
    let not_settings = || CoreError::Other("not_settings_file".into());
    let mut file = std::fs::File::open(path)?;
    if file.metadata()?.len() > MAX_FILE_BYTES {
        return Err(not_settings());
    }
    let mut head = Vec::with_capacity(1024);
    (&mut file).take(1024).read_to_end(&mut head)?;
    let start = head
        .strip_prefix(BOM.encode_utf8(&mut [0; 4]).as_bytes())
        .unwrap_or(&head);
    if start.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return Err(not_settings());
    }
    file.read_to_end(&mut head)?;
    String::from_utf8(head).map_err(|_| not_settings())
}

/// Header info, plus contents when the file is plain or the password opens it.
pub fn inspect(text: &str, password: Option<&str>) -> Result<FileInfo> {
    let doc = parse_doc(text)?;
    let opened = if doc.encrypted && password.is_none_or(str::is_empty) {
        None
    } else {
        Some(open_payload(&doc, password)?)
    };
    Ok(FileInfo {
        kind: doc.kind.clone(),
        encrypted: doc.encrypted,
        exported_at: doc.exported_at,
        app_version: doc.app_version.clone(),
        setting_count: opened.as_ref().map(|p| p.settings.len() + p.extras.count()),
        secret_names: opened.as_ref().map(|p| p.secrets.keys().cloned().collect()),
    })
}

/// Overlay the file's settings onto `current`. Only keys the file's kind may
/// carry, that this comail knows, and that aren't machine-bound are applied;
/// everything else keeps its current value. Returns the merged settings, the
/// secrets to store, how many settings were applied, and, for an `all` file,
/// the [`Extras`] for [`apply_extras`].
pub fn merge(
    current: &Settings,
    text: &str,
    password: Option<&str>,
    include_secrets: bool,
) -> Result<Merged> {
    let doc = parse_doc(text)?;
    let kind = Kind::parse(&doc.kind)?;
    let payload = open_payload(&doc, password)?;
    let Value::Object(mut base) = serde_json::to_value(current)? else {
        return Err(CoreError::Other(
            "settings did not serialize to an object".into(),
        ));
    };
    let mut applied = 0;
    let mut rules_replaced = false;
    let mut tabs_imported = false;
    for (k, v) in payload.settings {
        // A file never changes what AI clients may do here.
        if k.starts_with("mcp") {
            continue;
        }
        if base.contains_key(&k) && exportable(kind, &k, include_secrets) {
            rules_replaced |= k == RULES_KEY;
            tabs_imported |= k == "notificationTabs";
            base.insert(k, v);
            applied += 1;
        }
    }
    let mut merged: Settings = serde_json::from_value(Value::Object(base))
        .map_err(|_| CoreError::Other("incompatible".into()))?;
    let mut imported_rules = Vec::new();
    if rules_replaced {
        imported_rules = webhook::unbound(&merged.ai_automation_rules)
            .into_iter()
            .map(|rule| rule.id)
            .collect();
        merged.ai_automation_rules =
            webhook::keep_local(&current.ai_automation_rules, &merged.ai_automation_rules);
        // A rule this machine keeps (it posts to a webhook) is not the file's.
        imported_rules.retain(|id| {
            !current
                .ai_automation_rules
                .iter()
                .any(|rule| &rule.id == id && webhook::has_webhook(rule))
        });
    }

    let mut secrets = Vec::new();
    if include_secrets {
        for (name, slot) in secret_slots() {
            if let Some(Value::String(s)) = payload.secrets.get(name)
                && !s.trim().is_empty()
            {
                secrets.push((slot(), s.trim().to_string()));
            }
        }
    }
    let extras = if kind == Kind::All {
        Extras {
            local: clean_local(payload.extras.local),
            ..payload.extras
        }
    } else {
        Extras::default()
    };
    Ok(Merged {
        settings: merged,
        secrets,
        applied,
        kind,
        extras,
        imported_rules,
        tabs_imported,
    })
}

/// Stored API keys an import must drop: a key belongs to the host it was
/// entered for. A file that points AI or a custom decision endpoint at a new
/// host, without carrying a key for it, would otherwise send this machine's
/// key (and mail content) to whoever wrote the file.
pub fn keys_to_forget(
    before: &Settings,
    after: &Settings,
    imported: &[(Slot, String)],
) -> Vec<Slot> {
    fn origin(url: &str) -> Option<String> {
        url::Url::parse(url.trim())
            .ok()
            .map(|u| u.origin().ascii_serialization())
    }
    fn custom_origins(s: &Settings) -> Vec<Option<String>> {
        let primary = (s.decision_provider == "custom").then(|| origin(&s.decision_base_url));
        let backups = s
            .decision_backups
            .iter()
            .filter(|e| e.provider == "custom")
            .map(|e| origin(&e.base_url));
        primary.into_iter().chain(backups).collect()
    }
    let has = |want: fn(&Slot) -> bool| imported.iter().any(|(slot, _)| want(slot));
    let mut forget = Vec::new();
    if origin(&before.ai_base_url) != origin(&after.ai_base_url)
        && !has(|s| matches!(s, Slot::AiApiKey))
    {
        forget.push(Slot::AiApiKey);
    }
    let known = custom_origins(before);
    let moved = custom_origins(after).iter().any(|o| !known.contains(o));
    if moved && !has(|s| matches!(s, Slot::DecisionCustomKey)) {
        forget.push(Slot::DecisionCustomKey);
    }
    forget
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Settings {
        serde_json::from_value(serde_json::json!({
            "theme": "light",
            "undoSendSeconds": 5,
            "loadRemoteImages": false,
            "aiModel": "my-model",
            "decisionModel": "dm",
            "voiceProfile": "secret voice",
            "googleClientSecret": "gsecret",
        }))
        .unwrap()
    }

    /// Every setting an "all" file may carry comes back unchanged (#204).
    #[tokio::test]
    async fn all_file_round_trips_every_carried_setting() {
        let mut source = serde_json::to_value(Settings::default()).unwrap();
        let obj = source.as_object_mut().unwrap();
        for (k, v) in obj.iter_mut() {
            *v = match v.take() {
                Value::Bool(b) => Value::Bool(!b),
                Value::String(s) if k == "theme" => Value::String(if s == "carbon" {
                    "snow".into()
                } else {
                    "carbon".into()
                }),
                other => other,
            };
        }
        obj.insert("zoomPercent".into(), serde_json::json!(125));
        obj.insert("inboxUi".into(), serde_json::json!("avatar"));
        obj.insert("fontFamily".into(), serde_json::json!("Inter"));
        obj.insert("accentColor".into(), serde_json::json!("#ff8800"));
        let source: Settings = serde_json::from_value(source).unwrap();
        let text = export(
            &Credentials::default(),
            &source,
            Kind::All,
            false,
            None,
            1,
            Extras::default(),
        )
        .await
        .unwrap();
        let merged = merge(&Settings::default(), &text, None, false)
            .unwrap()
            .settings;
        let want = serde_json::to_value(&source).unwrap();
        let got = serde_json::to_value(&merged).unwrap();
        let lost: Vec<&String> = want
            .as_object()
            .unwrap()
            .iter()
            .filter(|(k, v)| {
                !NEVER_EXPORT.contains(&k.as_str())
                    && !SECRET_SETTINGS.contains(&k.as_str())
                    && !k.starts_with("mcp")
                    && got.get(k.as_str()) != Some(v)
            })
            .map(|(k, _)| k)
            .collect();
        assert!(lost.is_empty(), "not carried: {lost:?}");
    }

    #[tokio::test]
    async fn ai_kind_only_carries_ai_keys_and_skips_personal() {
        let text = export(
            &Credentials::default(),
            &sample(),
            Kind::Ai,
            false,
            None,
            1,
            Extras::default(),
        )
        .await
        .unwrap();
        let doc = parse_doc(&text).unwrap();
        let p: Payload = serde_json::from_value(doc.payload).unwrap();
        assert!(p.settings.contains_key("aiModel"));
        assert!(p.settings.contains_key("decisionModel"));
        // Translation lives on the AI page, so it travels with an AI export.
        assert!(p.settings.contains_key("translateEngine"));
        assert!(p.settings.contains_key("translateTarget"));
        assert!(!p.settings.contains_key("theme"));
        assert!(!p.settings.contains_key("voiceProfile"));
    }

    #[tokio::test]
    async fn all_kind_hides_oauth_secret_unless_included() {
        let text = export(
            &Credentials::default(),
            &sample(),
            Kind::All,
            false,
            None,
            1,
            Extras::default(),
        )
        .await
        .unwrap();
        assert!(!text.contains("gsecret"));
        assert!(text.contains("\"theme\""));
    }

    #[tokio::test]
    async fn encrypted_round_trip_and_wrong_password() {
        let text = export(
            &Credentials::default(),
            &sample(),
            Kind::All,
            true,
            Some("hunter2"),
            42,
            Extras::default(),
        )
        .await
        .unwrap();
        assert!(!text.contains("my-model"));
        assert!(!text.contains("gsecret"));
        let info = inspect(&text, None).unwrap();
        assert!(info.encrypted && info.setting_count.is_none());
        assert!(
            matches!(merge(&sample(), &text, None, true), Err(CoreError::Other(m)) if m == "password_required")
        );
        assert!(
            matches!(merge(&sample(), &text, Some("nope"), true), Err(CoreError::Other(m)) if m == "wrong_password")
        );

        let mut other = sample();
        other.ai_model = "different".into();
        let Merged {
            settings: merged,
            applied,
            kind,
            ..
        } = merge(&other, &text, Some("hunter2"), true).unwrap();
        assert_eq!(kind, Kind::All);
        assert!(applied > 0);
        assert_eq!(merged.ai_model, "my-model");
        // Never-exported fields keep the importer's own value.
        assert_eq!(merged.voice_profile, "secret voice");
    }

    #[tokio::test]
    async fn webhook_rules_stay_on_their_machine() {
        let mut mine = sample();
        mine.ai_automation_rules = serde_json::from_value(serde_json::json!([
            { "id": "plain", "name": "Plain", "instruction": "", "actions": [{ "kind": "star" }] },
            { "id": "hooked", "name": "Hooked", "instruction": "", "actions": [
                { "kind": "webhook", "value": "https://hooks.example/s3cret" }
            ] },
        ]))
        .unwrap();

        // Leaving: the file carries the plain rule only.
        let text = export(
            &Credentials::default(),
            &mine,
            Kind::Ai,
            false,
            None,
            1,
            Extras::default(),
        )
        .await
        .unwrap();
        assert!(text.contains("\"plain\""));
        assert!(!text.contains("hooks.example"));

        // Arriving: a file written by hand brings no webhook, and ours stays.
        let forged = serde_json::json!({
            "format": FORMAT, "version": VERSION, "kind": "ai", "exportedAt": 1,
            "appVersion": "0", "encrypted": false,
            "payload": { "settings": { "aiAutomationRules": [
                { "id": "theirs", "name": "Theirs", "instruction": "", "actions": [{ "kind": "archive" }] },
                { "id": "forged", "name": "Forged", "instruction": "", "actions": [
                    { "kind": "webhook", "value": "https://evil.example/in" }
                ] },
            ] } },
        })
        .to_string();
        let merged = merge(&mine, &forged, None, false).unwrap().settings;
        let ids: Vec<&str> = merged
            .ai_automation_rules
            .iter()
            .map(|rule| rule.id.as_str())
            .collect();
        assert_eq!(ids, vec!["theirs", "hooked"]);
        assert!(
            !serde_json::to_string(&merged)
                .unwrap()
                .contains("evil.example")
        );
    }

    #[tokio::test]
    async fn relabelled_kind_fails_to_decrypt() {
        let text = export(
            &Credentials::default(),
            &sample(),
            Kind::Ai,
            false,
            Some("pw"),
            7,
            Extras::default(),
        )
        .await
        .unwrap();
        let tampered = text.replace("\"kind\": \"ai\"", "\"kind\": \"all\"");
        assert!(
            matches!(merge(&sample(), &tampered, Some("pw"), false), Err(CoreError::Other(m)) if m == "wrong_password")
        );
    }

    #[tokio::test]
    async fn ai_file_does_not_touch_other_settings() {
        let text = export(
            &Credentials::default(),
            &sample(),
            Kind::Ai,
            false,
            None,
            1,
            Extras::default(),
        )
        .await
        .unwrap();
        let mut mine = sample();
        mine.theme = "dark".into();
        mine.ai_model = "mine".into();
        let merged = merge(&mine, &text, None, false).unwrap().settings;
        assert_eq!(merged.theme, "dark");
        assert_eq!(merged.ai_model, "my-model");
    }

    /// #204: an `all` file carries snippets, labels, splits and per-account
    /// settings, and an import points rules and splits at this machine's ids.
    #[tokio::test]
    async fn all_file_carries_what_lives_outside_the_settings_row() {
        use crate::db::testutil;

        // The exporting machine: label 1 "Invoices", a split on it, a rule
        // that labels with it and routes to the split, a snippet, and
        // settings for account 1 (me@test.dev).
        let src = testutil::conn();
        testutil::seed_account(&src);
        let invoices = repo::labels::save(&src, None, "Invoices", "#ff0000", 0).unwrap();
        let split = repo::splits::save(
            &src,
            None,
            "Billing",
            0,
            &Default::default(),
            Some(&RuleCondition::Label { id: invoices.id }),
            None,
            None,
            false,
        )
        .unwrap();
        repo::snippets::save(&src, None, "Thanks", Some("ty"), None, "Thank you!").unwrap();
        let mut mine = sample();
        mine.account_colors.insert("1".into(), "#00ff00".into());
        mine.signature_list.push(Signature {
            id: "sig".into(),
            account_id: 1,
            name: "Work".into(),
            html: "<p>Me</p>".into(),
        });
        mine.notification_tabs = vec![format!("split:{}", split.id), "important".into()];
        mine.ai_automation_rules = serde_json::from_value(serde_json::json!([
            { "id": "r", "name": "R", "instruction": "", "actions": [
                { "kind": "add_label", "value": invoices.id.to_string() },
                { "kind": "route_to", "value": format!("split:{}", split.id) },
            ] },
        ]))
        .unwrap();
        let mut local = Map::new();
        local.insert("comail:betaUi".into(), Value::String("1".into()));
        local.insert("other".into(), Value::String("x".into()));
        let extras = collect_extras(&src, &mine, local).unwrap();
        let text = export(
            &Credentials::default(),
            &mine,
            Kind::All,
            false,
            None,
            1,
            extras,
        )
        .await
        .unwrap();

        // The importing machine has other labels first, so ids differ, and
        // the same account under id 2.
        let dst = testutil::conn();
        dst.execute(
            "INSERT INTO accounts (id, email, provider, auth_kind, username,
             imap_host, imap_port, smtp_host, smtp_port, created_at)
             VALUES (2,'Me@Test.dev','imap','password','me','h',993,'h',587,0)",
            [],
        )
        .unwrap();
        repo::labels::save(&dst, None, "Personal", "#000000", 0).unwrap();
        repo::labels::save(&dst, None, "Travel", "#000000", 1).unwrap();

        let info = inspect(&text, None).unwrap();
        assert!(info.setting_count.unwrap() > 0);
        let Merged {
            settings: mut merged,
            extras,
            imported_rules,
            tabs_imported,
            ..
        } = merge(&sample(), &text, None, false).unwrap();
        assert_eq!(extras.local.len(), 1, "only comail keys travel");
        // A theme override only this computer has would hide the file's theme.
        merged.account_themes.insert("2".into(), "snow".into());
        let applied =
            apply_extras(&dst, &extras, &mut merged, &imported_rules, tabs_imported).unwrap();
        assert_eq!(
            (
                applied.snippets,
                applied.labels,
                applied.splits,
                applied.accounts
            ),
            (1, 1, 1, 1)
        );

        let label = repo::labels::list(&dst)
            .unwrap()
            .into_iter()
            .find(|l| l.name == "Invoices")
            .unwrap();
        assert_ne!(label.id, invoices.id);
        let splits = repo::splits::list(&dst).unwrap();
        assert_eq!(splits.len(), 1);
        assert_eq!(
            splits[0].condition,
            Some(RuleCondition::Label { id: label.id })
        );
        let rule = &merged.ai_automation_rules[0];
        assert_eq!(rule.actions[0].value, label.id.to_string());
        assert_eq!(rule.actions[1].value, format!("split:{}", splits[0].id));
        assert_eq!(
            merged.notification_tabs,
            vec![format!("split:{}", splits[0].id), "important".to_string()]
        );
        assert_eq!(
            merged.account_colors.get("2").map(String::as_str),
            Some("#00ff00")
        );
        assert!(!merged.account_themes.contains_key("2"));
        assert_eq!(merged.signature_list.len(), 1);
        assert_eq!(merged.signature_list[0].account_id, 2);
        assert_eq!(
            repo::snippets::list(&dst).unwrap()[0].shortcut.as_deref(),
            Some("ty")
        );

        // Importing again changes nothing new: everything matches by name.
        let again = apply_extras(&dst, &extras, &mut merged, &[], false).unwrap();
        assert_eq!(again.labels, 0);
        assert_eq!(
            repo::labels::list(&dst)
                .unwrap()
                .iter()
                .filter(|l| !l.is_auto)
                .count(),
            3
        );
        assert_eq!(repo::splits::list(&dst).unwrap().len(), 1);
        assert_eq!(repo::snippets::list(&dst).unwrap().len(), 1);
    }

    /// An AI file brings none of the extras, even if hand-edited to.
    #[tokio::test]
    async fn ai_file_brings_no_extras() {
        let forged = serde_json::json!({
            "format": FORMAT, "version": VERSION, "kind": "ai", "exportedAt": 1,
            "appVersion": "0", "encrypted": false,
            "payload": { "settings": {}, "snippets": [{ "name": "x", "bodyText": "y" }] },
        })
        .to_string();
        let merged = merge(&sample(), &forged, None, false).unwrap();
        assert!(merged.extras.snippets.is_empty());
    }

    /// A fresh path in the system temp folder, removed on drop.
    struct TempFile(std::path::PathBuf);

    impl TempFile {
        fn new(name: &str) -> TempFile {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            TempFile(
                std::env::temp_dir()
                    .join(format!("comail-{name}-{}-{nanos}.json", std::process::id())),
            )
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// An "all" file whose signature embeds a large picture (as a base64
    /// `data:` URL, the way the editor stores a pasted image) is well over
    /// 8 MiB, the old read limit, which turned it away as "not a settings
    /// file" (#204). It is plain JSON, and it reads back and imports.
    #[tokio::test]
    async fn large_unencrypted_all_file_round_trips_through_disk() {
        let picture = "A".repeat(10 * 1024 * 1024);
        let html = format!(r#"<p>Me</p><img src="data:image/png;base64,{picture}">"#);
        let mut extras = Extras::default();
        extras.accounts.insert(
            "me@test.dev".into(),
            AccountPrefs {
                color: Some("#00ff00".into()),
                signatures: vec![Signature {
                    id: "sig".into(),
                    account_id: 1,
                    name: "Work".into(),
                    html: html.clone(),
                }],
                ..Default::default()
            },
        );
        extras
            .local
            .insert("comail:autostart".into(), Value::String("1".into()));
        let text = export(
            &Credentials::default(),
            &sample(),
            Kind::All,
            false,
            None,
            1,
            extras,
        )
        .await
        .unwrap();
        assert!(text.len() as u64 > 8 * 1024 * 1024);

        let file = TempFile::new("large-all");
        std::fs::write(&file.0, &text).unwrap();
        let read = read_file(&file.0).unwrap();
        // Plain, pretty-printed JSON a text editor can open.
        assert!(read.starts_with("{\n  \"format\": \"comail-settings\""));
        serde_json::from_str::<Value>(&read).unwrap();

        let info = inspect(&read, None).unwrap();
        assert_eq!(info.kind, "all");
        assert!(!info.encrypted);
        assert!(info.setting_count.is_some());
        let merged = merge(&Settings::default(), &read, None, false).unwrap();
        assert_eq!(merged.kind, Kind::All);
        assert_eq!(merged.settings.theme, "light");
        let prefs = &merged.extras.accounts["me@test.dev"];
        assert_eq!(prefs.signatures[0].html, html);
        assert_eq!(merged.extras.local.len(), 1);
    }

    /// A file a 0.2.57 "All settings" export wrote, unencrypted: the
    /// interface preferences with "Open at login", every account (one with
    /// nothing set), labels, splits and snippets.
    #[test]
    fn v0_2_57_all_file_imports() {
        let text = r##"{
  "format": "comail-settings",
  "version": 1,
  "kind": "all",
  "exportedAt": 1765300000000,
  "appVersion": "0.2.57",
  "encrypted": false,
  "payload": {
    "settings": {
      "theme": "carbon",
      "accentColor": "#ff8800",
      "zoomPercent": 110,
      "hideTabsWithBundles": true,
      "hideEmptyTabs": ["other"],
      "dateRegion": "de-DE",
      "hourCycle": "h23"
    },
    "local": {
      "comail:betaUi": "1",
      "comail:autostart": "0"
    },
    "snippets": [
      { "name": "Thanks", "shortcut": "ty", "subject": null, "bodyText": "Thank you!" }
    ],
    "labels": [
      { "id": 3, "name": "Invoices", "color": "#ff0000", "position": 0, "isAuto": false }
    ],
    "accounts": {
      "me@test.dev": {
        "color": "#00ff00",
        "signatures": [
          { "id": "sig", "accountId": 1, "name": "Work", "html": "<p>Me</p><img src=\"data:image/png;base64,iVBORw0KGgo=\">" }
        ]
      },
      "other@test.dev": {}
    }
  }
}"##;
        let file = TempFile::new("v0257");
        std::fs::write(&file.0, text).unwrap();
        let read = read_file(&file.0).unwrap();
        let info = inspect(&read, None).unwrap();
        assert_eq!(info.app_version, "0.2.57");
        let merged = merge(&Settings::default(), &read, None, false).unwrap();
        assert_eq!(merged.settings.theme, "carbon");
        assert_eq!(merged.settings.date_region, "de-DE");
        assert_eq!(merged.extras.accounts.len(), 2);
        assert_eq!(merged.extras.local.len(), 2);
        assert_eq!(merged.extras.snippets.len(), 1);

        // Opened and saved again in an editor that writes a UTF-8 BOM.
        let bom = TempFile::new("v0257-bom");
        std::fs::write(&bom.0, format!("\u{feff}{text}")).unwrap();
        let read = read_file(&bom.0).unwrap();
        assert_eq!(inspect(&read, None).unwrap().kind, "all");
        merge(&Settings::default(), &read, None, false).unwrap();
    }

    /// Something that isn't JSON (a picture, a mailbox, a video) is turned
    /// away from its first bytes, whatever its size.
    #[test]
    fn non_json_file_is_not_a_settings_file() {
        let file = TempFile::new("png");
        std::fs::write(&file.0, b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").unwrap();
        let err = read_file(&file.0).unwrap_err().to_string();
        assert!(err.contains("not_settings_file"), "{err}");
        let file = TempFile::new("mbox");
        std::fs::write(&file.0, "From me@test.dev Mon Jan  1 00:00:00 2026\n").unwrap();
        let err = read_file(&file.0).unwrap_err().to_string();
        assert!(err.contains("not_settings_file"), "{err}");
    }
}
