//! Open tracking: a tiny image in a sent message, whose address names it.
//!
//! The image is served from the server's *opens address*, which is public and
//! answers nothing else. A request for it says that the message was probably
//! opened, and never by whom.

use serde::{Deserialize, Serialize};

/// Letters in a token: 128 random bits as lowercase hex.
pub const TOKEN_LEN: usize = 32;

/// The image: one transparent pixel. Every request for an image gets exactly
/// this, whether its token is known, unknown or malformed.
pub const IMAGE: &[u8; 43] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";

/// Whether `text` has a token's form. It says nothing about the token existing.
pub fn is_token(text: &str) -> bool {
    text.len() == TOKEN_LEN && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The image's address. `base` has no slash at its end.
pub fn image_url(base: &str, token: &str) -> String {
    format!("{base}/o/{token}.gif")
}

/// `POST /v1/opens/check`: the reply. A server that is too old answers 404.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpensCheck {
    /// The address that was asked, or `None` when the server has none.
    pub address: Option<String>,
    pub result: OpensResult,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpensResult {
    Works,
    /// The server was started without an opens address.
    NoAddress,
    /// No answer. From elsewhere it may still work: some routers don't let a
    /// machine reach its own public address.
    NotReachable,
    /// Mail apps would refuse the certificate too.
    WrongCertificate,
    /// Something else answers there.
    OtherAnswer,
    /// From a newer version.
    #[serde(other)]
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lowercase_hex_of_the_right_length_is_a_token() {
        let token = "0123456789abcdef0123456789abcdef";
        assert!(is_token(token));
        for wrong in [
            "",
            &token[1..],
            &format!("{token}0"),
            &token.to_uppercase(),
            &token.replace('0', "g"),
            &token.replace('0', "/"),
        ] {
            assert!(!is_token(wrong), "{wrong}");
        }
        assert_eq!(
            image_url("https://o.test/x", token),
            format!("https://o.test/x/o/{token}.gif")
        );
    }

    #[test]
    fn a_newer_result_is_still_a_reply() {
        let reply: OpensCheck =
            serde_json::from_str(r#"{"address":null,"result":"something_new"}"#).unwrap();
        assert_eq!(reply.result, OpensResult::Unknown);
    }
}
