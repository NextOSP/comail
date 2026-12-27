//! What a server says about itself.

use serde::{Deserialize, Serialize};

/// `GET /v1/info`. Needs no login, so it says nothing about the owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    /// Random, made at first start, kept for the server's life and across a
    /// restore. An app that finds another id at a known address stops syncing.
    pub server_id: String,
    /// The oldest and newest [`crate::PROTOCOL`] this server speaks.
    pub protocol_min: u32,
    pub protocol_max: u32,
    /// The server's version, for people.
    pub version: String,
    /// No owner yet: the server waits for its setup link to be opened.
    pub needs_setup: bool,
    /// The server's clock (ms since 1970), so an app can notice that its own
    /// is wrong.
    pub now: i64,
}

impl ServerInfo {
    /// The newest version both sides speak.
    pub fn common_protocol(&self, client_min: u32, client_max: u32) -> Option<u32> {
        let version = self.protocol_max.min(client_max);
        (version >= self.protocol_min && version >= client_min).then_some(version)
    }
}
