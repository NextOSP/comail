//! Files (attachments) travel apart from the JSON.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Names a file by its content: the SHA-256 of the bytes as 64 lowercase hex
/// digits. Uploading the same file twice is harmless, and the server checks
/// the bytes against the id before it keeps them.
///
/// An upload that nothing refers to is deleted after a day. An app therefore
/// uploads a file before the op that uses it, and uploads it again when the
/// op is refused with [`crate::error::ErrorCode::NotFound`].
///
/// A server never takes a file path from a client and never sends one.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct BlobId(String);

impl BlobId {
    pub fn parse(text: &str) -> Option<Self> {
        is_sha256(text).then(|| BlobId(text.to_owned()))
    }

    /// From a SHA-256 digest.
    pub fn from_digest(digest: &[u8; 32]) -> Self {
        BlobId(hex(digest))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for BlobId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for BlobId {
    type Error = &'static str;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        BlobId::parse(&text).ok_or("not a blob id")
    }
}

impl From<BlobId> for String {
    fn from(id: BlobId) -> String {
        id.0
    }
}

/// A file of a draft. It replaces the `filePath` entries of `save_draft`'s
/// `attachments` whenever that command crosses the network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlobFile {
    pub blob: BlobId,
    pub filename: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
}

pub(crate) fn is_sha256(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
