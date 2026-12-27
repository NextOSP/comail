//! How a server proves that it is the one an app already knows.
//!
//! The server id is public and a certificate may be replaced, so neither shows
//! that a link with a new certificate leads to the same server. Each server
//! therefore has an Ed25519 key pair for life. It keeps the private key in its
//! encrypted store, backups included, and gives every device the public key at
//! login ([`DeviceLogin::server_key`](crate::connect::DeviceLogin)).
//!
//! An app that has a replica and follows a link to the server id it knows needs
//! no proof when the server shows the pinned certificate, or, if none is pinned,
//! a public one at the known address. Otherwise it asks for one *before* it
//! sends a password, a code, its token or an op. It accepts the proof when
//! 1. the signature over [`signed_bytes`] is valid for the key it knows,
//! 2. `fingerprint` is the certificate this connection shows, or, for a
//!    certificate from a public authority, `url` is the address it connected to.
//!
//! The second rule stops an impostor that passes the challenge on to the real
//! server: the real server signs its own certificate and address.
//!
//! Without a valid proof the app changes nothing and says so. A proof never
//! makes an app go on by itself after the certificate changed: it takes a link
//! the person opened.

use crate::connect::Fingerprint;
use serde::{Deserialize, Serialize};

/// `POST /v1/prove`. Needs no login.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProofRequest {
    /// 32 random bytes as hex, new for every request. Anything else is refused
    /// with `invalid`.
    pub challenge: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Proof {
    pub server_id: String,
    /// The certificate the server itself uses, or `None` when something in
    /// front of it handles TLS. Never taken from the request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<Fingerprint>,
    /// The server's address from its own settings, as it is in its links. Never
    /// taken from the request, its `Host` header included.
    pub url: String,
    /// Ed25519 over [`signed_bytes`], as hex.
    pub signature: String,
}

/// What a proof signs. The fields are separated by line breaks, which none of
/// them can hold.
pub fn signed_bytes(
    challenge: &str,
    server_id: &str,
    fingerprint: Option<&Fingerprint>,
    url: &str,
) -> Vec<u8> {
    format!(
        "slim-server-proof-1\n{challenge}\n{server_id}\n{}\n{}",
        fingerprint.map_or("", Fingerprint::as_str),
        url.trim_end_matches('/'),
    )
    .into_bytes()
}
