//! What a server says about itself.

use serde::{Deserialize, Serialize};

/// `GET /v1/info`. Needs no login, so it says nothing about the owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    /// Random letters and digits, made at first start and kept for the server's
    /// life: across restores, new addresses and moves to another machine. It is
    /// no secret and proves nothing by itself.
    ///
    /// An app remembers it with its replica. A link to the same id leads to the
    /// same server when it shows the pinned certificate or a proof
    /// ([`crate::prove`]); the app then saves the address and goes on. Another
    /// id at a known address is another server: the app stops, says so, and keeps its
    /// replica and outbox. It asks again after every lost connection, before it
    /// sends its token.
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
