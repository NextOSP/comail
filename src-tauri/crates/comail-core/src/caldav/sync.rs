//! Per-calendar pull. Order per cycle: push dirty rows first (local intent
//! wins), then for each enabled collection a ctag gate, an incremental
//! sync-collection REPORT (RFC 6578) when we hold a token, a calendar-query
//! fallback otherwise, and calendar-multiget for changed resources.

use std::collections::{HashMap, HashSet};

use crate::calendar::{IcsEvent, parse_ics};
use crate::db::Db;
use crate::db::repo;
use crate::error::{CoreError, Result};
use crate::events::{CoreEvent, EventBus, NewEventInfo};
use crate::models::{Calendar, now_ms};

use super::{Transport, err, push, xml};

const MULTIGET_BATCH: usize = 50;

/// Normalize an href to path form so stored values compare stably no matter
/// whether the server answered with absolute URLs or paths.
pub(crate) fn href_path(href: &str) -> String {
    match url::Url::parse(href) {
        Ok(u) => u.path().to_string(),
        Err(_) => href.to_string(),
    }
}

/// One account's full pull. Returns true when anything changed.
pub async fn sync_account(
    db: &Db,
    bus: &EventBus,
    t: &dyn Transport,
    account_id: i64,
    staging: &crate::files::Staging,
) -> Result<bool> {
    // Local changes first - their PUTs establish etags the pull then agrees with.
    let (pushed, mut first_error) = match push::push_dirty(db, bus, t, account_id, staging).await {
        Ok(pushed) => (pushed, None),
        Err(CoreError::NeedsReauth) => return Err(CoreError::NeedsReauth),
        Err(e) => (false, Some(e)),
    };

    let calendars = db
        .read(move |conn| repo::caldav::list_calendars(conn, Some(account_id)))
        .await?;
    let mut changed_any = pushed;
    let mut new_events: Vec<NewEventInfo> = Vec::new();

    for cal in calendars.into_iter().filter(|c| c.enabled) {
        match sync_calendar(db, t, &cal).await {
            Ok((changed, fresh)) => {
                changed_any |= changed;
                new_events.extend(fresh);
            }
            Err(CoreError::NeedsReauth) => return Err(CoreError::NeedsReauth),
            Err(e) => {
                tracing::warn!("calendar {} sync failed: {e}", cal.id);
                first_error.get_or_insert(e);
            }
        }
    }

    if changed_any {
        bus.emit(CoreEvent::CalendarUpdated { account_id });
    }
    if !new_events.is_empty() {
        bus.emit(CoreEvent::CalendarEventsAdded {
            account_id,
            events: new_events,
        });
    }
    first_error.map_or(Ok(changed_any), Err)
}

async fn sync_calendar(
    db: &Db,
    t: &dyn Transport,
    calendar: &Calendar,
) -> Result<(bool, Vec<NewEventInfo>)> {
    let Calendar {
        id: calendar_id,
        account_id,
        ..
    } = *calendar;
    let calendar_url = &calendar.url;
    let (stored_ctag, stored_token) = db
        .read(move |conn| repo::caldav::sync_state(conn, calendar_id))
        .await?;

    // Cheap gate: unchanged ctag = nothing to do.
    let resp = t
        .request(
            "PROPFIND",
            calendar_url,
            Some("0"),
            &[],
            Some(xml::propfind_ctag()),
        )
        .await?;
    let (ctag, current_token) = if resp.status == 207 {
        let ms = xml::parse_multistatus(&resp.body)?;
        let items = ms.requested_items(&[href_path(calendar_url)])?;
        let item = &items[0];
        // Some servers implement neither optional collection property.
        (item.ctag.clone(), item.sync_token.clone())
    } else {
        (None, None)
    };
    if calendar.last_synced_at.is_some()
        && (ctag.is_some() || current_token.is_some())
        && ctag
            .as_ref()
            .is_none_or(|v| Some(v) == stored_ctag.as_ref())
        && current_token
            .as_ref()
            .is_none_or(|v| Some(v) == stored_token.as_ref())
    {
        return Ok((false, Vec::new()));
    }

    let local: HashMap<String, Option<String>> = db
        .read(move |conn| repo::calendar::hrefs_for_calendar(conn, calendar_id))
        .await?
        .into_iter()
        .map(|(_, href, etag)| (href, etag))
        .collect();
    let collection_path = href_path(calendar_url);
    let mut removed = Vec::new();
    let mut changed = Vec::new();
    let mut missing_from_listing = HashSet::new();
    let mut incremental_token = None;
    if let Some(token) = &stored_token {
        let resp = t
            .request(
                "REPORT",
                calendar_url,
                Some("1"),
                &[],
                Some(xml::report_sync_collection(token)),
            )
            .await?;
        let report = match resp.status {
            207 => Some(xml::parse_multistatus(&resp.body)?),
            403 | 405 | 409 | 501 => None,
            status => return Err(err(format!("sync-collection: HTTP {status}"))),
        };
        if let Some(ms) = report.filter(|ms| !ms.invalid_sync_token) {
            let token = ms
                .sync_token
                .ok_or_else(|| err("sync-collection omitted sync token"))?;
            let mut seen = HashSet::new();
            for item in ms.items {
                let path = href_path(&item.href);
                if !seen.insert(path.clone()) {
                    return Err(err("duplicate resource in sync-collection"));
                }
                if matches!(item.response_status, Some(404 | 410)) && path != collection_path {
                    removed.push(path);
                } else if !(200..300).contains(&item.status) {
                    return Err(err(format!(
                        "sync-collection: resource HTTP {}",
                        item.status
                    )));
                } else if path != collection_path && !item.is_collection {
                    changed.push((path, item.etag));
                }
            }
            incremental_token = Some(token);
        }
    }
    let incremental = incremental_token.is_some();
    if !incremental {
        let resp = t
            .request(
                "REPORT",
                calendar_url,
                Some("1"),
                &[],
                Some(xml::report_calendar_query()),
            )
            .await?;
        if resp.status != 207 {
            return Err(err(format!("calendar-query: HTTP {}", resp.status)));
        }
        let ms = xml::parse_multistatus(&resp.body)?;
        let mut listed = HashSet::new();
        for item in ms.items {
            if !(200..300).contains(&item.status) {
                return Err(err(format!(
                    "calendar-query: resource HTTP {}",
                    item.status
                )));
            }
            let path = href_path(&item.href);
            if !listed.insert(path.clone()) {
                return Err(err("duplicate resource in calendar-query"));
            }
            if path != collection_path && !item.is_collection {
                changed.push((path, item.etag));
            }
        }
        // An omitted resource alone is not evidence of deletion. Confirm the
        // difference by querying its exact href, including for an empty listing.
        missing_from_listing.extend(local.keys().filter(|h| !listed.contains(*h)).cloned());
    }
    let new_token = incremental_token.or(current_token);
    if calendar.last_synced_at.is_some() {
        changed.retain(|(href, etag)| etag.is_none() || local.get(href) != Some(etag));
    }
    let mut fetch: Vec<_> = changed.into_iter().map(|(h, _)| h).collect();
    fetch.extend(missing_from_listing.iter().cloned());
    let mut changed_any = false;
    // Events inserted for the first time, surfaced as "new event" notifications
    // - but only for an incremental pull. The initial full sync would otherwise
    // flag every existing event as new.
    let mut new_events: Vec<NewEventInfo> = Vec::new();

    // Fetch changed resources in batches.
    for hrefs in fetch.chunks(MULTIGET_BATCH) {
        let resp = t
            .request(
                "REPORT",
                calendar_url,
                Some("1"),
                &[],
                Some(xml::report_multiget(hrefs)),
            )
            .await?;
        if resp.status != 207 {
            return Err(err(format!("multiget: HTTP {}", resp.status)));
        }
        let ms = xml::parse_multistatus(&resp.body)?;
        let mut items = Vec::new();
        for item in ms.requested_items(hrefs)? {
            let path = href_path(&item.href);
            if matches!(item.response_status, Some(404 | 410)) {
                removed.push(path);
                continue;
            }
            if !(200..300).contains(&item.status) {
                return Err(err(format!("multiget: resource HTTP {}", item.status)));
            }
            let etag = item
                .etag
                .ok_or_else(|| err("calendar-multiget omitted etag"))?;
            let ics = item
                .calendar_data
                .ok_or_else(|| err("calendar-multiget omitted calendar-data"))?;
            let Some(master) = parse_resource(&ics)? else {
                // An incremental listing can include tasks from a mixed collection.
                if local.contains_key(&path) {
                    removed.push(path);
                }
                continue;
            };
            if missing_from_listing.contains(&path) {
                return Err(err("calendar-query omitted an existing event"));
            }
            items.push((path, etag, ics, master));
        }
        if items.is_empty() {
            continue;
        }
        changed_any = true;
        let batch_new = db
            .write(move |conn| {
                let tx = conn.transaction()?;
                let mut fresh: Vec<NewEventInfo> = Vec::new();
                for (href, etag, ics, master) in &items {
                    let inserted = repo::calendar::upsert_remote(
                        &tx,
                        account_id,
                        calendar_id,
                        href,
                        etag,
                        ics,
                        master,
                    )?;
                    if inserted {
                        fresh.push(NewEventInfo {
                            summary: master.summary.clone(),
                            starts_at: master.starts_at_ms,
                            all_day: master.all_day,
                        });
                    }
                }
                tx.commit()?;
                Ok(fresh)
            })
            .await?;
        new_events.extend(batch_new);
    }

    // Only the incremental path yields genuinely-new events worth announcing;
    // the initial/fallback full pull inserts the whole collection.
    if !incremental {
        new_events.clear();
    }

    changed_any |= !removed.is_empty();
    let synced_at = now_ms();
    db.write(move |conn| {
        let tx = conn.transaction()?;
        for href in &removed {
            repo::calendar::delete_by_href(&tx, calendar_id, href)?;
        }
        repo::caldav::set_sync_state(
            &tx,
            calendar_id,
            ctag.as_deref(),
            new_token.as_deref(),
            synced_at,
        )?;
        tx.commit()?;
        Ok(())
    })
    .await?;
    Ok((changed_any, new_events))
}

/// DAV collections can contain tasks and detached instances. Preserve the master
/// and its raw exceptions together, and reject a partially parseable resource.
pub(super) fn parse_resource(ics: &str) -> Result<Option<IcsEvent>> {
    let Some((uid, expected)) = super::ical_edit::resource_identity(ics)? else {
        return Ok(None);
    };
    let mut events = std::panic::catch_unwind(|| parse_ics(ics))
        .map_err(|_| err("unreadable calendar resource"))?;
    if events.is_empty() || events.len() != expected || events.iter().any(|e| e.uid != uid) {
        return Err(err("calendar resource contains an unreadable event"));
    }
    let master = events
        .iter()
        .position(|e| e.recurrence_id_ms.is_none())
        .unwrap_or(0);
    Ok(Some(events.swap_remove(master)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::caldav::http::{DavResponse, MockTransport};

    pub(crate) async fn seed_db() -> (Db, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        db.write(|c| {
            crate::db::testutil::seed_account(c);
            c.execute(
                "INSERT INTO caldav_config (account_id, kind, base_url) VALUES (1,'generic','https://dav.example.com/')",
                [],
            )?;
            c.execute(
                "INSERT INTO calendars (id, account_id, url, enabled) VALUES (10, 1, 'https://dav.example.com/cal/me/work/', 1)",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        (db, dir)
    }

    pub(crate) fn ms207(body: &str) -> DavResponse {
        DavResponse {
            effective_url: None,
            status: 207,
            etag: None,
            body: body.into(),
        }
    }

    const CTAG_1: &str = r#"<d:multistatus xmlns:d="DAV:" xmlns:cs="http://calendarserver.org/ns/"><d:response><d:href>/cal/me/work/</d:href><d:propstat><d:prop><cs:getctag>c1</cs:getctag><d:sync-token>tok-1</d:sync-token></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#;
    const QUERY_ONE: &str = r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/cal/me/work/a.ics</d:href><d:propstat><d:prop><d:getetag>"e1"</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#;
    const MULTIGET_ONE: &str = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:response><d:href>/cal/me/work/a.ics</d:href><d:propstat><d:prop><d:getetag>"e1"</d:getetag><c:calendar-data>BEGIN:VCALENDAR
BEGIN:VEVENT
UID:a@server
SUMMARY:Pulled
DTSTART:20260801T090000Z
DTEND:20260801T100000Z
END:VEVENT
END:VCALENDAR</c:calendar-data></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#;
    const SYNC_REMOVE: &str = r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/cal/me/work/a.ics</d:href><d:status>HTTP/1.1 404 Not Found</d:status></d:response><d:sync-token>tok-2</d:sync-token></d:multistatus>"#;

    #[tokio::test]
    async fn initial_full_sync_then_incremental_removal() {
        let (db, _dir) = seed_db().await;
        let bus = EventBus::new();

        // Cycle 1: no token yet -> ctag probe, calendar-query, multiget.
        let t = MockTransport::new(vec![ms207(CTAG_1), ms207(QUERY_ONE), ms207(MULTIGET_ONE)]);
        let changed = sync_account(&db, &bus, &t, 1, &crate::files::Staging::plain(_dir.path()))
            .await
            .unwrap();
        assert!(changed);
        let events = db
            .read(|c| repo::calendar::list_range(c, 0, i64::MAX / 2))
            .await
            .unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].summary.as_deref(), Some("Pulled"));

        // Cycle 2: same ctag -> nothing else fetched.
        let t = MockTransport::new(vec![ms207(CTAG_1)]);
        let changed = sync_account(&db, &bus, &t, 1, &crate::files::Staging::plain(_dir.path()))
            .await
            .unwrap();
        assert!(!changed);
        assert_eq!(t.seen.lock().unwrap().len(), 1);

        // Cycle 3: new ctag, incremental removal via stored token.
        let ctag2 = CTAG_1.replace("c1", "c2").replace("tok-1", "tok-2");
        let t = MockTransport::new(vec![ms207(&ctag2), ms207(SYNC_REMOVE)]);
        let changed = sync_account(&db, &bus, &t, 1, &crate::files::Staging::plain(_dir.path()))
            .await
            .unwrap();
        assert!(changed);
        let events = db
            .read(|c| repo::calendar::list_range(c, 0, i64::MAX / 2))
            .await
            .unwrap();
        assert!(events.is_empty());
    }

    #[tokio::test]
    async fn invalid_sync_token_falls_back_to_query() {
        let (db, _dir) = seed_db().await;
        let bus = EventBus::new();
        db.write(|c| repo::caldav::set_sync_state(c, 10, Some("old"), Some("stale-token"), 1))
            .await
            .unwrap();

        let invalid = DavResponse {
            effective_url: None,
            status: 409,
            etag: None,
            body: "<d:error xmlns:d=\"DAV:\"><d:valid-sync-token/></d:error>".into(),
        };
        let t = MockTransport::new(vec![
            ms207(CTAG_1),
            invalid,
            ms207(QUERY_ONE),
            ms207(MULTIGET_ONE),
        ]);
        let changed = sync_account(&db, &bus, &t, 1, &crate::files::Staging::plain(_dir.path()))
            .await
            .unwrap();
        assert!(changed);
        let events = db
            .read(|c| repo::calendar::list_range(c, 0, i64::MAX / 2))
            .await
            .unwrap();
        assert_eq!(events.len(), 1);
    }

    const EMPTY: &str = r#"<d:multistatus xmlns:d="DAV:"/>"#;
    async fn pull(db: &Db, t: &dyn Transport) -> Result<(bool, Vec<NewEventInfo>)> {
        let calendar = db
            .read(|c| repo::caldav::get_calendar(c, 10))
            .await?
            .unwrap();
        sync_calendar(db, t, &calendar).await
    }

    async fn seeded_calendar() -> (Db, tempfile::TempDir) {
        let (db, dir) = seed_db().await;
        let t = MockTransport::new(vec![ms207(CTAG_1), ms207(QUERY_ONE), ms207(MULTIGET_ONE)]);
        pull(&db, &t).await.unwrap();
        (db, dir)
    }

    async fn assert_cached(db: &Db) {
        let (state, hrefs) = db
            .read(|conn| {
                Ok((
                    repo::caldav::sync_state(conn, 10)?,
                    repo::calendar::hrefs_for_calendar(conn, 10)?,
                ))
            })
            .await
            .unwrap();
        assert_eq!(state, (Some("c1".into()), Some("tok-1".into())));
        assert_eq!(hrefs.len(), 1);
        assert_eq!(hrefs[0].2.as_deref(), Some("\"e1\""));
    }

    #[tokio::test]
    async fn omission_in_full_query_requires_confirmation_before_delete() {
        let (db, _dir) = seeded_calendar().await;
        let gate = CTAG_1.replace("c1", "c2").replace("tok-1", "tok-2");
        let expired = || DavResponse {
            status: 409,
            ..ms207("")
        };
        for unconfirmed in [EMPTY, MULTIGET_ONE] {
            let t = MockTransport::new(vec![
                ms207(&gate),
                expired(),
                ms207(EMPTY),
                ms207(unconfirmed),
            ]);
            assert!(pull(&db, &t).await.is_err());
            assert_cached(&db).await;
        }
        let t = MockTransport::new(vec![
            ms207(&gate),
            expired(),
            ms207(EMPTY),
            ms207(SYNC_REMOVE),
        ]);
        assert!(pull(&db, &t).await.unwrap().0);
        let rows = db
            .read(|conn| repo::calendar::hrefs_for_calendar(conn, 10))
            .await
            .unwrap();
        assert!(rows.is_empty());
    }

    #[tokio::test]
    async fn failed_member_in_full_listing_does_not_remove_other_cached_events() {
        let (db, _dir) = seeded_calendar().await;
        let gate = CTAG_1.replace("c1", "c2");
        let expired = ms207(
            r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/cal/me/work/</d:href>
            <d:status>HTTP/1.1 403 Forbidden</d:status><d:error><d:valid-sync-token/></d:error>
            </d:response></d:multistatus>"#,
        );
        let listing = QUERY_ONE.replace("a.ics", "b.ics").replace("</d:multistatus>",
            "<d:response><d:href>/cal/me/work/c.ics</d:href><d:status>HTTP/1.1 503 Unavailable</d:status></d:response></d:multistatus>");
        let t = MockTransport::new(vec![ms207(&gate), expired, ms207(&listing)]);
        assert!(pull(&db, &t).await.is_err());
        assert_eq!(t.seen.lock().unwrap().len(), 3);
        assert_cached(&db).await;
    }

    #[tokio::test]
    async fn incomplete_incremental_response_retries_from_last_good_token() {
        let (db, _dir) = seeded_calendar().await;
        let gate = CTAG_1.replace("tok-1", "tok-2"); // conflicting ctag and token still requires a pull
        let changed = QUERY_ONE.replace("e1", "e2").replace(
            "</d:multistatus>",
            "<d:sync-token>tok-2</d:sync-token></d:multistatus>",
        );
        let failed_status = SYNC_REMOVE.replace("404 Not Found", "503 Unavailable");
        let no_token = changed.replace("<d:sync-token>tok-2</d:sync-token>", "");
        for body in [&failed_status, &no_token] {
            let t = MockTransport::new(vec![ms207(&gate), ms207(body)]);
            assert!(pull(&db, &t).await.is_err());
            assert_cached(&db).await;
        }
        for body in [
            EMPTY,
            QUERY_ONE,
            &MULTIGET_ONE.replace("END:VCALENDAR", ""),
            &failed_status,
        ] {
            let t = MockTransport::new(vec![ms207(&gate), ms207(&changed), ms207(body)]);
            assert!(pull(&db, &t).await.is_err());
            assert_cached(&db).await;
        }
        let t = MockTransport::new(vec![
            ms207(&gate),
            ms207(&changed),
            ms207(&MULTIGET_ONE.replace("e1", "e2")),
        ]);
        assert!(pull(&db, &t).await.unwrap().0);
        let (token, etag) = db
            .read(|conn| {
                Ok((
                    repo::caldav::sync_state(conn, 10)?.1,
                    repo::calendar::hrefs_for_calendar(conn, 10)?[0].2.clone(),
                ))
            })
            .await
            .unwrap();
        assert_eq!(token.as_deref(), Some("tok-2"));
        assert_eq!(etag.as_deref(), Some("\"e2\""));
    }

    #[tokio::test]
    async fn keeps_master_and_detached_exception_from_multiget() {
        let (db, _dir) = seed_db().await;
        let series = MULTIGET_ONE.replace("END:VEVENT", "RRULE:FREQ=DAILY;COUNT=3\nEND:VEVENT").replace("END:VCALENDAR",
            "BEGIN:VEVENT\nUID:a@server\nRECURRENCE-ID:20260802T090000Z\nDTSTART:20260802T110000Z\nSUMMARY:Moved\nEND:VEVENT\nEND:VCALENDAR");
        let t = MockTransport::new(vec![ms207(CTAG_1), ms207(QUERY_ONE), ms207(&series)]);
        assert!(pull(&db, &t).await.unwrap().0);
        let (summary, raw): (String, String) = db
            .read(|c| {
                Ok(c.query_row(
                    "SELECT summary, ical_raw FROM calendar_events WHERE ical_uid='a@server'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(summary, "Pulled");
        assert!(raw.contains("SUMMARY:Moved"));
    }

    #[tokio::test]
    async fn reset_checkpoint_repairs_even_a_matching_cached_etag() {
        let (db, _dir) = seeded_calendar().await;
        db.write(|c| {
            c.execute(
                "UPDATE calendar_events SET ical_raw='partial data', summary='truncated'",
                [],
            )?;
            c.execute(
                "UPDATE calendars SET ctag=NULL, sync_token=NULL, last_synced_at=NULL",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let t = MockTransport::new(vec![ms207(CTAG_1), ms207(QUERY_ONE), ms207(MULTIGET_ONE)]);
        assert!(pull(&db, &t).await.unwrap().0);
        let events = db
            .read(|c| repo::calendar::list_range(c, 0, i64::MAX / 2))
            .await
            .unwrap();
        assert_eq!(events[0].summary.as_deref(), Some("Pulled"));
    }

    #[tokio::test]
    async fn dirty_local_edit_survives_pull() {
        let (db, _dir) = seeded_calendar().await;
        let bus = EventBus::new();
        db.write(|c| {
            c.execute(
                "UPDATE calendar_events SET summary = 'Mine', dirty = 1 WHERE ical_uid = 'a@server'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();

        // The local PUT fails. An independent remote insertion still arrives,
        // and the caller must see that a write needs retrying.
        let put_fail = DavResponse {
            status: 500,
            ..ms207("")
        };
        let gate = CTAG_1.replace("c1", "c2").replace("tok-1", "tok-2");
        let delta = QUERY_ONE.replace("a.ics", "b.ics").replace(
            "</d:multistatus>",
            "<d:sync-token>tok-2</d:sync-token></d:multistatus>",
        );
        let inserted = MULTIGET_ONE
            .replace("a.ics", "b.ics")
            .replace("a@server", "b@server");
        let t = MockTransport::new(vec![
            put_fail,
            ms207(&gate),
            ms207(&delta),
            ms207(&inserted),
        ]);
        assert!(
            sync_account(&db, &bus, &t, 1, &crate::files::Staging::plain(_dir.path()))
                .await
                .is_err()
        );
        let events = db
            .read(|c| repo::calendar::list_range(c, 0, i64::MAX / 2))
            .await
            .unwrap();
        assert_eq!(events.len(), 2);
        assert!(
            events
                .iter()
                .any(|ev| ev.summary.as_deref() == Some("Mine"))
        );
        assert!(
            events
                .iter()
                .any(|ev| ev.summary.as_deref() == Some("Pulled"))
        );
    }
}
