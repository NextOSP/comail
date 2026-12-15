//! The in-app notice: a short message the project publishes in NOTIFICATION.md
//! at the root of the repository (a rename, a breaking change, a security
//! fix). The app fetches the raw file next to its update check and shows each
//! notice once; parsing and the "seen" bookkeeping live in the frontend.

use std::sync::OnceLock;
use std::time::Duration;

use crate::error::{CoreError, Result};

/// Where the notice lives, tried in order. The repository is moving from
/// NextOSP/comail to DeanOpen/slimemail: until it does, the new address
/// answers 404 and the old one has the file; after the move the new one
/// answers and the old one redirects to it (the client follows https
/// redirects). Keep the same list as the updater endpoints in tauri.conf.json.
pub const NOTICE_URLS: [&str; 2] = [
    "https://raw.githubusercontent.com/DeanOpen/slimemail/master/NOTIFICATION.md",
    "https://raw.githubusercontent.com/NextOSP/comail/master/NOTIFICATION.md",
];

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
/// missing or empty). Asks every address in NOTICE_URLS at once and takes the
/// first in list order that has the file; a 404 everywhere means no notice.
pub async fn fetch_notice_markdown() -> Result<Option<String>> {
    pick_notice(futures::future::join_all(NOTICE_URLS.map(fetch_one)).await)
}

/// The first answer, in NOTICE_URLS order, that has the file. Otherwise no
/// notice if every address answered 404, or the last error.
fn pick_notice(answers: Vec<Result<Option<Vec<u8>>>>) -> Result<Option<String>> {
    let mut error = None;
    for answer in answers {
        match answer {
            Ok(Some(bytes)) => return Ok(notice_text(&bytes)),
            Ok(None) => {}
            Err(e) => error = Some(e),
        }
    }
    match error {
        Some(e) => Err(e),
        None => Ok(None),
    }
}

/// One address: its bytes, `None` on 404, or an error.
async fn fetch_one(url: &str) -> Result<Option<Vec<u8>>> {
    let resp = http()
        .get(url)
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
    resp.bytes()
        .await
        .map(|b| Some(b.to_vec()))
        .map_err(|e| CoreError::Network(e.to_string()))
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

    fn net(msg: &str) -> Result<Option<Vec<u8>>> {
        Err(CoreError::Network(msg.into()))
    }

    #[test]
    fn takes_the_first_address_that_has_the_notice() {
        // Before the move: the new address is 404, the old one has it.
        let before = pick_notice(vec![Ok(None), Ok(Some(b"# Old".to_vec()))]).unwrap();
        assert_eq!(before.as_deref(), Some("# Old"));
        // After the move both answer (the old one by redirect): the new wins.
        let after = pick_notice(vec![
            Ok(Some(b"# New".to_vec())),
            Ok(Some(b"# Old".to_vec())),
        ]);
        assert_eq!(after.unwrap().as_deref(), Some("# New"));
        // One address down still shows the notice from the other.
        let down = pick_notice(vec![net("timeout"), Ok(Some(b"# Old".to_vec()))]).unwrap();
        assert_eq!(down.as_deref(), Some("# Old"));
    }

    #[test]
    fn no_notice_only_when_every_address_says_so() {
        assert_eq!(pick_notice(vec![Ok(None), Ok(None)]).unwrap(), None);
        assert!(pick_notice(vec![Ok(None), net("timeout")]).is_err());
    }

    #[test]
    fn empty_or_oversized_files_are_no_notice() {
        assert_eq!(notice_text(b"  \n "), None);
        assert_eq!(notice_text(&vec![b'a'; MAX_BYTES + 1]), None);
        assert_eq!(notice_text(b"\n# Hello\n").as_deref(), Some("# Hello"));
    }
}
