use crate::error::Result;
use crate::models::{SubscriptionSender, UnsubscribeMethod, UnsubscribeRecord};
use rusqlite::{Connection, params};

const DAY_MS: i64 = 86_400_000;
const MONTH_MS: i64 = 30 * DAY_MS;
/// Senders quiet for longer than this drop off the page.
const ACTIVE_MS: i64 = 90 * DAY_MS;
/// Ten business days: lists get that long to honour an unsubscribe.
const GRACE_MS: i64 = 14 * DAY_MS;

// Gmail stores a message once per label (INBOX and All Mail), so the month
// count is over distinct messages, not rows. The bare columns take their
// values from the newest message (SQLite's MAX() rule).
const LIST_SQL: &str =
    "SELECT g.account_id, g.sender, g.from_name, g.month_count, g.subject, g.latest_at, g.id,
        u.method, u.unsubscribed_at
 FROM (
   SELECT account_id, LOWER(from_addr) AS sender, from_name, subject, id,
          MAX(date) AS latest_at,
          COUNT(DISTINCT CASE WHEN date >= ?2
                THEN COALESCE(message_id, gm_msgid, CAST(id AS TEXT)) END) AS month_count
   FROM visible_messages
   WHERE list_unsubscribe IS NOT NULL AND from_addr IS NOT NULL
     AND is_draft = 0 AND is_outgoing = 0
     AND (?1 IS NULL OR account_id = ?1)
     -- Only the active window, so a large mailbox isn't scanned in full on
     -- every refresh; unsubscribed senders keep all their mail so the
     -- still-sending check sees their newest message.
     AND (date >= ?3 OR EXISTS (SELECT 1 FROM unsubscribes us
                                WHERE us.account_id = visible_messages.account_id
                                  AND us.sender = LOWER(visible_messages.from_addr)))
   GROUP BY account_id, LOWER(from_addr)
 ) g
 LEFT JOIN unsubscribes u ON u.account_id = g.account_id AND u.sender = g.sender
 WHERE g.latest_at >= ?3 OR u.sender IS NOT NULL
 ORDER BY u.unsubscribed_at IS NOT NULL, u.unsubscribed_at DESC,
          g.month_count DESC, g.latest_at DESC";

pub fn record_unsubscribe(
    conn: &Connection,
    account_id: i64,
    sender: &str,
    method: UnsubscribeMethod,
    at: i64,
) -> Result<()> {
    // LOWER() here, not in Rust: list() groups with SQLite's LOWER(), which
    // folds ASCII only, and the two must agree for the join to match.
    conn.execute(
        "INSERT INTO unsubscribes (account_id, sender, method, unsubscribed_at)
         VALUES (?1, LOWER(?2), ?3, ?4)
         ON CONFLICT(account_id, sender)
         DO UPDATE SET method = excluded.method, unsubscribed_at = excluded.unsubscribed_at",
        params![account_id, sender, method.as_str(), at],
    )?;
    Ok(())
}

/// Every bulk sender with mail in the last 90 days, plus every sender the user
/// unsubscribed from. Active senders come first, busiest first; unsubscribed
/// ones follow, most recent first.
pub fn list(
    conn: &Connection,
    account_id: Option<i64>,
    now_ms: i64,
) -> Result<Vec<SubscriptionSender>> {
    let mut stmt = conn.prepare(LIST_SQL)?;
    let rows = stmt.query_map(
        params![account_id, now_ms - MONTH_MS, now_ms - ACTIVE_MS],
        |r| {
            let latest_at: i64 = r.get(5)?;
            let method: Option<String> = r.get(7)?;
            let at: Option<i64> = r.get(8)?;
            let unsubscribed = match (method.as_deref().and_then(UnsubscribeMethod::parse), at) {
                (Some(method), Some(at)) => Some(UnsubscribeRecord {
                    at,
                    method,
                    still_sending: latest_at > at + GRACE_MS,
                }),
                _ => None,
            };
            Ok(SubscriptionSender {
                account_id: r.get(0)?,
                address: r.get(1)?,
                name: r.get(2)?,
                month_count: r.get(3)?,
                latest_subject: r.get(4)?,
                latest_at,
                latest_message_id: r.get(6)?,
                unsubscribed,
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testutil;

    const NOW: i64 = 1_800_000_000_000;

    fn seed_second_account(c: &Connection) {
        c.execute(
            "INSERT INTO accounts (id, email, provider, auth_kind, username,
             imap_host, imap_port, smtp_host, smtp_port, created_at)
             VALUES (2,'two@test.dev','imap','password','two','h',993,'h',587,0)",
            [],
        )
        .unwrap();
    }

    fn bulk(c: &Connection, account: i64, from: &str, days_ago: i64) -> i64 {
        insert(c, account, from, NOW - days_ago * DAY_MS, None, true)
    }

    fn insert(
        c: &Connection,
        account: i64,
        from: &str,
        date: i64,
        message_id: Option<&str>,
        list: bool,
    ) -> i64 {
        c.execute(
            "INSERT INTO messages (account_id, subject, from_name, from_addr, date, message_id,
             list_unsubscribe)
             VALUES (?1, 'Deals ' || ?4, 'Shop', ?2, ?4, ?3, ?5)",
            params![
                account,
                from,
                message_id,
                date,
                list.then_some("<https://x.test/u>")
            ],
        )
        .unwrap();
        c.last_insert_rowid()
    }

    fn setup() -> Connection {
        let c = testutil::conn();
        testutil::seed_account(&c);
        c
    }

    #[test]
    fn counts_gmail_label_copies_once() {
        let c = setup();
        let date = NOW - DAY_MS;
        insert(&c, 1, "deals@shop.test", date, Some("m1@shop"), true);
        insert(&c, 1, "deals@shop.test", date, Some("m1@shop"), true);
        insert(&c, 1, "deals@shop.test", date - 1, Some("m2@shop"), true);
        let out = list(&c, None, NOW).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].month_count, 2);
    }

    #[test]
    fn month_count_covers_the_last_30_days_only() {
        let c = setup();
        bulk(&c, 1, "deals@shop.test", 29);
        bulk(&c, 1, "deals@shop.test", 31);
        let newest = bulk(&c, 1, "deals@shop.test", 1);
        let out = list(&c, None, NOW).unwrap();
        assert_eq!(out[0].month_count, 2);
        assert_eq!(out[0].latest_message_id, newest);
        assert_eq!(out[0].latest_at, NOW - DAY_MS);
    }

    #[test]
    fn active_list_drops_senders_quiet_for_90_days() {
        let c = setup();
        bulk(&c, 1, "old@shop.test", 91);
        bulk(&c, 1, "recent@shop.test", 89);
        insert(&c, 1, "person@friend.test", NOW, None, false);
        let out = list(&c, None, NOW).unwrap();
        let senders: Vec<_> = out.iter().map(|s| s.address.as_str()).collect();
        assert_eq!(senders, ["recent@shop.test"]);
    }

    #[test]
    fn unsubscribed_senders_stay_listed_after_90_days() {
        let c = setup();
        bulk(&c, 1, "old@shop.test", 200);
        record_unsubscribe(
            &c,
            1,
            "old@shop.test",
            UnsubscribeMethod::Mailto,
            NOW - 199 * DAY_MS,
        )
        .unwrap();
        let out = list(&c, None, NOW).unwrap();
        assert_eq!(out.len(), 1);
        let record = out[0].unsubscribed.as_ref().unwrap();
        assert_eq!(record.method, UnsubscribeMethod::Mailto);
        assert!(!record.still_sending);
    }

    #[test]
    fn still_sending_needs_mail_more_than_14_days_after_unsubscribing() {
        let c = setup();
        let at = NOW - 30 * DAY_MS;
        insert(&c, 1, "edge@shop.test", at + GRACE_MS, None, true);
        insert(&c, 1, "late@shop.test", at + GRACE_MS + 1, None, true);
        for sender in ["edge@shop.test", "late@shop.test"] {
            record_unsubscribe(&c, 1, sender, UnsubscribeMethod::OneClick, at).unwrap();
        }
        let out = list(&c, None, NOW).unwrap();
        let still = |addr: &str| {
            out.iter()
                .find(|s| s.address == addr)
                .and_then(|s| s.unsubscribed.as_ref())
                .unwrap()
                .still_sending
        };
        assert!(!still("edge@shop.test"));
        assert!(still("late@shop.test"));
    }

    #[test]
    fn filters_by_account() {
        let c = setup();
        seed_second_account(&c);
        bulk(&c, 1, "deals@shop.test", 1);
        bulk(&c, 2, "deals@shop.test", 1);
        assert_eq!(list(&c, None, NOW).unwrap().len(), 2);
        let only_two = list(&c, Some(2), NOW).unwrap();
        assert_eq!(only_two.len(), 1);
        assert_eq!(only_two[0].account_id, 2);
    }

    #[test]
    fn groups_senders_case_insensitively() {
        let c = setup();
        bulk(&c, 1, "Deals@Shop.test", 2);
        bulk(&c, 1, "deals@shop.test", 1);
        record_unsubscribe(&c, 1, "DEALS@SHOP.TEST", UnsubscribeMethod::Browser, NOW).unwrap();
        let out = list(&c, None, NOW).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].address, "deals@shop.test");
        assert_eq!(out[0].month_count, 2);
        assert!(out[0].unsubscribed.is_some());
    }

    #[test]
    fn unsubscribing_again_updates_the_record() {
        let c = setup();
        bulk(&c, 1, "deals@shop.test", 1);
        record_unsubscribe(
            &c,
            1,
            "deals@shop.test",
            UnsubscribeMethod::Browser,
            NOW - DAY_MS,
        )
        .unwrap();
        record_unsubscribe(&c, 1, "deals@shop.test", UnsubscribeMethod::OneClick, NOW).unwrap();
        let rows: i64 = c
            .query_row("SELECT COUNT(*) FROM unsubscribes", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 1);
        let record = list(&c, None, NOW).unwrap()[0]
            .unsubscribed
            .clone()
            .unwrap();
        assert_eq!(record.method, UnsubscribeMethod::OneClick);
        assert_eq!(record.at, NOW);
    }

    #[test]
    fn active_senders_sort_by_month_count_then_recency() {
        let c = setup();
        bulk(&c, 1, "quiet@shop.test", 1);
        bulk(&c, 1, "busy@shop.test", 3);
        bulk(&c, 1, "busy@shop.test", 4);
        bulk(&c, 1, "older@shop.test", 2);
        bulk(&c, 1, "gone@shop.test", 1);
        record_unsubscribe(&c, 1, "gone@shop.test", UnsubscribeMethod::Mailto, NOW).unwrap();
        let out = list(&c, None, NOW).unwrap();
        let senders: Vec<_> = out.iter().map(|s| s.address.as_str()).collect();
        assert_eq!(
            senders,
            [
                "busy@shop.test",
                "quiet@shop.test",
                "older@shop.test",
                "gone@shop.test"
            ]
        );
    }

    #[test]
    fn grouping_reads_the_list_sender_index() {
        let c = setup();
        for account in [None, Some(1)] {
            let plan: Vec<String> = c
                .prepare(&format!("EXPLAIN QUERY PLAN {LIST_SQL}"))
                .unwrap()
                .query_map(params![account, 0, 0], |r| r.get::<_, String>(3))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            assert!(
                plan.iter()
                    .any(|row| row.contains("idx_messages_list_sender")),
                "{plan:?}"
            );
        }
    }
}
