//! The in-app notice: a short message the project publishes in NOTIFICATION.md
//! at the root of the repository (a rename, a breaking change, a security
//! fix). The app fetches the raw file next to its update check and shows each
//! notice once; parsing and the "seen" bookkeeping live in the frontend.

use std::sync::OnceLock;
use std::time::Duration;

use crate::error::{CoreError, Result};

/// Where the notice lives. GitHub redirects this address if the repository
/// moves, and the client follows https redirects.
pub const NOTICE_URL: &str =
    "https://raw.githubusercontent.com/NextOSP/comail/master/NOTIFICATION.md";

/// A notice is a few lines; anything bigger is not one.
const MAX_BYTES: usize = 16 * 1024;

fn http() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 5 || attempt.url().scheme() != "https" {
                    attempt.stop()
                } else {
                    attempt.follow()
                }
            }))
            .user_agent(concat!("comail/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("notice http client")
    })
}

/// The notice file's text, or `None` when there is no notice (the file is
/// missing or empty).
pub async fn fetch_notice_markdown() -> Result<Option<String>> {
    let resp = http()
        .get(NOTICE_URL)
        .send()
        .await
        .map_err(|e| CoreError::Network(e.to_string()))?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !resp.status().is_success() {
        return Err(CoreError::Network(format!(
            "notice: HTTP {}",
            resp.status()
        )));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| CoreError::Network(e.to_string()))?;
    Ok(notice_text(&bytes))
}

fn notice_text(bytes: &[u8]) -> Option<String> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let text = String::from_utf8_lossy(bytes).trim().to_string();
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_or_oversized_files_are_no_notice() {
        assert_eq!(notice_text(b"  \n "), None);
        assert_eq!(notice_text(&vec![b'a'; MAX_BYTES + 1]), None);
        assert_eq!(notice_text(b"\n# Hello\n").as_deref(), Some("# Hello"));
    }
}
