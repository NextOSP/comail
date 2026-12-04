//! Settings export/import: a portable JSON file a user can keep as a backup
//! or hand to a friend ("here's my AI setup").
//!
//! Two kinds:
//! - `ai`: the AI section only (endpoint, models, tiers, decision provider,
//!   categories, automation rules, embeddings, translation) plus,
//!   optionally, the AI keys.
//! - `all`: every app setting that makes sense on another machine, plus,
//!   optionally, the AI keys and OAuth app secrets.
//!
//! Never exported: anything tied to this user's mail accounts (signatures,
//! per-account colors/themes/names), the learned writing-voice profile, mail
//! passwords/OAuth tokens, the local MCP token, and rules that post to a
//! webhook (see [`crate::webhook`]): a file brings none in, and an import
//! leaves the importer's own in place.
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

use crate::accounts::credentials::{self, Slot};
use crate::error::{CoreError, Result};
use crate::models::Settings;
use crate::webhook;

pub const FORMAT: &str = "comail-settings";
pub const VERSION: u32 = 1;
const PBKDF2_ITERATIONS: u32 = 600_000;
const SALT_LEN: usize = 16;
/// Upper bound when reading a file: settings are a few KB; this rejects
/// accidentally picked mailboxes or videos before parsing.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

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
const NEVER_EXPORT: &[&str] = &[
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
const SECRET_SETTINGS: &[&str] = &["googleClientSecret", "msClientSecret"];

fn in_ai_section(key: &str) -> bool {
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
    settings: &Settings,
    kind: Kind,
    include_secrets: bool,
    password: Option<&str>,
    now_ms: i64,
) -> Result<String> {
    let mut settings = settings.clone();
    settings.ai_automation_rules = webhook::unbound(&settings.ai_automation_rules);
    let Value::Object(all) = serde_json::to_value(&settings)? else {
        return Err(CoreError::Other(
            "settings did not serialize to an object".into(),
        ));
    };
    let mut payload = Payload::default();
    for (k, v) in all {
        if exportable(kind, &k, include_secrets) {
            payload.settings.insert(k, v);
        }
    }
    if include_secrets {
        for (name, slot) in secret_slots() {
            if let Ok(secret) = credentials::load_async(0, slot()).await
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
    let doc: FileDoc =
        serde_json::from_str(text).map_err(|_| CoreError::Other("not_settings_file".into()))?;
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

pub fn read_file(path: &std::path::Path) -> Result<String> {
    let meta = std::fs::metadata(path)?;
    if meta.len() > MAX_FILE_BYTES {
        return Err(CoreError::Other("not_settings_file".into()));
    }
    Ok(std::fs::read_to_string(path)?)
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
        setting_count: opened.as_ref().map(|p| p.settings.len()),
        secret_names: opened.as_ref().map(|p| p.secrets.keys().cloned().collect()),
    })
}

/// Overlay the file's settings onto `current`. Only keys the file's kind may
/// carry, that this comail knows, and that aren't machine-bound are applied;
/// everything else keeps its current value. Returns the merged settings, the
/// secrets to store, and how many settings were applied.
pub fn merge(
    current: &Settings,
    text: &str,
    password: Option<&str>,
    include_secrets: bool,
) -> Result<(Settings, Vec<(Slot, String)>, usize, Kind)> {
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
    for (k, v) in payload.settings {
        // A file never changes what AI clients may do here.
        if k.starts_with("mcp") {
            continue;
        }
        if base.contains_key(&k) && exportable(kind, &k, include_secrets) {
            rules_replaced |= k == RULES_KEY;
            base.insert(k, v);
            applied += 1;
        }
    }
    let mut merged: Settings = serde_json::from_value(Value::Object(base))
        .map_err(|_| CoreError::Other("incompatible".into()))?;
    if rules_replaced {
        merged.ai_automation_rules =
            webhook::keep_local(&current.ai_automation_rules, &merged.ai_automation_rules);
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
    Ok((merged, secrets, applied, kind))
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

    #[tokio::test]
    async fn ai_kind_only_carries_ai_keys_and_skips_personal() {
        let text = export(&sample(), Kind::Ai, false, None, 1).await.unwrap();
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
        let text = export(&sample(), Kind::All, false, None, 1).await.unwrap();
        assert!(!text.contains("gsecret"));
        assert!(text.contains("\"theme\""));
    }

    #[tokio::test]
    async fn encrypted_round_trip_and_wrong_password() {
        let text = export(&sample(), Kind::All, true, Some("hunter2"), 42)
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
        let (merged, _, applied, kind) = merge(&other, &text, Some("hunter2"), true).unwrap();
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
        let text = export(&mine, Kind::Ai, false, None, 1).await.unwrap();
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
        let (merged, _, _, _) = merge(&mine, &forged, None, false).unwrap();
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
        let text = export(&sample(), Kind::Ai, false, Some("pw"), 7)
            .await
            .unwrap();
        let tampered = text.replace("\"kind\": \"ai\"", "\"kind\": \"all\"");
        assert!(
            matches!(merge(&sample(), &tampered, Some("pw"), false), Err(CoreError::Other(m)) if m == "wrong_password")
        );
    }

    #[tokio::test]
    async fn ai_file_does_not_touch_other_settings() {
        let text = export(&sample(), Kind::Ai, false, None, 1).await.unwrap();
        let mut mine = sample();
        mine.theme = "dark".into();
        mine.ai_model = "mine".into();
        let (merged, _, _, _) = merge(&mine, &text, None, false).unwrap();
        assert_eq!(merged.theme, "dark");
        assert_eq!(merged.ai_model, "my-model");
    }
}
