//! Thread resolution: References/In-Reply-To first (JWZ-lite), then a
//! normalized-subject fallback within a 14-day window, else a new thread.

use crate::db::repo;
use crate::error::Result;
use crate::mime::{ParsedHeaders, normalize_subject};
use rusqlite::Connection;

const SUBJECT_WINDOW_MS: i64 = 14 * 24 * 3600 * 1000;

pub fn resolve_thread(
    conn: &Connection,
    account_id: i64,
    headers: &ParsedHeaders,
    date_ms: i64,
) -> Result<i64> {
    let subject_norm = normalize_subject(&headers.subject);

    if !headers.references.is_empty() {
        if let Some(tid) = repo::threads::by_references(conn, account_id, &headers.references)? {
            return Ok(tid);
        }
    }

    // Subject fallback only for replies (has Re:-style prefix stripped away
    // meaningfully) or when references exist but matched nothing yet.
    let looks_like_reply = normalize_subject(&headers.subject)
        != headers.subject.trim().to_lowercase()
        || !headers.references.is_empty();
    if looks_like_reply && !subject_norm.is_empty() {
        if let Some(tid) = repo::threads::by_subject(
            conn,
            account_id,
            &subject_norm,
            date_ms.saturating_sub(SUBJECT_WINDOW_MS),
            date_ms.saturating_add(SUBJECT_WINDOW_MS),
        )? {
            return Ok(tid);
        }
    }

    repo::threads::create(conn, account_id, None, &subject_norm)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::testutil, mime::parse_header_block};

    #[test]
    fn subject_fallback_respects_fourteen_days_in_either_sync_order() {
        const DAY: i64 = 86_400_000;
        let conn = testutil::conn();
        testutil::seed_account(&conn);
        let (thread, message) =
            testutil::seed_message(&conn, "first@example.org", "Following up", false);
        let recent = 20_000 * DAY;
        conn.execute(
            "UPDATE messages SET date = ?1 WHERE id = ?2",
            [recent, message],
        )
        .unwrap();
        repo::threads::recompute(&conn, thread).unwrap();

        // The parent of a historical reply may not have synced yet.
        let reply = parse_header_block(
            b"Subject: Re: Following up\r\nReferences: <missing@example.org>\r\n\r\n",
        )
        .unwrap();
        for (offset, should_join) in [
            (-14 * DAY, true),
            (14 * DAY, true),
            (-14 * DAY - 1, false),
            (14 * DAY + 1, false),
        ] {
            let resolved = resolve_thread(&conn, 1, &reply, recent + offset).unwrap();
            assert_eq!(
                resolved == thread,
                should_join,
                "reply offset in ms: {offset}"
            );
        }
    }
}
