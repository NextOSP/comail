//! Whether a sent message was probably opened: a tiny image at the end of the
//! text, whose address names the message. The host serves the image and tells
//! [`Core::record_open`] about requests; nothing here listens.
//!
//! Only a server with an address for it does this, and only when its owner
//! turned it on. Our own copies of mail never load such an image: it is taken
//! out when mail is stored and again when it is shown.

use crate::error::{CoreError, Result};
use crate::events::CoreEvent;
use crate::models::{Opens, now_ms};
use crate::replication::schema::{self, Role};
use crate::{Core, db::repo};
use comail_protocol::opens::{image_url, is_token};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use url::Url;

/// Opens closer together than this count as one, and are not written.
const APART_MS: i64 = 60_000;
/// Nothing is counted or written beyond this many.
const MOST: i64 = 1000;

/// Whether a message can be tracked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackingStatus {
    pub available: bool,
    /// Where the images are served from.
    pub address: Option<String>,
    /// Why not: "no_server" (this device sends its own mail) or "no_address"
    /// (its server has none, or is too old to know of it).
    pub reason: Option<&'static str>,
}

pub fn status(conn: &Connection) -> Result<TrackingStatus> {
    // A computer that left its server still knows the address, to keep from
    // loading its images.
    let (address, reason) = match schema::role(conn)? {
        None => (None, Some("no_server")),
        Some(_) => match current(conn)? {
            None => (None, Some("no_address")),
            address => (address, None),
        },
    };
    Ok(TrackingStatus {
        available: reason.is_none(),
        address,
        reason,
    })
}

/// How the address is written everywhere: https, without a slash at its end.
pub fn checked(base: &Url) -> Result<String> {
    let plain = base.username().is_empty()
        && base.password().is_none()
        && base.query().is_none()
        && base.fragment().is_none();
    if base.scheme() != "https" || base.host_str().is_none() || !plain {
        return Err(CoreError::Other(
            "the opens address has to be a plain https address".into(),
        ));
    }
    Ok(base.as_str().trim_end_matches('/').to_owned())
}

/// Set the address in use. Rows that stay the same are not written, since every
/// write goes to all devices.
pub(crate) fn set_address(conn: &Connection, base: Option<&str>) -> Result<()> {
    conn.execute(
        "UPDATE open_addresses SET current = 0 WHERE current = 1 AND base IS NOT ?1",
        [base],
    )?;
    if let Some(base) = base {
        conn.execute(
            "INSERT INTO open_addresses (base, current) VALUES (?1, 1)
             ON CONFLICT (base) DO UPDATE SET current = 1 WHERE current = 0",
            [base],
        )?;
    }
    Ok(())
}

fn current(conn: &Connection) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT base FROM open_addresses WHERE current = 1",
            [],
            |r| r.get(0),
        )
        .optional()?)
}

impl Core {
    pub async fn open_tracking_status(&self) -> Result<TrackingStatus> {
        self.db.read(|conn| status(conn)).await
    }

    /// Someone asked for the image `token` at `at` (ms since 1970). Unknown and
    /// malformed tokens do nothing and return the same, but may return sooner:
    /// answer the request before calling this, or don't wait for it.
    ///
    /// Opens may be handed over later, oldest first. Handing them over again
    /// changes nothing.
    pub async fn record_open(&self, token: &str, at: i64) -> Result<()> {
        if !is_token(token) {
            return Ok(());
        }
        let (token, at) = (token.to_owned(), at.min(now_ms()));
        let find = {
            let token = token.clone();
            move |conn: &mut Connection| known_open(conn, &token, at)
        };
        // Most requests end here, without a write.
        if self.db.read(find).await?.is_none() {
            return Ok(());
        }
        let thread = self
            .db
            .write(move |conn| {
                let tx = conn.transaction()?;
                let Some(message) = known_open(&tx, &token, at)? else {
                    return Ok(None);
                };
                tx.execute(
                    "INSERT INTO message_opens (message_id, first_at, last_at, count)
                     VALUES (?1, ?2, ?2, 1)
                     ON CONFLICT (message_id) DO UPDATE SET
                         first_at = MIN(COALESCE(first_at, ?2), ?2),
                         last_at = MAX(COALESCE(last_at, ?2), ?2),
                         count = count + 1",
                    params![message, at],
                )?;
                let thread = repo::messages::get_row(&tx, message)?.and_then(|m| m.thread_id);
                tx.commit()?;
                Ok(thread)
            })
            .await?;
        if let Some(thread) = thread {
            self.bus.emit(CoreEvent::MailUpdated {
                thread_ids: vec![thread],
            });
        }
        Ok(())
    }
}

/// The message of a token, when an open at `at` counts.
fn known_open(conn: &Connection, token: &str, at: i64) -> Result<Option<i64>> {
    Ok(conn
        .prepare_cached(
            "SELECT t.message_id FROM open_tokens t
             LEFT JOIN message_opens o ON o.message_id = t.message_id
             WHERE t.token = ?1 AND COALESCE(o.count, 0) < ?3
               AND (o.last_at IS NULL OR ?2 >= o.last_at + ?4 OR ?2 <= o.first_at - ?4)",
        )?
        .query_row(params![token, at, MOST, APART_MS], |r| r.get(0))
        .optional()?)
}

/// What a sent message shows. `None`: it carries no image.
pub(crate) fn opens(conn: &Connection, message_id: i64) -> Result<Option<Opens>> {
    Ok(conn
        .prepare_cached(
            "SELECT o.first_at, o.last_at, o.count FROM message_opens o
             JOIN messages m ON m.id = o.message_id
             WHERE o.message_id = ?1 AND m.is_draft = 0",
        )?
        .query_row([message_id], |r| {
            Ok(Opens {
                first: r.get(0)?,
                last: r.get(1)?,
                count: r.get(2)?,
            })
        })
        .optional()?)
}

/// The address of the image to put into this draft, or `None` when it goes out
/// without one. Trying again gives the same address: an earlier try may have
/// arrived after all.
pub(crate) fn image_for(
    conn: &mut Connection,
    draft_id: i64,
    has_html: bool,
) -> Result<Option<String>> {
    let tx = conn.transaction()?;
    let base = match schema::role(&tx)? {
        Some(Role::Server) => current(&tx)?,
        _ => None,
    };
    let own: Option<bool> = tx
        .query_row(
            "SELECT track_opens FROM drafts_meta WHERE message_id = ?1",
            [draft_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let wanted = match own {
        Some(own) => own,
        None => repo::settings::get(&tx)?.open_tracking,
    };
    let Some(base) = base.filter(|_| wanted && has_html) else {
        for table in ["open_tokens", "message_opens"] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE message_id = ?1"),
                [draft_id],
            )?;
        }
        tx.commit()?;
        return Ok(None);
    };
    tx.execute(
        "INSERT INTO open_tokens (message_id, token) VALUES (?1, ?2)
         ON CONFLICT (message_id) DO NOTHING",
        params![draft_id, format!("{:032x}", rand::random::<u128>())],
    )?;
    // Before the message leaves, so that a crash right after can't lose it.
    // Drafts don't show it.
    tx.execute(
        "INSERT INTO message_opens (message_id) VALUES (?1) ON CONFLICT (message_id) DO NOTHING",
        [draft_id],
    )?;
    let token: String = tx.query_row(
        "SELECT token FROM open_tokens WHERE message_id = ?1",
        [draft_id],
        |r| r.get(0),
    )?;
    tx.commit()?;
    Ok(Some(image_url(&base, &token)))
}

/// Put the image at the end of the new text, before the mail it quotes.
pub(crate) fn with_image(html: &str, address: &str) -> String {
    let at = new_text_end(html);
    format!(
        "{}<img src=\"{address}\" width=\"1\" height=\"1\" alt=\"\">{}",
        &html[..at],
        &html[at..]
    )
}

/// Where the composer's new text ends: it puts `<br><br><div>From, date…</div>
/// <blockquote>…</blockquote>` after it.
fn new_text_end(html: &str) -> usize {
    let lower = html.to_ascii_lowercase();
    let end = lower.rfind("</body").unwrap_or(lower.len());
    if !lower[..end].trim_end().ends_with("</blockquote>") {
        return end;
    }
    let (mut at, mut depth) = (end, 0);
    while let Some(found) = lower[..at].rfind("blockquote") {
        at = found;
        if lower[..found].ends_with("</") {
            depth += 1;
        } else if lower[..found].ends_with('<') {
            depth -= 1;
            if depth == 0 {
                let quote = found - 1;
                return lower[..quote].rfind("<br><br><div>").unwrap_or(quote);
            }
        }
    }
    end
}

/// The addresses our images have, as they are looked for in a page.
pub(crate) struct OwnImages(Vec<String>);

impl OwnImages {
    pub(crate) fn load(conn: &Connection) -> Result<Self> {
        let bases = conn
            .prepare_cached("SELECT base FROM open_addresses")?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut found = Vec::new();
        for base in bases {
            let Some(rest) = base
                .to_ascii_lowercase()
                .strip_prefix("https:")
                .map(str::to_owned)
            else {
                continue;
            };
            // The same address with its port spelled out.
            if let Ok(url) = Url::parse(&base)
                && url.port().is_none()
                && let Some(host) = url.host_str()
            {
                found.push(
                    format!("//{host}:443{}/o/", url.path().trim_end_matches('/'))
                        .to_ascii_lowercase(),
                );
            }
            found.push(format!("{rest}/o/"));
        }
        Ok(OwnImages(found))
    }

    /// `html` without images of ours. Also those another mail service wrapped
    /// in an address of its own, as Gmail does in replies that quote us.
    pub(crate) fn removed(&self, html: String) -> String {
        if self.0.is_empty() {
            return html;
        }
        let mut out = String::new();
        let mut kept = 0;
        let mut at = 0;
        while let Some(start) = html[at..].find('<').map(|i| at + i) {
            at = start + 1;
            let is_image = html
                .as_bytes()
                .get(at..at + 3)
                .is_some_and(|n| n.eq_ignore_ascii_case(b"img"))
                && html
                    .as_bytes()
                    .get(at + 3)
                    .is_none_or(|b| !b.is_ascii_alphanumeric());
            if !is_image {
                continue;
            }
            let end = tag_end(&html, at);
            if self.is_ours(&html[start..end]) {
                out.push_str(&html[kept..start]);
                kept = end;
            }
            at = end;
        }
        if kept == 0 {
            return html;
        }
        out.push_str(&html[kept..]);
        out
    }

    fn is_ours(&self, tag: &str) -> bool {
        let mut text = tag.to_ascii_lowercase();
        for (name, sign) in [
            ("&#47;", "/"),
            ("&#x2f;", "/"),
            ("&sol;", "/"),
            ("&#58;", ":"),
            ("&colon;", ":"),
        ] {
            text = text.replace(name, sign);
        }
        // Wrapped addresses are escaped once or twice.
        for _ in 0..3 {
            if self.0.iter().any(|own| text.contains(own)) {
                return true;
            }
            text = text
                .replace("%25", "%")
                .replace("%2f", "/")
                .replace("%3a", ":");
        }
        false
    }
}

/// Where the tag that starts before `at` ends. As in a browser, quotes count
/// only around a value.
fn tag_end(html: &str, at: usize) -> usize {
    let mut quote = None;
    let mut before = b' ';
    for (i, b) in html.bytes().enumerate().skip(at) {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => continue,
            None if b == b'>' => return i + 1,
            None if (b == b'"' || b == b'\'') && before == b'=' => quote = Some(b),
            None => {}
        }
        if !b.is_ascii_whitespace() {
            before = b;
        }
    }
    html.len()
}
