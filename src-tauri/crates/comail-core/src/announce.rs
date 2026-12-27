//! Which mail a server announces to its owner's phones.
//!
//! Sync puts new mail into the notification outbox, as on the desktop: once per
//! message, and never what a first sync finds, what was read already or what the
//! owner wrote. In place of the desktop's banner, [`pass`] decides by the same
//! rules and writes an [`Announcement`] in the same transaction, so a message is
//! announced once wherever the process stops. The host takes it from there.
//!
//! Unlike the desktop, a server also announces what came while it was stopped or
//! had no connection: unread mail that sync hadn't seen yet, from after the last
//! complete look at that inbox. An update would swallow it otherwise.

use crate::db::repo::{
    self,
    notifications::{BodyExcerpt, Decision},
};
use crate::error::Result;
use crate::models::{Settings, now_ms};
use crate::{Core, NotificationOutboxItem};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;
use tokio::sync::watch;

const HOUR_MS: i64 = 60 * 60 * 1000;
const DAY_MS: i64 = 24 * HOUR_MS;
/// Older mail isn't news any more, whether it came while the server was stopped
/// or waited here for a decision.
const STALE_MS: i64 = 12 * HOUR_MS;
/// The clocks of the mail provider and this computer may differ.
const CLOCKS_MS: i64 = 5 * 60 * 1000;
/// More missed messages than this become one number.
const MOST_MISSED: usize = 10;
/// Missed mail comes in pages and from several accounts. Wait until no more
/// comes before counting it.
const MISSED_SETTLE_MS: i64 = 10_000;
/// How often the time of a look at an inbox is written at most.
const CHECK_APART_MS: i64 = 60_000;
/// How long to wait for the text. Late is worse than without.
const BODY_WAIT_MS: i64 = 5_000;
const BODY_RECHECK_MS: i64 = 1_000;
/// What waits for the host.
const MOST_WAITING: i64 = 1000;
const KEPT_MS: i64 = 7 * DAY_MS;
/// Announced messages that are watched, so that phones can take them back.
const MOST_WATCHED: i64 = 1000;
const WATCHED_MS: i64 = 30 * DAY_MS;
const AT_ONCE: i64 = 100;

/// Mail changes are signalled. This only catches what wasn't.
const PAUSE: Duration = Duration::from_secs(15);
/// While something waits for its tab or its text.
const SHORT_PAUSE: Duration = Duration::from_secs(1);
/// Several changes at once make one pass.
const SETTLE: Duration = Duration::from_millis(200);

/// In the inbox, unread and not snoozed: `{id}` is the message's id as SQL.
macro_rules! still_new {
    ($id:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM visible_messages m JOIN folders f ON f.id = m.folder_id
                     WHERE m.id = ",
            $id,
            " AND f.role = 'inbox' AND m.is_read = 0 AND m.is_draft = 0
                       AND NOT EXISTS (SELECT 1 FROM snoozes s WHERE s.thread_id = m.thread_id))"
        )
    };
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announcement {
    pub seq: i64,
    pub what: Announced,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Announced {
    New {
        account: i64,
        thread: i64,
        message: i64,
        /// The name, or the address without one.
        sender: String,
        /// Empty when it has a verification code that must not be shown.
        subject: String,
        /// The first words. Empty when the text isn't here yet.
        excerpt: String,
        /// When it arrived, in ms since 1970.
        at: i64,
    },
    /// These were read, archived, deleted or snoozed.
    Gone { messages: Vec<i64> },
    /// So many came to this account while the server was stopped or offline,
    /// too many to announce each.
    More { account: i64, count: u32 },
}

/// When each account's inbox was last looked at before this start. Without an
/// entry nothing counts as missed: a new account, or a restored backup.
pub(crate) type LastChecked = HashMap<i64, i64>;

/// Every message up to now is known.
pub(crate) fn note_checked(conn: &Connection, account: i64, now: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO inbox_checks (account_id, checked_at) VALUES (?1, ?2)
         ON CONFLICT (account_id) DO UPDATE SET checked_at = excluded.checked_at
         WHERE excluded.checked_at - checked_at NOT BETWEEN 0 AND ?3",
        params![account, now, CHECK_APART_MS],
    )?;
    Ok(())
}

/// Whether a message sync hadn't seen came while nobody was looking.
pub(crate) fn was_missed(since: Option<i64>, arrived: i64, now: i64) -> bool {
    since.is_some_and(|since| arrived > since - CLOCKS_MS) && now - arrived < STALE_MS
}

/// Get a server's database ready, before its mail starts to move. Returns when
/// its inboxes were last looked at, if it announces mail.
pub(crate) fn prepare(
    conn: &Connection,
    announce: bool,
    restored: bool,
) -> Result<Option<LastChecked>> {
    if announce && !restored {
        let mut stmt = conn.prepare("SELECT account_id, checked_at FROM inbox_checks")?;
        let checks = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        return Ok(Some(checks));
    }
    conn.execute("DELETE FROM inbox_checks", [])?;
    // What waited for the host is from another time.
    conn.execute("DELETE FROM announcements", [])?;
    if announce {
        conn.execute(
            "UPDATE notification_outbox
             SET state = 'suppressed', suppressed_at = ?1, suppression_reason = 'restored',
                 not_before = NULL
             WHERE state IN ('pending', 'delivering')",
            [now_ms()],
        )?;
    } else {
        conn.execute("DELETE FROM announced_messages", [])?;
    }
    Ok(announce.then(LastChecked::new))
}

/// Whether a pass would have anything to do. Spares most writes.
fn has_work(conn: &Connection, now: i64) -> Result<bool> {
    Ok(!repo::notifications::list_due(conn, now, 1)?.is_empty() || !gone(conn, 1)?.is_empty())
}

fn waits(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM notification_outbox WHERE state = 'pending')",
        [],
        |r| r.get(0),
    )?)
}

/// Announced messages that are no longer new.
fn gone(conn: &Connection, limit: i64) -> Result<Vec<i64>> {
    let mut stmt = conn.prepare_cached(concat!(
        "SELECT a.message_id FROM announced_messages a WHERE NOT ",
        still_new!("a.message_id"),
        " ORDER BY a.message_id LIMIT ?1"
    ))?;
    let ids = stmt
        .query_map([limit], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}

/// Decide about everything that is due. Returns whether there is something new
/// for the host.
pub(crate) fn pass(conn: &mut Connection, now: i64) -> Result<bool> {
    let tx = conn.transaction()?;
    let settings = repo::settings::get(&tx)?;
    let mut added = pass_missed(&tx, &settings, now)?;
    loop {
        let due = repo::notifications::list_due(&tx, now, AT_ONCE)?;
        for item in &due {
            match decide(&tx, item, &settings, now)? {
                Ok(new) => {
                    announce(&tx, item, &new, now)?;
                    added = true;
                }
                Err(Decision::Defer(until)) => {
                    // Later than now, or this loop would not end.
                    repo::notifications::defer(&tx, item.id, until.max(now + 1))?;
                }
                Err(Decision::Suppress(reason)) => {
                    repo::notifications::mark_suppressed(&tx, item.id, now, reason)?;
                }
                Err(Decision::Deliver) => unreachable!("it comes with its text"),
            }
        }
        if due.is_empty() {
            break;
        }
    }
    loop {
        let ids = gone(&tx, AT_ONCE)?;
        if ids.is_empty() {
            break;
        }
        let mut messages = Vec::new();
        for id in ids {
            tx.execute("DELETE FROM announced_messages WHERE message_id = ?1", [id])?;
            // What the host never got needs no taking back.
            let unseen = tx.execute(
                "DELETE FROM announcements WHERE message_id = ?1 AND handed_out = 0",
                [id],
            )?;
            if unseen == 0 {
                messages.push(id);
            }
        }
        if !messages.is_empty() {
            add(&tx, None, &Announced::Gone { messages }, now)?;
            added = true;
        }
    }
    trim(&tx, now)?;
    tx.commit()?;
    Ok(added)
}

/// Decide about everything that came while nobody was looking, together: many
/// messages at once become one number for each account.
fn pass_missed(conn: &Connection, settings: &Settings, now: i64) -> Result<bool> {
    let missed = repo::notifications::list_missed(conn)?;
    let Some(newest) = missed.iter().map(|item| item.created_at).max() else {
        return Ok(false);
    };
    let mut wait = Some(newest + MISSED_SETTLE_MS).filter(|until| now < *until);
    let mut news = Vec::new();
    let mut others = Vec::new();
    if wait.is_none() {
        for item in &missed {
            match decide(conn, item, settings, now)? {
                Ok(new) => news.push((item, new)),
                Err(Decision::Suppress(reason)) => others.push((item, reason)),
                Err(Decision::Defer(until)) => wait = wait.max(Some(until)),
                Err(Decision::Deliver) => unreachable!("it comes with its text"),
            }
        }
    }
    if let Some(until) = wait {
        // Later than now, or the caller would decide about each by itself.
        for item in &missed {
            repo::notifications::defer(conn, item.id, until.max(now + 1))?;
        }
        return Ok(false);
    }
    for (item, reason) in others {
        repo::notifications::mark_suppressed(conn, item.id, now, reason)?;
    }
    if news.len() <= MOST_MISSED {
        for (item, new) in &news {
            announce(conn, item, new, now)?;
        }
    } else {
        let mut counts = BTreeMap::<i64, u32>::new();
        for (item, _) in &news {
            *counts.entry(item.account_id).or_default() += 1;
            repo::notifications::mark_delivered(conn, item.id, now)?;
        }
        for (account, count) in counts {
            add(conn, None, &Announced::More { account, count }, now)?;
        }
    }
    Ok(!news.is_empty())
}

fn announce(
    conn: &Connection,
    item: &NotificationOutboxItem,
    new: &Announced,
    now: i64,
) -> Result<()> {
    add(conn, Some(item.message_id), new, now)?;
    conn.execute(
        "INSERT OR REPLACE INTO announced_messages (message_id, announced_at) VALUES (?1, ?2)",
        params![item.message_id, now],
    )?;
    repo::notifications::mark_delivered(conn, item.id, now)?;
    Ok(())
}

/// What to announce about one message, or why not (yet).
fn decide(
    conn: &Connection,
    item: &NotificationOutboxItem,
    settings: &Settings,
    now: i64,
) -> Result<std::result::Result<Announced, Decision>> {
    let no = |reason| Ok(Err(Decision::Suppress(reason)));
    if !settings.notifications_enabled {
        return no("notifications disabled");
    }
    if now - item.created_at > STALE_MS {
        return no("too old");
    }
    let place: Option<(Option<i64>, i64)> = conn
        .prepare_cached(concat!(
            "SELECT thread_id, COALESCE(internal_date, date) FROM messages
             WHERE id = ?1 AND ",
            still_new!("?1")
        ))?
        .query_row([item.message_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((Some(thread), at)) = place else {
        return no("dealt with before it was announced");
    };
    match repo::notifications::decide(conn, item, settings, now)? {
        Decision::Deliver => {}
        other => return Ok(Err(other)),
    }
    let excerpt = match repo::notifications::body_excerpt(conn, item.message_id)? {
        BodyExcerpt::Text(text) => text,
        BodyExcerpt::Pending if now - item.created_at < BODY_WAIT_MS => {
            return Ok(Err(Decision::Defer(now + BODY_RECHECK_MS)));
        }
        BodyExcerpt::Pending | BodyExcerpt::Unavailable => String::new(),
    };
    let code = match crate::otp::extract(&item.subject, "") {
        Some(code) => Some(code),
        None => repo::messages::detail(conn, item.message_id)?.verification_code,
    };
    // As the desktop's banner does it.
    let (subject, excerpt) = match code {
        None => (item.subject.trim().to_owned(), excerpt),
        Some(code) if settings.copy_verification_codes => {
            (format!("Verification code {code}"), String::new())
        }
        Some(_) => Default::default(),
    };
    let sender = [&item.sender_name, &item.sender_addr]
        .into_iter()
        .filter_map(|text| text.as_deref().map(str::trim))
        .find(|text| !text.is_empty())
        .unwrap_or_default();
    Ok(Ok(Announced::New {
        account: item.account_id,
        thread,
        message: item.message_id,
        sender: sender.to_owned(),
        subject,
        excerpt,
        at,
    }))
}

fn add(conn: &Connection, message: Option<i64>, what: &Announced, now: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO announcements (message_id, what, added_at) VALUES (?1, ?2, ?3)",
        params![message, serde_json::to_string(what)?, now],
    )?;
    Ok(())
}

fn trim(conn: &Connection, now: i64) -> Result<()> {
    conn.execute(
        "DELETE FROM announcements WHERE added_at <= ?1 OR seq <=
             (SELECT seq FROM announcements ORDER BY seq DESC LIMIT 1 OFFSET ?2)",
        params![now - KEPT_MS, MOST_WAITING],
    )?;
    conn.execute(
        "DELETE FROM announced_messages WHERE announced_at <= ?1 OR message_id IN
             (SELECT message_id FROM announced_messages
              ORDER BY announced_at DESC, message_id DESC LIMIT -1 OFFSET ?2)",
        params![now - WATCHED_MS, MOST_WATCHED],
    )?;
    Ok(())
}

fn hand_out(conn: &mut Connection, limit: i64) -> Result<Vec<Announcement>> {
    let mut stmt = conn.prepare_cached(
        "UPDATE announcements SET handed_out = 1
         WHERE seq IN (SELECT seq FROM announcements ORDER BY seq LIMIT ?1)
         RETURNING seq, what",
    )?;
    let rows = stmt
        .query_map([limit], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut all = rows
        .into_iter()
        .map(|(seq, what)| {
            Ok(Announcement {
                seq,
                what: serde_json::from_str(&what)?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    // RETURNING promises no order.
    all.sort_by_key(|a| a.seq);
    Ok(all)
}

impl Core {
    /// The oldest announcements the host hasn't confirmed, for a server started
    /// with [`CoreOptions::announce`](crate::CoreOptions::announce). They come
    /// again until [`Core::announced`] is called.
    pub async fn announcements(&self, limit: i64) -> Result<Vec<Announcement>> {
        let limit = limit.clamp(1, MOST_WAITING);
        self.db.write(move |conn| hand_out(conn, limit)).await
    }

    /// The host has everything up to `up_to` on its disk.
    pub async fn announced(&self, up_to: i64) -> Result<()> {
        self.db
            .write(move |conn| {
                conn.execute("DELETE FROM announcements WHERE seq <= ?1", [up_to])?;
                Ok(())
            })
            .await
    }

    /// Changes when there are new [`Core::announcements`]. Look once at the
    /// start too.
    pub fn announcement_signal(&self) -> watch::Receiver<()> {
        self.announced.subscribe()
    }

    pub(crate) async fn announce_loop(&self) {
        use tokio::sync::broadcast::error::RecvError;
        let mut changes = self.bus.subscribe();
        loop {
            let pause = match self.announce_due().await {
                Ok(true) => SHORT_PAUSE,
                Ok(false) => PAUSE,
                Err(error) => {
                    tracing::warn!(%error, "could not look for mail to announce");
                    PAUSE
                }
            };
            tokio::select! {
                () = tokio::time::sleep(pause) => {}
                change = changes.recv() => {
                    if matches!(change, Err(RecvError::Closed)) {
                        return;
                    }
                    tokio::time::sleep(SETTLE).await;
                    // One look is enough for all that happened meanwhile.
                    changes = changes.resubscribe();
                }
            }
        }
    }

    /// Returns whether mail waits for its tab or its text.
    async fn announce_due(&self) -> Result<bool> {
        let now = now_ms();
        if self.db.read(move |conn| has_work(conn, now)).await?
            && self.db.write(move |conn| pass(conn, now)).await?
        {
            self.announced.send_replace(());
        }
        self.db.read(|conn| waits(conn)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testutil;

    const NOW: i64 = 1_800_000_000_000;

    fn mailbox(settings: impl FnOnce(&mut Settings)) -> Connection {
        let conn = testutil::conn();
        testutil::seed_account(&conn);
        let mut s = repo::settings::get(&conn).unwrap();
        settings(&mut s);
        repo::settings::set(&conn, &s).unwrap();
        conn
    }

    /// New mail as sync leaves it. Returns the message's id.
    fn arrives(conn: &Connection, subject: &str, body: Option<&str>) -> i64 {
        let (_, id) = testutil::seed_message(conn, "bob@test.dev", subject, false);
        if let Some(body) = body {
            has_body(conn, id, body);
        }
        repo::notifications::enqueue_at(conn, id, NOW).unwrap();
        id
    }

    fn has_body(conn: &Connection, id: i64, body: &str) {
        conn.execute(
            "INSERT INTO message_bodies (message_id, text_body) VALUES (?1, ?2)",
            params![id, body],
        )
        .unwrap();
        conn.execute(
            "UPDATE messages SET body_state = 'cached' WHERE id = ?1",
            [id],
        )
        .unwrap();
    }

    fn all(conn: &mut Connection) -> Vec<Announced> {
        let all = hand_out(conn, 1000).unwrap();
        assert!(all.is_sorted_by(|a, b| a.seq < b.seq));
        all.into_iter().map(|a| a.what).collect()
    }

    /// `(message, subject, excerpt)` of what is new.
    fn news(conn: &mut Connection) -> Vec<(i64, String, String)> {
        all(conn)
            .into_iter()
            .filter_map(|what| match what {
                Announced::New {
                    message,
                    subject,
                    excerpt,
                    ..
                } => Some((message, subject, excerpt)),
                Announced::Gone { .. } | Announced::More { .. } => None,
            })
            .collect()
    }

    fn outcome(conn: &Connection, message: i64) -> Option<String> {
        conn.query_row(
            "SELECT suppression_reason FROM notification_outbox WHERE message_id = ?1",
            [message],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn mail_is_announced_once_and_in_order() {
        let mut conn = mailbox(|_| {});
        let first = arrives(&conn, "Lunch?", Some("Shall we meet at noon"));
        let second = arrives(&conn, "Second", Some(""));
        conn.execute(
            "UPDATE notification_outbox SET sender_name = ' Bob ' WHERE message_id = ?1",
            [first],
        )
        .unwrap();
        assert!(has_work(&conn, NOW).unwrap());
        assert!(pass(&mut conn, NOW).unwrap());
        let new = |message, sender: &str, subject: &str, excerpt: &str| Announced::New {
            account: 1,
            thread: message,
            message,
            sender: sender.into(),
            subject: subject.into(),
            excerpt: excerpt.into(),
            at: 1000,
        };
        let expected = [
            new(first, "Bob", "Lunch?", "Shall we meet at noon"),
            new(second, "bob@test.dev", "Second", ""),
        ];
        assert_eq!(all(&mut conn), expected);
        // Again after a crash of the host, but never decided again.
        assert_eq!(all(&mut conn), expected);
        repo::notifications::enqueue_at(&conn, first, NOW).unwrap();
        assert!(!has_work(&conn, NOW).unwrap());
        assert!(!pass(&mut conn, NOW).unwrap());
        assert_eq!(all(&mut conn).len(), 2);
    }

    #[test]
    fn the_shared_settings_decide() {
        type Change = fn(&mut Settings);
        let cases: [(Change, &[&str]); 4] = [
            (|_| {}, &["person"]),
            (|s| s.notification_scope = "all".into(), &["person", "list"]),
            (
                |s| {
                    s.notification_scope = "tabs".into();
                    s.notification_tabs = vec!["other".into()];
                },
                &["list"],
            ),
            (|s| s.notifications_enabled = false, &[]),
        ];
        for (change, expected) in cases {
            let mut conn = mailbox(change);
            arrives(&conn, "person", Some("x"));
            let list = arrives(&conn, "list", Some("x"));
            conn.execute("UPDATE messages SET is_automated = 1 WHERE id = ?1", [list])
                .unwrap();
            pass(&mut conn, NOW).unwrap();
            let subjects: Vec<_> = news(&mut conn).into_iter().map(|n| n.1).collect();
            assert_eq!(subjects, expected);
            assert!(!waits(&conn).unwrap());
        }
    }

    #[test]
    fn it_waits_a_while_for_the_tab_and_the_text() {
        let mut conn = mailbox(|_| {});
        let id = arrives(&conn, "Hi", None);
        conn.execute("UPDATE threads SET routed_tab = 'pending'", [])
            .unwrap();
        assert!(!pass(&mut conn, NOW).unwrap());
        assert!(waits(&conn).unwrap());
        assert!(!has_work(&conn, NOW).unwrap());
        // The tab is chosen, the text still isn't here.
        conn.execute("UPDATE threads SET routed_tab = 'important'", [])
            .unwrap();
        assert!(!pass(&mut conn, NOW + 4_000).unwrap());
        has_body(&conn, id, "Text");
        assert!(pass(&mut conn, NOW + 5_000).unwrap());
        assert_eq!(news(&mut conn), [(id, "Hi".into(), "Text".into())]);

        let bare = arrives(&conn, "Bare", None);
        assert!(pass(&mut conn, NOW + BODY_WAIT_MS).unwrap());
        assert_eq!(news(&mut conn)[1], (bare, "Bare".into(), String::new()));

        // The AI never answers: the tab it is shown in meanwhile counts.
        let stuck = arrives(&conn, "Stuck", Some("x"));
        conn.execute("UPDATE threads SET routed_tab = 'pending'", [])
            .unwrap();
        assert!(!pass(&mut conn, NOW + 29_999).unwrap());
        assert!(pass(&mut conn, NOW + 60_000).unwrap());
        assert_eq!(news(&mut conn)[2].0, stuck);
    }

    #[test]
    fn verification_codes_follow_their_own_setting() {
        for (show, subject) in [(true, "Verification code 123456"), (false, "")] {
            let mut conn = mailbox(|s| s.copy_verification_codes = show);
            arrives(
                &conn,
                "Your verification code is 123456",
                Some("Use 123456"),
            );
            arrives(&conn, "Sign in", Some("Your verification code is 123456"));
            pass(&mut conn, NOW).unwrap();
            for (_, found, excerpt) in news(&mut conn) {
                assert_eq!((found.as_str(), excerpt.as_str()), (subject, ""));
            }
            assert_eq!(news(&mut conn).len(), 2);
        }
    }

    #[test]
    fn what_was_dealt_with_is_taken_back() {
        let deal = [
            "UPDATE messages SET is_read = 1 WHERE id = ?1",
            "UPDATE messages SET folder_id = 2 WHERE id = ?1",
            "DELETE FROM messages WHERE id = ?1",
            "INSERT INTO snoozes (thread_id, account_id, wake_at)
             SELECT thread_id, 1, 9999999999999 FROM messages WHERE id = ?1",
        ];
        for sql in deal {
            let mut conn = mailbox(|_| {});
            conn.execute(
                "INSERT INTO folders (id, account_id, imap_name, role)
                 VALUES (2, 1, 'Archive', 'archive')",
                [],
            )
            .unwrap();
            let kept = arrives(&conn, "Kept", Some("x"));
            let seen = arrives(&conn, "Seen", Some("x"));
            pass(&mut conn, NOW).unwrap();
            // The host has these two, but only confirmed the first.
            let handed = hand_out(&mut conn, 10).unwrap();
            conn.execute("DELETE FROM announcements WHERE seq <= ?1", [handed[0].seq])
                .unwrap();
            let unseen = arrives(&conn, "Unseen", Some("x"));
            pass(&mut conn, NOW).unwrap();
            let early = arrives(&conn, "Early", Some("x"));
            for id in [seen, unseen, early] {
                conn.execute(sql, [id]).unwrap();
            }
            assert!(has_work(&conn, NOW).unwrap());
            assert!(pass(&mut conn, NOW).unwrap(), "{sql}");
            let left = all(&mut conn);
            assert!(
                matches!(&left[0], Announced::New { message, .. } if *message == seen),
                "{sql}"
            );
            assert_eq!(
                left[1..],
                [Announced::Gone {
                    messages: vec![seen]
                }],
                "{sql}"
            );
            assert!(!has_work(&conn, NOW).unwrap(), "{sql}");
            // The other one still can be.
            conn.execute("UPDATE messages SET is_read = 1 WHERE id = ?1", [kept])
                .unwrap();
            assert!(pass(&mut conn, NOW).unwrap());
            assert_eq!(
                all(&mut conn).pop(),
                Some(Announced::Gone {
                    messages: vec![kept]
                })
            );
        }
    }

    #[test]
    fn old_mail_is_never_news() {
        // The host asked for announcements only now.
        let mut conn = mailbox(|_| {});
        let old = arrives(&conn, "Old", Some("x"));
        prepare(&conn, true, false).unwrap();
        assert!(!pass(&mut conn, NOW + STALE_MS + 1).unwrap());
        assert_eq!(outcome(&conn, old).as_deref(), Some("too old"));

        // A backup has announcements and mail that were waiting.
        let shown = arrives(&conn, "Shown", Some("x"));
        pass(&mut conn, NOW).unwrap();
        let waiting = arrives(&conn, "Waiting", Some("x"));
        prepare(&conn, true, true).unwrap();
        assert!(!pass(&mut conn, NOW).unwrap());
        assert!(all(&mut conn).is_empty());
        assert_eq!(outcome(&conn, waiting).as_deref(), Some("restored"));
        // A phone may still show it.
        conn.execute("UPDATE messages SET is_read = 1", []).unwrap();
        assert!(pass(&mut conn, NOW).unwrap());
        let messages = vec![shown];
        assert_eq!(all(&mut conn), [Announced::Gone { messages }]);

        // Turned off.
        arrives(&conn, "New", Some("x"));
        pass(&mut conn, NOW).unwrap();
        prepare(&conn, false, false).unwrap();
        assert!(all(&mut conn).is_empty());
        assert!(gone(&conn, 1).unwrap().is_empty());
    }

    fn missed(conn: &Connection, subject: &str) -> i64 {
        let id = arrives(conn, subject, Some("x"));
        repo::notifications::mark_missed(conn, id).unwrap();
        id
    }

    #[test]
    fn a_few_missed_messages_are_announced_and_many_are_counted() {
        for (count, single) in [(MOST_MISSED, true), (MOST_MISSED + 1, false)] {
            let mut conn = mailbox(|_| {});
            conn.execute_batch(
                "INSERT INTO accounts (id, email, provider, auth_kind, username,
                     imap_host, imap_port, smtp_host, smtp_port, created_at)
                 VALUES (2, 'two@test.dev', 'imap', 'password', 'me', 'h', 993, 'h', 587, 0);",
            )
            .unwrap();
            let ids: Vec<i64> = (0..count)
                .map(|n| missed(&conn, &format!("Mail {n}")))
                .collect();
            conn.execute(
                "UPDATE notification_outbox SET account_id = 2 WHERE message_id = ?1",
                [ids[0]],
            )
            .unwrap();
            // Not counted: read meanwhile, and not in a tab that notifies.
            let read = missed(&conn, "Read");
            conn.execute("UPDATE messages SET is_read = 1 WHERE id = ?1", [read])
                .unwrap();
            let list = missed(&conn, "List");
            conn.execute("UPDATE messages SET is_automated = 1 WHERE id = ?1", [list])
                .unwrap();
            // Live mail doesn't wait for them.
            let live = arrives(&conn, "Live", Some("x"));
            assert!(pass(&mut conn, NOW).unwrap());
            assert_eq!(news(&mut conn)[0].0, live);
            assert_eq!(all(&mut conn).len(), 1);
            assert!(waits(&conn).unwrap() && !has_work(&conn, NOW).unwrap());

            assert!(pass(&mut conn, NOW + MISSED_SETTLE_MS).unwrap());
            let mut told = all(&mut conn);
            told.remove(0);
            if single {
                let told: Vec<i64> = news(&mut conn)[1..].iter().map(|n| n.0).collect();
                assert_eq!(told, ids);
            } else {
                let counts = [(1, count as u32 - 1), (2, 1)];
                assert_eq!(
                    told,
                    counts.map(|(account, count)| Announced::More { account, count })
                );
            }
            assert!(!waits(&conn).unwrap());
            assert!(!pass(&mut conn, NOW + 2 * MISSED_SETTLE_MS).unwrap());
        }
    }

    #[test]
    fn missed_mail_is_counted_only_when_all_of_it_is_decided() {
        let mut conn = mailbox(|_| {});
        let first = missed(&conn, "First");
        conn.execute("UPDATE threads SET routed_tab = 'pending'", [])
            .unwrap();
        // Another page came later.
        let second = missed(&conn, "Second");
        conn.execute(
            "UPDATE notification_outbox SET created_at = ?2 WHERE message_id = ?1",
            params![second, NOW + 5_000],
        )
        .unwrap();
        for at in [0, 10_000, 15_000, 20_000] {
            assert!(!pass(&mut conn, NOW + at).unwrap(), "{at}");
        }
        conn.execute("UPDATE threads SET routed_tab = 'important'", [])
            .unwrap();
        assert!(pass(&mut conn, NOW + 25_000).unwrap());
        let told: Vec<i64> = news(&mut conn).iter().map(|n| n.0).collect();
        assert_eq!(told, [first, second]);
    }

    #[test]
    fn missed_begins_at_the_last_look_at_an_inbox() {
        assert!(was_missed(Some(NOW - 1000), NOW, NOW));
        assert!(was_missed(Some(NOW), NOW - CLOCKS_MS + 1, NOW));
        assert!(!was_missed(Some(NOW), NOW - CLOCKS_MS, NOW));
        // Long ago, and an account that is new or was restored.
        assert!(was_missed(Some(0), NOW - STALE_MS + 1, NOW));
        assert!(!was_missed(Some(0), NOW - STALE_MS, NOW));
        assert!(!was_missed(None, NOW, NOW));

        let conn = mailbox(|_| {});
        let checks = |restored| prepare(&conn, true, restored).unwrap().unwrap();
        assert!(checks(false).is_empty());
        note_checked(&conn, 1, NOW).unwrap();
        note_checked(&conn, 1, NOW + CHECK_APART_MS).unwrap();
        assert_eq!(checks(false), LastChecked::from([(1, NOW)]));
        note_checked(&conn, 1, NOW + CHECK_APART_MS + 1).unwrap();
        assert_eq!(checks(false)[&1], NOW + CHECK_APART_MS + 1);
        // The clock was wrong.
        note_checked(&conn, 1, NOW).unwrap();
        assert_eq!(checks(false)[&1], NOW);
        assert!(checks(true).is_empty() && checks(false).is_empty());
        note_checked(&conn, 1, NOW).unwrap();
        assert_eq!(prepare(&conn, false, false).unwrap(), None);
        assert!(checks(false).is_empty());
    }

    #[test]
    fn a_host_that_never_comes_doesnt_fill_the_disk() {
        let mut conn = mailbox(|_| {});
        let what = Announced::Gone { messages: vec![1] };
        for _ in 0..MOST_WAITING + 5 {
            add(&conn, None, &what, NOW).unwrap();
        }
        trim(&conn, NOW).unwrap();
        let waiting = hand_out(&mut conn, 5000).unwrap();
        assert_eq!(waiting.len() as i64, MOST_WAITING);
        assert_eq!(waiting[0].seq, 6);
        trim(&conn, NOW + KEPT_MS).unwrap();
        assert!(hand_out(&mut conn, 10).unwrap().is_empty());
        // Numbers go on after everything is gone.
        add(&conn, None, &what, NOW).unwrap();
        assert_eq!(hand_out(&mut conn, 10).unwrap()[0].seq, MOST_WAITING + 6);
    }
}
