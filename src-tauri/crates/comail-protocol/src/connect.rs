//! Connecting a device: links, certificate fingerprints, the recovery key.

use crate::blob::{hex, is_sha256};
use crate::secret::Secret;
use serde::{Deserialize, Serialize};
use std::fmt;

/// The SHA-256 of the server's TLS certificate (the leaf, DER bytes) as 64
/// lowercase hex digits.
///
/// An app that was given a fingerprint accepts exactly that certificate and
/// nothing else: public authorities, host names and expiry dates don't count.
/// When the server presents another certificate, the app stops before it sends
/// anything, its token included, and says so. It offers no way to go on; the
/// person opens a new link from the server instead (see [`crate::prove`]). A server that makes its
/// own certificate must therefore keep it.
///
/// Without a fingerprint an app accepts only certificates from a public
/// authority. Plain `http` is accepted only for this computer (`localhost`,
/// `127.0.0.1`, `[::1]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Fingerprint(String);

impl Fingerprint {
    /// Also reads the `AB:CD:…` form other tools print.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().replace(':', "").to_ascii_lowercase();
        is_sha256(&text).then_some(Fingerprint(text))
    }

    pub fn from_digest(digest: &[u8; 32]) -> Self {
        Fingerprint(hex(digest))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for Fingerprint {
    type Error = &'static str;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        Fingerprint::parse(&text).ok_or("not a certificate fingerprint")
    }
}

impl From<Fingerprint> for String {
    fn from(fingerprint: Fingerprint) -> String {
        fingerprint.0
    }
}

/// What a link or QR code is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LinkKind {
    /// Makes the person who opens it the owner of a new server.
    Setup,
    /// Adds a device to a server that has an owner.
    Pair,
}

/// A setup link or pairing code:
/// `slimemail://setup?server=<address>&id=<server id>&code=<code>&fp=<fingerprint>`
/// (or `slimemail://pair?…`). `fp` is left out when the server has a certificate
/// from a public authority. The code works once and expires, but until then
/// the link is as good as a password. A later form of the link would carry `v`
/// with a number above 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectLink {
    pub kind: LinkKind,
    /// The server's address, without a trailing slash.
    pub url: String,
    /// See [`crate::info::ServerInfo::server_id`]. Lets an app that has a
    /// replica see at once whether the link is for the server it knows.
    /// Servers always put it in.
    pub server_id: Option<String>,
    pub code: Secret,
    pub fingerprint: Option<Fingerprint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkError {
    NotALink,
    /// Made by a newer server.
    NewerVersion,
    /// It has a fingerprint that can't be read. Never treat this as a link
    /// without one: that would drop the protection.
    BadFingerprint,
}

const SCHEME: &str = "slimemail://";
const LINK_VERSION: &str = "1";

impl ConnectLink {
    pub fn to_link(&self) -> String {
        let kind = match self.kind {
            LinkKind::Setup => "setup",
            LinkKind::Pair => "pair",
        };
        let mut link = format!(
            "{SCHEME}{kind}?server={}&code={}",
            escape(&self.url),
            escape(self.code.expose())
        );
        if let Some(id) = &self.server_id {
            link.push_str("&id=");
            link.push_str(&escape(id));
        }
        if let Some(fingerprint) = &self.fingerprint {
            link.push_str("&fp=");
            link.push_str(fingerprint.as_str());
        }
        link
    }

    pub fn parse(text: &str) -> Result<Self, LinkError> {
        let rest = text
            .trim()
            .strip_prefix(SCHEME)
            .ok_or(LinkError::NotALink)?;
        let (kind, query) = rest.split_once('?').ok_or(LinkError::NotALink)?;
        let kind = match kind.trim_end_matches('/') {
            "setup" => LinkKind::Setup,
            "pair" => LinkKind::Pair,
            _ => return Err(LinkError::NotALink),
        };
        let mut fields: [Option<String>; 5] = Default::default();
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let Some(slot) = ["v", "server", "code", "fp", "id"]
                .iter()
                .position(|k| *k == key)
            else {
                continue;
            };
            // A repeated field could show one server and connect to another.
            if fields[slot].is_some() {
                return Err(LinkError::NotALink);
            }
            fields[slot] = Some(unescape(value).ok_or(LinkError::NotALink)?);
        }
        let [version, url, code, fingerprint, server_id] = fields;
        if version.is_some_and(|v| v != LINK_VERSION) {
            return Err(LinkError::NewerVersion);
        }
        let url = url.filter(|u| !u.is_empty()).ok_or(LinkError::NotALink)?;
        Ok(ConnectLink {
            kind,
            url: url.trim_end_matches('/').to_owned(),
            server_id: server_id.filter(|id| !id.is_empty()),
            code: Secret::new(code.filter(|c| !c.is_empty()).ok_or(LinkError::NotALink)?),
            fingerprint: fingerprint
                .map(|f| Fingerprint::parse(&f).ok_or(LinkError::BadFingerprint))
                .transpose()?,
        })
    }
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn unescape(text: &str) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let high = (bytes.next()? as char).to_digit(16)?;
            let low = (bytes.next()? as char).to_digit(16)?;
            out.push((high * 16 + low) as u8);
        } else {
            out.push(byte);
        }
    }
    String::from_utf8(out).ok()
}

/// `POST /v1/setup`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupRequest {
    /// From the setup link.
    pub code: Secret,
    pub login: String,
    pub password: Secret,
    pub device_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupReply {
    #[serde(flatten)]
    pub device: DeviceLogin,
    /// The app shows it and asks the person to keep it. The owner can read it
    /// again ([`RecoveryKeyReply`]) until they confirm that they have it.
    pub recovery_key: RecoveryKey,
}

/// `POST /v1/login`: the owner signs in on a device with the password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginRequest {
    pub login: String,
    pub password: Secret,
    /// The computer's or phone's own name. It stays the same when the app is
    /// installed again, so the person can tell which login is the old one.
    pub device_name: String,
}

/// An entry of `GET /v1/devices`. `DELETE /v1/devices/{id}` revokes one, and
/// `POST /v1/logout` the one that asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    pub name: String,
    /// ms since 1970.
    pub created_at: i64,
    pub last_seen: i64,
    /// The device that asks.
    pub current: bool,
}

/// `POST /v1/password`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordChange {
    pub current: Secret,
    pub new: Secret,
}

/// `GET /v1/recovery-key`, until `POST /v1/recovery-key/confirm`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryKeyReply {
    pub recovery_key: RecoveryKey,
}

/// `POST /v1/pairing`, from a device that is already connected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingReply {
    /// A complete [`ConnectLink`], to show as a QR code or copy.
    pub link: Secret,
    /// ms since 1970.
    pub expires_at: i64,
}

/// `POST /v1/pairing/claim`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaimRequest {
    pub code: Secret,
    /// See [`LoginRequest::device_name`].
    pub device_name: String,
}

/// A device's login. The token is sent once and kept in the system's keychain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceLogin {
    pub device_id: String,
    /// See [`crate::info::ServerInfo::server_id`].
    pub server_id: String,
    /// The server's Ed25519 public key, 32 bytes as hex: see [`crate::prove`].
    pub server_key: String,
    /// The owner's name on this server, to show in the app.
    pub login: String,
    pub token: Secret,
}

/// Opens the server's encrypted data and backups when the server itself is
/// lost. 256 random bits, written as 13 groups of 4 characters. The server
/// erases its readable copy once the owner confirms having kept the key.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RecoveryKey([u8; 32]);

/// Digits and capitals without I, L, O and U, which are easy to misread.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

impl RecoveryKey {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        RecoveryKey(bytes)
    }

    pub fn bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// The form a person writes down.
    pub fn to_text(&self) -> String {
        // 256 bits and a 4-bit check make 52 characters of 5 bits.
        let mut text = String::with_capacity(64);
        let mut bits: u32 = 0;
        let mut held = 0;
        let mut count = 0;
        let mut push = |value: u32, width: u32| {
            bits = (bits << width) | value;
            held += width;
            while held >= 5 {
                held -= 5;
                if count > 0 && count % 4 == 0 {
                    text.push('-');
                }
                text.push(ALPHABET[(bits >> held) as usize & 31] as char);
                count += 1;
                bits &= (1 << held) - 1;
            }
        };
        for byte in self.0 {
            push(byte.into(), 8);
        }
        push(check(&self.0).into(), 4);
        text
    }

    /// Reads what a person typed: spaces, dashes and case don't matter, and
    /// O, I and L count as 0, 1 and 1. `None` when it isn't a whole key; the
    /// check at the end notices about 15 of 16 mistakes.
    pub fn parse(text: &str) -> Option<Self> {
        let mut bytes = Vec::with_capacity(33);
        let mut bits: u32 = 0;
        let mut held = 0;
        let mut count = 0;
        for c in text.chars() {
            let c = match c.to_ascii_uppercase() {
                '-' | ' ' | '\n' | '\t' | '\r' => continue,
                'O' => '0',
                'I' | 'L' => '1',
                c => c,
            };
            let value = ALPHABET.iter().position(|a| *a as char == c)? as u32;
            count += 1;
            bits = (bits << 5) | value;
            held += 5;
            if held >= 8 {
                held -= 8;
                bytes.push((bits >> held) as u8);
                bits &= (1 << held) - 1;
            }
        }
        if count != 52 {
            return None;
        }
        let key: [u8; 32] = bytes.try_into().ok()?;
        (bits as u8 == check(&key)).then_some(RecoveryKey(key))
    }
}

/// A 4-bit CRC (x⁴ + x + 1).
fn check(bytes: &[u8]) -> u8 {
    let mut crc = 0u8;
    for byte in bytes {
        for bit in (0..8).rev() {
            let carry = (crc >> 3) ^ ((byte >> bit) & 1);
            crc = ((crc << 1) & 0xF) ^ if carry == 1 { 0b0011 } else { 0 };
        }
    }
    crc
}

impl fmt::Debug for RecoveryKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RecoveryKey(hidden)")
    }
}

impl TryFrom<String> for RecoveryKey {
    type Error = &'static str;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        RecoveryKey::parse(&text).ok_or("not a recovery key")
    }
}

impl From<RecoveryKey> for String {
    fn from(key: RecoveryKey) -> String {
        key.to_text()
    }
}
