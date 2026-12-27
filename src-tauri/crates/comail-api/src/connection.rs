//! Where a copy's server is, and how to recognise it.

use crate::replica::TransportError;
use async_trait::async_trait;
use comail_core::Core;
use comail_core::error::Result;
use comail_protocol::connect::Fingerprint;
use comail_protocol::info::ServerInfo;
use comail_protocol::prove::{Proof, ProofRequest, signed_bytes};
use ring::signature::{ED25519, UnparsedPublicKey};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

const KEY: &str = "server_connection";

/// Kept in the copy's database. The device's token is not in it: that belongs
/// in the system's keychain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    /// Without a trailing slash.
    pub url: String,
    /// `None`: the server has a certificate from a public authority.
    pub fingerprint: Option<Fingerprint>,
    pub server_id: String,
    /// See [`comail_protocol::prove`].
    pub server_key: String,
    pub device_id: String,
    pub login: String,
}

/// What a server says before anyone logs in.
#[async_trait]
pub trait Introduce: Send + Sync {
    async fn info(&self) -> std::result::Result<ServerInfo, TransportError>;
    async fn prove(&self, request: &ProofRequest) -> std::result::Result<Proof, TransportError>;
}

/// Who answers at an address a link leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// The known server. The record has its present address and certificate.
    Server(Connection),
    /// Another server. This copy and what waits in it don't belong there.
    OtherServer,
    /// It claims to be the known server and can't show it: an impostor, or a
    /// server set up again without its backup.
    Unproven,
}

impl Connection {
    /// Find out whether `server`, reached at `url`, is the known one. Ask before
    /// sending it anything: a password, a code, the token or an op.
    /// `fingerprint` is the certificate the connection shows, or `None` when a
    /// public authority vouches for it.
    pub async fn recognise(
        &self,
        server: &dyn Introduce,
        url: &str,
        fingerprint: Option<Fingerprint>,
    ) -> std::result::Result<Found, TransportError> {
        if server.info().await?.server_id != self.server_id {
            return Ok(Found::OtherServer);
        }
        let url = url.trim_end_matches('/').to_owned();
        // TLS showed that it holds the pinned certificate's key, or that it
        // owns the known address. The id alone shows nothing.
        let known = match &self.fingerprint {
            Some(pin) => fingerprint.as_ref() == Some(pin),
            None => fingerprint.is_none() && url == self.url,
        };
        if !known {
            let challenge: [u8; 32] = rand::random();
            let request = ProofRequest {
                challenge: challenge.iter().map(|b| format!("{b:02x}")).collect(),
            };
            let proof = match server.prove(&request).await {
                Ok(proof) => proof,
                // An answer that isn't a proof, as opposed to no answer.
                Err(TransportError::Refused(e)) if !e.code.is_temporary() => {
                    return Ok(Found::Unproven);
                }
                Err(e) => return Err(e),
            };
            if !self.is_proof(&request.challenge, &proof, &url, fingerprint.as_ref()) {
                return Ok(Found::Unproven);
            }
        }
        Ok(Found::Server(Connection {
            url,
            fingerprint,
            ..self.clone()
        }))
    }

    fn is_proof(
        &self,
        challenge: &str,
        proof: &Proof,
        url: &str,
        fingerprint: Option<&Fingerprint>,
    ) -> bool {
        // An impostor can pass the challenge on to the real server. That one
        // signs its own certificate and address, which aren't these.
        let about_this_connection = match fingerprint {
            Some(shown) => proof.fingerprint.as_ref() == Some(shown),
            None => proof.url.trim_end_matches('/') == url,
        };
        let (Some(key), Some(signature)) = (unhex(&self.server_key), unhex(&proof.signature))
        else {
            return false;
        };
        let signed = signed_bytes(
            challenge,
            &self.server_id,
            proof.fingerprint.as_ref(),
            &proof.url,
        );
        about_this_connection
            && UnparsedPublicKey::new(&ED25519, key)
                .verify(&signed, &signature)
                .is_ok()
    }

    pub async fn load(core: &Core) -> Result<Option<Self>> {
        let text: Option<String> = core
            .db
            .read(|c| {
                Ok(c.query_row(
                    "SELECT value FROM app_settings WHERE key = ?1",
                    [KEY],
                    |r| r.get(0),
                )
                .optional()?)
            })
            .await?;
        Ok(text.map(|t| serde_json::from_str(&t)).transpose()?)
    }

    pub async fn save(&self, core: &Core) -> Result<()> {
        let text = serde_json::to_string(self)?;
        core.db
            .write(move |c| {
                c.execute(
                    "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
                     ON CONFLICT DO UPDATE SET value = excluded.value",
                    [KEY, &text],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn forget(core: &Core) -> Result<()> {
        core.db
            .write(|c| {
                c.execute("DELETE FROM app_settings WHERE key = ?1", [KEY])?;
                Ok(())
            })
            .await
    }
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.is_ascii() || !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use comail_protocol::error::{ApiError, ErrorCode};
    use ring::signature::{Ed25519KeyPair, KeyPair};

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn certificate(c: &str) -> Fingerprint {
        Fingerprint::parse(&c.repeat(64)).unwrap()
    }

    struct Host {
        id: &'static str,
        /// `None`: it can't sign.
        key: Option<Ed25519KeyPair>,
        fingerprint: Option<Fingerprint>,
        url: &'static str,
    }

    fn host(key: u8, fingerprint: Option<&str>, url: &'static str) -> Host {
        Host {
            id: "mine",
            key: Some(Ed25519KeyPair::from_seed_unchecked(&[key; 32]).unwrap()),
            fingerprint: fingerprint.map(certificate),
            url,
        }
    }

    #[async_trait]
    impl Introduce for Host {
        async fn info(&self) -> std::result::Result<ServerInfo, TransportError> {
            Ok(ServerInfo {
                server_id: self.id.into(),
                protocol_min: 1,
                protocol_max: 1,
                version: "1".into(),
                needs_setup: false,
                now: 0,
            })
        }

        async fn prove(&self, r: &ProofRequest) -> std::result::Result<Proof, TransportError> {
            let Some(key) = &self.key else {
                return Err(TransportError::Refused(ApiError::new(
                    ErrorCode::NotFound,
                    "",
                )));
            };
            let signed = signed_bytes(&r.challenge, self.id, self.fingerprint.as_ref(), self.url);
            Ok(Proof {
                server_id: self.id.into(),
                fingerprint: self.fingerprint.clone(),
                url: self.url.into(),
                signature: hex(key.sign(&signed).as_ref()),
            })
        }
    }

    fn known(fingerprint: Option<&str>) -> Connection {
        let key = Ed25519KeyPair::from_seed_unchecked(&[1; 32]).unwrap();
        Connection {
            url: "https://old".into(),
            fingerprint: fingerprint.map(certificate),
            server_id: "mine".into(),
            server_key: hex(key.public_key().as_ref()),
            device_id: "d".into(),
            login: "me".into(),
        }
    }

    async fn at(known: &Connection, host: &Host, url: &str, shown: Option<&str>) -> Found {
        known
            .recognise(host, url, shown.map(certificate))
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn the_same_server_is_found_again() {
        let pinned = known(Some("a"));
        // A new address, the same certificate: no proof needed.
        let mut silent = host(1, Some("a"), "https://new");
        silent.key = None;
        let Found::Server(now) = at(&pinned, &silent, "https://new/", Some("a")).await else {
            panic!("the pinned certificate is enough");
        };
        assert_eq!(now.url, "https://new");
        assert_eq!(now.device_id, "d");
        // Restored from its backup, with a new certificate.
        let restored = host(1, Some("b"), "https://new");
        let Found::Server(now) = at(&pinned, &restored, "https://new", Some("b")).await else {
            panic!("the key proves it");
        };
        assert_eq!(now.fingerprint, Some(certificate("b")));
        // Now behind a proxy with a public certificate.
        let public = host(1, None, "https://mail.example");
        assert!(matches!(
            at(&pinned, &public, "https://mail.example", None).await,
            Found::Server(Connection {
                fingerprint: None,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn impostors_and_empty_servers_are_not() {
        let pinned = known(Some("a"));
        // It passes the challenge on to the real server, which has "a".
        let relayed = host(1, Some("a"), "https://old");
        assert_eq!(
            at(&pinned, &relayed, "https://evil", Some("e")).await,
            Found::Unproven
        );
        // The same with a public certificate for its own address, also against
        // a server that has one.
        assert_eq!(
            at(&pinned, &relayed, "https://evil", None).await,
            Found::Unproven
        );
        let public = known(None);
        let relayed = host(1, None, "https://old");
        assert_eq!(
            at(&public, &relayed, "https://evil", None).await,
            Found::Unproven
        );
        // Set up again without the backup: another key, or none.
        let rebuilt = host(2, Some("b"), "https://old");
        assert_eq!(
            at(&pinned, &rebuilt, "https://old", Some("b")).await,
            Found::Unproven
        );
        let mut mute = host(1, Some("b"), "https://old");
        mute.key = None;
        assert_eq!(
            at(&pinned, &mute, "https://old", Some("b")).await,
            Found::Unproven
        );
        let mut other = host(1, Some("a"), "https://old");
        other.id = "other";
        assert_eq!(
            at(&pinned, &other, "https://old", Some("a")).await,
            Found::OtherServer
        );
    }
}
