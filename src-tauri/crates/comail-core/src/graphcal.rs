//! Microsoft 365 calendar sync over Graph. Outlook.com and Microsoft 365
//! expose no CalDAV endpoint, so Microsoft accounts sync their calendar via
//! the Graph API instead: push local dirty rows first (create/patch/delete),
//! then an incremental calendarView delta pull per enabled calendar, sharing
//! the CalDAV task loop, tables and event bus.
//!
//! calendarView expands recurring series into occurrences server-side, so no
//! RRULE handling happens here: each occurrence is stored as its own row
//! (rrule stays NULL and the local expander skips them). The delta link is
//! kept in the calendar's `sync_token` column; a `410 Gone` restarts from a
//! fresh window.

use crate::calendar::{IcsAttendee, IcsEvent, outside, stuck};
use crate::db::Db;
use crate::db::repo;
use crate::db::repo::calendar::SyncRow;
use crate::error::{CoreError, Result};
use crate::events::{CoreEvent, EventBus, NewEventInfo};
use crate::graph;
use crate::models::{Provider, now_ms};
use crate::oauth::tokens::TokenProvider;

/// Renew before the extra month at the far end of the window is used up.
const WINDOW_PAST_MS: i64 = 90 * 86_400_000;
const WINDOW_FUTURE_MS: i64 = 400 * 86_400_000;
const RENEW_MS: i64 = 30 * 86_400_000;

/// One account's full Graph calendar cycle. Returns true when anything
/// changed, mirroring `caldav::sync::sync_account`.
pub async fn sync_account(
    db: &Db,
    bus: &EventBus,
    tokens: &TokenProvider,
    account_id: i64,
) -> Result<bool> {
    let token = tokens
        .access_token_for_scope(
            account_id,
            Provider::Microsoft,
            crate::oauth::providers::MS_CALENDARS_SCOPE,
        )
        .await?;

    // Local changes first, so the pull sees (and agrees with) their results.
    let mut failure = None;
    let mut changed_any = false;
    let rows = db
        .read(move |conn| repo::calendar::dirty_rows(conn, account_id))
        .await?;
    for row in rows {
        match push_row(db, &token, account_id, &row).await {
            Ok(()) => {
                outside::answered(db, row.event.id).await?;
                stuck::push_worked(db, bus, &row).await?;
                changed_any = true;
            }
            Err(CoreError::NeedsReauth) => return Err(CoreError::NeedsReauth),
            Err(e) => {
                tracing::warn!("graph push of event {} failed: {e}", row.event.id);
                stuck::push_failed(db, bus, &row, &e).await?;
                failure.get_or_insert(e);
            }
        }
    }

    let calendars = db
        .read(move |conn| repo::caldav::list_calendars(conn, Some(account_id)))
        .await?;
    let mut new_events: Vec<NewEventInfo> = Vec::new();

    for cal in calendars.into_iter().filter(|c| c.enabled) {
        match sync_calendar(db, &token, account_id, cal.id, &cal.url).await {
            Ok((changed, fresh)) => {
                changed_any |= changed;
                new_events.extend(fresh);
            }
            Err(CoreError::NeedsReauth) => return Err(CoreError::NeedsReauth),
            Err(e) => {
                tracing::warn!("graph calendar {} sync failed: {e}", cal.id);
                failure.get_or_insert(e);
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
    failure.map_or(Ok(changed_any), Err)
}

async fn push_row(db: &Db, token: &str, account_id: i64, row: &SyncRow) -> Result<()> {
    if row.deleted {
        let mut href = row.caldav_href.clone();
        if href.is_none() && outside::unanswered(db, row.event.id).await? {
            let calendar = target(db, account_id, row).await?;
            href = graph::find_created(token, &calendar.url, &row.ical_uid, row.event.starts_at)
                .await?
                .map(|e| e.id);
        }
        if let Some(href) = &href {
            outside::before_change(db, row.event.id, row.sequence).await?;
            graph::delete_calendar_event(token, href).await?;
        }
        let sent = row.clone();
        db.write(move |conn| repo::calendar::finish_delete(conn, &sent))
            .await?;
        return Ok(());
    }

    let ev = graph_event(&row.event);
    let current = edit_projection(&row.event)?;
    let sent_base = current.to_string();
    let sent = row.clone();
    match &row.caldav_href {
        Some(href) => {
            let conflict_message = "This Microsoft event also changed in Outlook. Reopen it in Slim Email, review the Outlook copy and change the fields you want to send.";
            let base = match row.ical_raw.as_deref().filter(|raw| !raw.is_empty()) {
                Some("graph:review-edit") => {
                    return Err(CoreError::CalDav(conflict_message.into()));
                }
                Some(raw) => serde_json::from_str(raw)?,
                None => {
                    let remote = graph::get_calendar_event(token, href).await?;
                    let base = legacy_base(row, &remote)?;
                    if row
                        .etag
                        .as_ref()
                        .is_none_or(|etag| Some(etag) != remote.etag.as_ref())
                        && base != current
                    {
                        let id = row.event.id;
                        let version = row.sequence;
                        db.write(move |conn| {
                            conn.execute("UPDATE calendar_events SET ical_raw = 'graph:review-edit'
                                WHERE id = ?1 AND sequence = ?2 AND dirty = 1 AND COALESCE(ical_raw, '') = ''",
                                (id, version))?;
                            Ok(())
                        }).await?;
                        return Err(CoreError::CalDav(conflict_message.into()));
                    }
                    base
                }
            };
            let mut patch = changed_fields(&base, &current);
            // Outlook keeps the Teams join details inside the notes, so new
            // notes go above them and the rest of the body stays as it was.
            let mut before = None;
            if patch.get("body").is_some() {
                let (stored, html) = graph::event_body(token, href).await?;
                if stored.online {
                    let notes = row.event.description.as_deref();
                    let html_with_notes = graph::replace_meeting_notes(&html, notes)
                        .ok_or_else(|| CoreError::CalDav("To keep the Microsoft online meeting link, restore the previous notes and link in Slim Email and edit the meeting notes in Outlook.".into()))?;
                    patch["body"]["content"] = serde_json::json!(html_with_notes);
                    before = Some(html);
                }
            }
            let adding_teams = patch.get("isOnlineMeeting").is_some();
            if adding_teams {
                require_teams(db, token, row.event.calendar_id).await?;
            }
            let mut stored = None;
            if patch.as_object().is_some_and(|fields| !fields.is_empty())
                && outside::before_change(db, row.event.id, row.sequence).await?
            {
                // The earlier request may have arrived without its answer.
                // Outlook mails guests for each change, so send only what it
                // doesn't have.
                let remote = graph::get_calendar_event(token, href).await?;
                let there = legacy_base(row, &remote)?;
                if let Some(fields) = patch.as_object_mut() {
                    fields.retain(|name, _| there.get(name) != current.get(name));
                }
                if remote.teams {
                    stored = Some(graph::StoredEvent {
                        id: remote.id,
                        online: true,
                        join_url: remote.join_url,
                    });
                }
            }
            if patch.as_object().is_some_and(|fields| !fields.is_empty()) {
                let updated = graph::update_calendar_event(token, href, &patch).await?;
                if let Some(html) = before.filter(|_| !updated.online) {
                    let undo = serde_json::json!({
                        "body": { "contentType": "HTML", "content": html },
                        "isOnlineMeeting": true,
                        "onlineMeetingProvider": "teamsForBusiness",
                    });
                    let restored = graph::update_calendar_event(token, href, &undo)
                        .await
                        .is_ok_and(|e| e.online);
                    return Err(CoreError::CalDav(if restored {
                        "Outlook dropped the Teams meeting when the notes changed, so the old notes were put back. Edit the notes in Outlook.".into()
                    } else {
                        "Outlook dropped the Teams meeting when the notes changed. Open this event in Outlook and turn the Teams meeting back on.".into()
                    }));
                }
                stored = Some(updated);
            }
            let calendar_id = match row.event.calendar_id {
                Some(id) => id,
                None => return Err(CoreError::CalDav("synced event without calendar".into())),
            };
            let href = href.clone();
            db.write(move |conn| {
                if let Some(stored) = stored.filter(|_| adding_teams) {
                    save_teams_link(conn, sent.event.id, &stored)?;
                }
                repo::calendar::clear_dirty_set_etag(
                    conn,
                    &sent,
                    calendar_id,
                    &href,
                    None,
                    &sent_base,
                )
            })
            .await?;
        }
        None => {
            let default = target(db, account_id, row).await?;
            // Checked before guests hear about it: Outlook would invite them
            // to a meeting nobody can join.
            if ev.teams && !graph::allows_teams(token, Some(&default.url)).await? {
                return Err(CoreError::CalDav(NO_TEAMS.into()));
            }
            let repeated = outside::before_change(db, row.event.id, row.sequence).await?;
            let mut there = None;
            if repeated {
                // Outlook ignores a repeated transactionId, but doesn't say for
                // how long, and a copy may be restored much later.
                there =
                    graph::find_created(token, &default.url, &row.ical_uid, ev.start_ms).await?;
            }
            let stored = match there {
                Some(there) => there,
                None => {
                    graph::create_calendar_event(
                        token,
                        Some(&default.url),
                        &ev,
                        Some(&row.ical_uid),
                    )
                    .await?
                }
            };
            let id = stored.id.clone();
            if id.is_empty() {
                return Err(CoreError::Other("graph create returned no event id".into()));
            }
            let calendar_id = default.id;
            let teams = ev.teams;
            db.write(move |conn| {
                if teams {
                    save_teams_link(conn, sent.event.id, &stored)?;
                }
                repo::calendar::clear_dirty_set_etag(
                    conn,
                    &sent,
                    calendar_id,
                    &id,
                    None,
                    &sent_base,
                )
            })
            .await?;
        }
    }
    Ok(())
}

/// The event's chosen calendar, or the account's default when none was chosen
/// or it vanished or was turned off.
async fn target(db: &Db, account_id: i64, row: &SyncRow) -> Result<crate::models::Calendar> {
    if let Some(id) = row.event.calendar_id {
        let chosen = db
            .read(move |conn| repo::caldav::get_calendar(conn, id))
            .await?
            .filter(|c| c.enabled && !c.read_only);
        if let Some(chosen) = chosen {
            return Ok(chosen);
        }
    }
    db.read(move |conn| repo::caldav::default_calendar(conn, account_id))
        .await?
        .ok_or_else(|| CoreError::CalDav("no calendar to write to".into()))
}

pub(crate) const NO_TEAMS: &str = "This Outlook calendar can't create Teams meetings. Microsoft offers them on work and school accounts, so choose another calendar or use Zoom.";

async fn require_teams(db: &Db, token: &str, calendar_id: Option<i64>) -> Result<()> {
    let calendar = match calendar_id {
        Some(id) => {
            db.read(move |conn| repo::caldav::get_calendar(conn, id))
                .await?
        }
        None => None,
    };
    if graph::allows_teams(token, calendar.as_ref().map(|c| c.url.as_str())).await? {
        Ok(())
    } else {
        Err(CoreError::CalDav(NO_TEAMS.into()))
    }
}

/// Keep the link Outlook made. When Outlook stored a plain event instead, the
/// event stops claiming to be a Teams meeting, which the UI reports.
fn save_teams_link(
    conn: &rusqlite::Connection,
    event_id: i64,
    stored: &graph::StoredEvent,
) -> Result<()> {
    repo::calendar::set_meeting(
        conn,
        event_id,
        stored.online.then_some("teams"),
        stored.join_url.as_deref(),
    )
}

fn graph_event(ev: &crate::models::CalendarEvent) -> graph::GraphEvent<'_> {
    let teams = ev.meeting_provider.as_deref() == Some("teams");
    graph::GraphEvent {
        subject: ev.summary.as_deref().unwrap_or(""),
        // Outlook writes the join details of a Teams meeting itself.
        body_html: graph::event_body_html(
            ev.description.as_deref(),
            ev.join_url.as_deref().filter(|_| !teams),
        ),
        teams,
        location: ev.location.as_deref(),
        start_ms: ev.starts_at,
        end_ms: ev.ends_at.unwrap_or(ev.starts_at + 1_800_000),
        all_day: ev.all_day,
        attendees: ev
            .attendees
            .iter()
            .map(|a| graph::GraphAttendee {
                email: a.email.clone(),
                name: a.name.clone(),
            })
            .collect(),
    }
}

/// A snapshot of editable fields only. Omitted Graph fields keep their exact provider values.
pub(crate) fn edit_projection(ev: &crate::models::CalendarEvent) -> Result<serde_json::Value> {
    let mut payload = graph::event_payload(&graph_event(ev), None)?;
    if payload.get("body").is_none() {
        payload["body"] = serde_json::json!({ "contentType": "HTML", "content": "" });
    }
    if payload.get("location").is_none() {
        payload["location"] = serde_json::json!({ "displayName": "" });
    }
    Ok(payload)
}

fn changed_fields(base: &serde_json::Value, current: &serde_json::Value) -> serde_json::Value {
    serde_json::Value::Object(
        current
            .as_object()
            .expect("event projection")
            .iter()
            .filter(|(key, value)| base.get(*key) != Some(*value))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    )
}

/// Earlier Comail versions saved the preview and no pre-edit snapshot. Rebuild
/// their comparison values from Graph, allowing the old preview to match unchanged notes.
fn legacy_base(row: &SyncRow, remote: &graph::DeltaEvent) -> Result<serde_json::Value> {
    let mut ev = row.event.clone();
    ev.summary = remote.subject.clone();
    ev.location = remote.location.clone();
    ev.description = if ev.description == remote.body_preview {
        remote.body_preview.clone()
    } else {
        remote.description.clone()
    };
    ev.join_url = remote.join_url.clone();
    ev.meeting_provider = remote.teams.then(|| "teams".to_owned());
    ev.starts_at = remote.start_ms;
    ev.ends_at = remote.end_ms;
    ev.all_day = remote.all_day;
    ev.attendees = remote
        .attendees
        .iter()
        .map(|(email, name, status)| crate::models::EventAttendee {
            email: email.clone(),
            name: name.clone(),
            partstat: status.clone(),
        })
        .collect();
    edit_projection(&ev)
}

async fn sync_calendar(
    db: &Db,
    token: &str,
    account_id: i64,
    calendar_id: i64,
    graph_cal_id: &str,
) -> Result<(bool, Vec<NewEventInfo>)> {
    sync_window(
        db,
        account_id,
        calendar_id,
        graph_cal_id,
        now_ms(),
        |url| async move { graph::delta_page(token, &url).await },
    )
    .await
}

async fn sync_window<F, Fut>(
    db: &Db,
    account_id: i64,
    calendar_id: i64,
    graph_cal_id: &str,
    now: i64,
    mut fetch: F,
) -> Result<(bool, Vec<NewEventInfo>)>
where
    F: FnMut(String) -> Fut,
    Fut: std::future::Future<Output = Result<Option<graph::DeltaPage>>>,
{
    let (marker, token) = db
        .read(move |conn| repo::caldav::sync_state(conn, calendar_id))
        .await?;
    // ctag is unused by Graph; pair the anchor with its opaque delta link. Old
    // databases with only a delta link must establish a new, dated window.
    let old_anchor = marker
        .as_deref()
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|anchor| *anchor <= now && *anchor > now - RENEW_MS);
    let stored = old_anchor.zip(token);
    let mut anchor = stored.as_ref().map_or(now, |(t, _)| *t);
    let fresh_url = || {
        graph::delta_url(
            graph_cal_id,
            now - WINDOW_PAST_MS,
            now + WINDOW_FUTURE_MS + RENEW_MS,
        )
    };
    let mut incremental = stored.is_some();
    let mut url = match stored {
        Some((_, link)) => link,
        None => fresh_url()?,
    };
    let mut visited = std::collections::HashSet::new();
    let mut events = Vec::new();
    let checkpoint = loop {
        if !visited.insert(url.clone()) {
            return Err(CoreError::CalDav(
                "Graph repeated a calendar continuation link".into(),
            ));
        }
        let Some(page) = fetch(url).await? else {
            if !incremental {
                return Err(CoreError::CalDav(
                    "Graph rejected a fresh calendar window".into(),
                ));
            }
            incremental = false;
            anchor = now;
            events.clear();
            visited.clear();
            url = fresh_url()?;
            continue;
        };
        events.extend(page.events);
        match (page.next_link, page.delta_link) {
            (Some(next), None) => url = next,
            (None, Some(final_link)) => break final_link,
            _ => {
                return Err(CoreError::CalDav(
                    "incomplete Graph calendar response".into(),
                ));
            }
        }
    };
    db.write(move |conn| {
        let tx = conn.transaction()?;
        let start = anchor - WINDOW_PAST_MS;
        let end = anchor + WINDOW_FUTURE_MS + RENEW_MS;
        // A full window may reconcile only its own interval. Retain historic
        // rows outside it and never infer deletions from a partial page.
        let mut previous = std::collections::HashSet::new();
        if !incremental {
            let mut q = tx.prepare(
                "SELECT caldav_href FROM calendar_events
                WHERE calendar_id = ?1 AND caldav_href IS NOT NULL AND deleted = 0 AND dirty = 0
                  AND starts_at < ?2 AND COALESCE(ends_at, starts_at) >= ?3",
            )?;
            for href in q.query_map((calendar_id, end, start), |r| r.get::<_, String>(0))? {
                previous.insert(href?);
            }
        }
        let mut changed = !events.is_empty();
        let mut fresh = std::collections::BTreeMap::new();
        for ev in events {
            previous.remove(&ev.id);
            if ev.removed {
                // Graph can mention out-of-window changes as removals, too.
                let mut q = tx.prepare(
                    "SELECT caldav_href FROM calendar_events
                    WHERE calendar_id = ?1 AND (caldav_href = ?2 OR series_master_id = ?2)
                      AND starts_at < ?3 AND COALESCE(ends_at, starts_at) >= ?4",
                )?;
                let hrefs = q
                    .query_map((calendar_id, &ev.id, end, start), |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                for href in hrefs {
                    fresh.remove(&href);
                    repo::calendar::delete_by_href(&tx, calendar_id, &href)?;
                }
            } else if ev.event_type.as_deref() != Some("seriesMaster") {
                let ics = ics_event(&ev);
                let inserted = repo::calendar::upsert_remote(
                    &tx,
                    account_id,
                    calendar_id,
                    &ev.id,
                    ev.etag.as_deref().unwrap_or(""),
                    "",
                    &ics,
                )?;
                repo::calendar::set_remote_teams(&tx, calendar_id, &ev.id, ev.teams)?;
                if let Some(master) = &ev.series_master_id {
                    repo::calendar::set_series_master(&tx, calendar_id, &ev.id, master)?;
                }
                if incremental && (inserted || fresh.contains_key(&ev.id)) {
                    fresh.insert(
                        ev.id,
                        NewEventInfo {
                            summary: ics.summary,
                            starts_at: ics.starts_at_ms,
                            all_day: ics.all_day,
                        },
                    );
                }
            }
        }
        for href in previous {
            repo::calendar::delete_by_href(&tx, calendar_id, &href)?;
            changed = true;
        }
        repo::caldav::set_sync_state(
            &tx,
            calendar_id,
            Some(&anchor.to_string()),
            Some(&checkpoint),
            now,
        )?;
        tx.commit()?;
        Ok((changed, fresh.into_values().collect()))
    })
    .await
}

/// Map a Graph delta event onto the shared calendar row shape. Occurrences
/// and exceptions of a series all share one iCalUId, so their local uid is
/// the (unique) Graph id instead - only single instances keep the iCalUId,
/// which lets the row adopt an earlier mail-invite copy of the same event.
fn ics_event(ev: &graph::DeltaEvent) -> IcsEvent {
    let uid = match ev.event_type.as_deref() {
        Some("singleInstance") | None => ev.ical_uid.clone().unwrap_or_else(|| ev.id.clone()),
        _ => ev.id.clone(),
    };
    IcsEvent {
        uid,
        method: None,
        summary: ev.subject.clone(),
        location: ev.location.clone(),
        organizer: ev.organizer_email.clone(),
        description: ev.description.clone(),
        attendees: ev
            .attendees
            .iter()
            .map(|(email, name, partstat)| IcsAttendee {
                email: email.clone(),
                name: name.clone(),
                partstat: partstat.clone(),
            })
            .collect(),
        join_url: ev.join_url.clone(),
        sequence: 0,
        rrule: None,
        tzid: None,
        recurrence_id_ms: None,
        starts_at_ms: ev.start_ms,
        ends_at_ms: ev.end_ms,
        all_day: ev.all_day,
        status: Some(
            if ev.cancelled {
                "CANCELLED"
            } else {
                "CONFIRMED"
            }
            .to_string(),
        ),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testutil;
    use serde_json::{Value, json};

    const DAY: i64 = 86_400_000;
    const NOW: i64 = 1_785_542_400_000;
    const LINK: &str = "https://graph.microsoft.com/v1.0/me/calendarView/delta?token=old";
    const NEXT: &str = "https://graph.microsoft.com/v1.0/me/calendarView/delta?page=next";
    const FRESH: &str = "https://graph.microsoft.com/v1.0/me/calendarView/delta?token=new";

    fn event(id: &str, when: i64) -> Value {
        let timestamp = |ms| {
            chrono::DateTime::from_timestamp_millis(ms)
                .unwrap()
                .format("%Y-%m-%dT%H:%M:%S")
                .to_string()
        };
        json!({"id": id, "subject": "Standup", "bodyPreview": "Meeting notes",
            "body": {"contentType":"html","content":"<p>Meeting notes with <b>all</b> the details.</p>"},
            "attendees": [], "type":"singleInstance", "hasAttachments":true,
            "location": {"displayName":"Building A","address":{"street":"Example street"}},
            "isOnlineMeeting":true, "onlineMeeting":{"joinUrl":"https://meeting.example.test/join"},
            "start":{"dateTime":timestamp(when),"timeZone":"UTC"},
            "end":{"dateTime":timestamp(when + 3_600_000),"timeZone":"UTC"}})
    }

    async fn fixture() -> (tempfile::TempDir, Db, i64) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("calendar.db")).unwrap();
        let id = db
            .write(|c| {
                testutil::seed_account(c);
                repo::caldav::upsert_calendar(c, 1, "calendar-id", None, None, false)
            })
            .await
            .unwrap();
        (dir, db, id)
    }

    async fn pages(
        db: &Db,
        id: i64,
        now: i64,
        steps: Vec<(String, Option<Value>)>,
    ) -> Result<(bool, Vec<NewEventInfo>)> {
        let mut steps = steps.into_iter();
        let result = sync_window(db, 1, id, "calendar-id", now, |url| {
            let (wanted, response) = steps.next().expect("unexpected provider request");
            assert_eq!(url, wanted);
            std::future::ready(response.map(|v| graph::parse_delta_page(&v)).transpose())
        })
        .await;
        assert!(steps.next().is_none(), "missing provider request");
        result
    }

    fn fresh_url(now: i64) -> String {
        graph::delta_url(
            "calendar-id",
            now - WINDOW_PAST_MS,
            now + WINDOW_FUTURE_MS + RENEW_MS,
        )
        .unwrap()
    }

    #[tokio::test]
    async fn incomplete_pages_leave_previous_meetings_and_checkpoint_intact() {
        let (_dir, db, id) = fixture().await;
        pages(
            &db,
            id,
            NOW,
            vec![(
                fresh_url(NOW),
                Some(json!({"value":[event("keep",NOW)],"@odata.deltaLink":LINK})),
            )],
        )
        .await
        .unwrap();
        for bad in [
            json!({"@odata.deltaLink":FRESH}),
            json!({"value":[{"id":"missing-details"}],"@odata.deltaLink":FRESH}),
            json!({"value":[]}),
        ] {
            let first = json!({"value":[{"id":"keep","@removed":{"reason":"deleted"}}],"@odata.nextLink":NEXT});
            assert!(
                pages(
                    &db,
                    id,
                    NOW + DAY,
                    vec![(LINK.into(), Some(first)), (NEXT.into(), Some(bad))]
                )
                .await
                .is_err()
            );
            db.read(move |c| {
                assert_eq!(
                    repo::caldav::sync_state(c, id)?,
                    (Some(NOW.to_string()), Some(LINK.into()))
                );
                assert_eq!(repo::calendar::hrefs_for_calendar(c, id)?.len(), 1);
                Ok(())
            })
            .await
            .unwrap();
        }
    }

    #[tokio::test]
    async fn renews_live_window_and_keeps_history_outside_it() {
        let (_dir, db, id) = fixture().await;
        pages(&db,id,NOW,vec![(fresh_url(NOW),Some(json!({"value":[event("historic",NOW - 89*DAY),event("missing",NOW)],"@odata.deltaLink":LINK})))]).await.unwrap();
        pages(
            &db,
            id,
            NOW + DAY,
            vec![(
                LINK.into(),
                Some(json!({"value":[],"@odata.deltaLink":LINK})),
            )],
        )
        .await
        .unwrap();
        let now = NOW + RENEW_MS;
        let latest = event("future", now + WINDOW_FUTURE_MS - DAY);
        let (changed, notified) = pages(
            &db,
            id,
            now,
            vec![(
                fresh_url(now),
                Some(json!({"value":[latest],"@odata.deltaLink":FRESH})),
            )],
        )
        .await
        .unwrap();
        assert!(changed && notified.is_empty());
        db.read(move |c| {
            let mut hrefs: Vec<_> = repo::calendar::hrefs_for_calendar(c, id)?
                .into_iter()
                .map(|(_, h, _)| h)
                .collect();
            hrefs.sort();
            assert_eq!(hrefs, ["future", "historic"]);
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn expired_token_discards_uncommitted_pages_before_resnapshot() {
        let (_dir, db, id) = fixture().await;
        pages(
            &db,
            id,
            NOW,
            vec![(
                fresh_url(NOW),
                Some(json!({"value":[],"@odata.deltaLink":LINK})),
            )],
        )
        .await
        .unwrap();
        let now = NOW + DAY;
        pages(
            &db,
            id,
            now,
            vec![
                (
                    LINK.into(),
                    Some(json!({"value":[event("partial",now)],"@odata.nextLink":NEXT})),
                ),
                (NEXT.into(), None),
                (
                    fresh_url(now),
                    Some(json!({"value":[event("final",now)],"@odata.deltaLink":FRESH})),
                ),
            ],
        )
        .await
        .unwrap();
        db.read(move |c| {
            let hrefs = repo::calendar::hrefs_for_calendar(c, id)?;
            assert_eq!(hrefs.len(), 1);
            assert_eq!(hrefs[0].1, "final");
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn title_only_edit_omits_notes_dates_location_and_attendees_for_full_and_legacy_rows() {
        let (_dir, db, id) = fixture().await;
        pages(
            &db,
            id,
            NOW,
            vec![(
                fresh_url(NOW),
                Some(json!({"value":[event("meeting",NOW)],"@odata.deltaLink":LINK})),
            )],
        )
        .await
        .unwrap();
        db.write(move |conn| {
            conn.execute(
                "INSERT INTO caldav_config(account_id,kind,base_url) VALUES(1,'microsoft','')",
                [],
            )?;
            let event_id = repo::calendar::hrefs_for_calendar(conn, id)?[0].0;
            let loaded = repo::calendar::get(conn, event_id)?.unwrap();
            assert!(loaded.description.unwrap().contains("all the details."));
            let provider_page = json!({"value": [event("meeting", NOW)], "@odata.deltaLink": LINK});
            let remote = graph::parse_delta_page(&provider_page)?.events.remove(0);
            for notes in ["Meeting notes", "Meeting notes with all the details."] {
                conn.execute(
                    "UPDATE calendar_events SET summary = 'Standup', description = ?1, dirty = 0,
                     ical_raw = '' WHERE id = ?2",
                    (notes, event_id),
                )?;
                let update = crate::models::UpdateEventArgs {
                    online_meeting: None,
                    expected: None,
                    event_id,
                    summary: "Updated title".into(),
                    description: Some(notes.into()),
                    location: Some("Building A".into()),
                    join_url: Some("https://meeting.example.test/join".into()),
                    starts_at: NOW,
                    ends_at: NOW + 3_600_000,
                    all_day: false,
                    attendees: vec![],
                    notify: false,
                };
                repo::calendar::update_local_fields(conn, &update, &[])?;
                let sent = repo::calendar::sync_row_for(conn, event_id)?.unwrap();
                let base: Value = serde_json::from_str(sent.ical_raw.as_deref().unwrap())?;
                let edited = edit_projection(&sent.event)?;
                let expected = json!({"subject": "Updated title"});
                assert_eq!(changed_fields(&base, &edited), expected);
                assert_eq!(
                    changed_fields(&legacy_base(&sent, &remote)?, &edited),
                    expected
                );
            }
            Ok(())
        })
        .await
        .unwrap();
    }
}
