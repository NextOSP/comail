//! Push local changes to the server: PUT with If-Match (edit) or
//! If-None-Match:* (create), DELETE with If-Match. Conflict policy on 412:
//! the server wins - its copy replaces the local row and the user's edit is
//! preserved as a detached local-only duplicate (nobody is emailed).

use crate::calendar::{escape, fmt_utc, fold, outside, push_prop, scheduling, stuck};
use crate::db::Db;
use crate::db::repo;
use crate::db::repo::calendar::SyncRow;
use crate::error::{CoreError, Result};
use crate::events::{CoreEvent, EventBus};
use crate::models::now_ms;

use super::{DavResponse, Transport};

/// Try independent changes even if one fails, and report the first failure so
/// the account and its queued writes keep their retry state.
pub async fn push_dirty(
    db: &Db,
    bus: &EventBus,
    t: &dyn Transport,
    account_id: i64,
    staging: &crate::files::Staging,
) -> Result<bool> {
    let (rows, notice_events) = db
        .read(move |conn| {
            Ok((
                repo::calendar::dirty_rows(conn, account_id)?,
                scheduling::accepted_guest_notice_events(conn, account_id)?,
            ))
        })
        .await?;
    let mut any = false;
    let mut first_error = None;
    for event_id in notice_events {
        match release_guest_notices(db, bus, staging, account_id, event_id).await {
            Ok(released) => any |= released,
            Err(e) => {
                tracing::warn!(
                    "caldav guest notices for event {event_id} could not be queued: {e}"
                );
                first_error.get_or_insert(e);
            }
        }
    }
    for row in rows {
        match push_row(db, bus, t, account_id, &row, staging).await {
            Ok(()) => {
                outside::answered(db, row.event.id).await?;
                stuck::push_worked(db, bus, &row).await?;
                any = true;
            }
            Err(CoreError::NeedsReauth) => return Err(CoreError::NeedsReauth),
            Err(CoreError::Offline) => return Err(CoreError::Offline),
            Err(e) => {
                tracing::warn!("caldav push of event {} failed: {e}", row.event.id);
                stuck::push_failed(db, bus, &row, &e).await?;
                first_error.get_or_insert(e);
            }
        }
    }
    if any && first_error.is_some() {
        bus.emit(CoreEvent::CalendarUpdated { account_id });
    }
    first_error.map_or(Ok(any), Err)
}

async fn push_row(
    db: &Db,
    bus: &EventBus,
    t: &dyn Transport,
    account_id: i64,
    row: &SyncRow,
    staging: &crate::files::Staging,
) -> Result<()> {
    if row.deleted {
        return push_delete(db, bus, t, row).await;
    }

    let (calendar_id, href_path) = place(db, account_id, row).await?;

    let cal_url = db
        .read(move |conn| repo::caldav::get_calendar(conn, calendar_id))
        .await?
        .ok_or_else(|| super::err("calendar collection missing"))?
        .url;
    let abs_url = super::discovery::resolve(&cal_url, &href_path)?;

    let self_email = db
        .read(move |conn| repo::accounts::get(conn, account_id))
        .await?
        .map(|a| a.email);
    let body = build_put_body(row, self_email.as_deref())?;

    let repeated = outside::before_change(db, row.event.id, row.sequence).await?;
    let (etag, accepted_body) = match conditional_put(t, &abs_url, row, &body).await? {
        PutResult::Accepted(etag) => (etag, body),
        PutResult::Conflict(server) => {
            // A prior PUT may have succeeded without a local acknowledgement.
            // A validator from this GET only proves the held edit if the full
            // resource matches what the PUT would write.
            let verified = if server.status == 200
                && super::ical_edit::matches_put(&body, &server.body, &row.ical_uid)
            {
                let sent = row.clone();
                let href = href_path.clone();
                db.read(move |conn| {
                    scheduling::holds_guest_notices_for_put(conn, &sent, calendar_id, &href)
                })
                .await?
            } else {
                false
            };
            // The earlier request arrived, and its answer didn't.
            let ours = repeated && server.status == 200;
            if !verified && ours && !same_event(&server.body, row) && row.caldav_href.is_none() {
                // Edited since. The next push changes what is there.
                adopt(db, calendar_id, &href_path, row, server).await?;
                return Err(super::err("the event was there already; its edit follows"));
            }
            if !verified && !(ours && same_event(&server.body, row)) {
                return resolve_conflict(db, bus, calendar_id, &href_path, row, server).await;
            }
            (server.etag, server.body)
        }
    };

    let sent = row.clone();
    let release = db
        .write(move |conn| {
            scheduling::acknowledge_put(
                conn,
                &sent,
                calendar_id,
                &href_path,
                etag.as_deref(),
                &accepted_body,
            )
        })
        .await?;
    if release {
        release_guest_notices(db, bus, staging, account_id, row.event.id).await?;
    }
    Ok(())
}

async fn place(db: &Db, account_id: i64, row: &SyncRow) -> Result<(i64, String)> {
    // Where does the resource live? Existing href, else a new <uid>.ics
    // resource in the event's chosen calendar (falling back to the account's
    // default when none was chosen or it has since vanished/been disabled).
    Ok(match (&row.event.calendar_id, &row.caldav_href) {
        (Some(cal), Some(href)) => (*cal, href.clone()),
        (chosen, _) => {
            let mut target = None;
            if let Some(cal_id) = *chosen {
                target = db
                    .read(move |conn| repo::caldav::get_calendar(conn, cal_id))
                    .await?
                    .filter(|c| c.enabled && !c.read_only);
            }
            let target = match target {
                Some(c) => c,
                None => db
                    .read(move |conn| repo::caldav::default_calendar(conn, account_id))
                    .await?
                    .ok_or_else(|| super::err("no calendar collection to write to"))?,
            };
            let path = match url::Url::parse(&target.url) {
                Ok(u) => format!("{}{}.ics", u.path(), sanitize_uid(&row.ical_uid)),
                Err(_) => format!("{}{}.ics", target.url, sanitize_uid(&row.ical_uid)),
            };
            (target.id, path)
        }
    })
}

async fn release_guest_notices(
    db: &Db,
    bus: &EventBus,
    staging: &crate::files::Staging,
    account_id: i64,
    event_id: i64,
) -> Result<bool> {
    let staging = staging.clone();
    let notices = db
        .write(move |conn| {
            let tx = conn.transaction()?;
            let queued =
                scheduling::release_accepted_guest_notices(&tx, &staging, account_id, event_id)?;
            scheduling::commit(tx, queued)
        })
        .await?;
    if let Some((thread_ids, _)) = notices {
        bus.emit(CoreEvent::MailUpdated { thread_ids });
        return Ok(true);
    }
    Ok(false)
}

enum PutResult {
    Accepted(Option<String>),
    Conflict(DavResponse),
}

async fn conditional_put(
    t: &dyn Transport,
    url: &str,
    row: &SyncRow,
    body: &str,
) -> Result<PutResult> {
    let existing_tag;
    let precondition = if row.caldav_href.is_some() {
        match write_etag(t, url, row).await? {
            WriteVersion::Unchanged(etag) => existing_tag = etag,
            WriteVersion::Changed(server) => return Ok(PutResult::Conflict(server)),
        }
        ("If-Match", existing_tag.as_str())
    } else {
        ("If-None-Match", "*")
    };
    let headers = [
        precondition,
        ("Content-Type", "text/calendar; charset=utf-8"),
    ];
    let resp = t
        .request("PUT", url, None, &headers, Some(body.to_owned()))
        .await?;
    match resp.status {
        // Only the PUT response can directly associate a validator with the
        // bytes it accepted. A GET needs a separate content check.
        200 | 201 | 204 => Ok(PutResult::Accepted(resp.etag)),
        409 | 412 => Ok(PutResult::Conflict(
            t.request("GET", url, None, &[], None).await?,
        )),
        status => Err(super::err(format!("PUT {url}: HTTP {status}"))),
    }
}

enum WriteVersion {
    Unchanged(String),
    Changed(DavResponse),
}

/// An upload without a validator can only acquire one from a GET of the
/// same bytes. Otherwise the returned server version takes the conflict path.
async fn write_etag(t: &dyn Transport, url: &str, row: &SyncRow) -> Result<WriteVersion> {
    if let Some(tag) = row.etag.as_ref().filter(|tag| strong_etag(tag)) {
        return Ok(WriteVersion::Unchanged(tag.clone()));
    }
    let server = t.request("GET", url, None, &[], None).await?;
    if server.status == 200 && row.ical_raw.as_deref() == Some(server.body.as_str()) {
        let tag = server
            .etag
            .filter(|tag| strong_etag(tag))
            .ok_or_else(|| super::err("server did not supply an ETag for a conditional write"))?;
        return Ok(WriteVersion::Unchanged(tag));
    }
    Ok(WriteVersion::Changed(server))
}

fn strong_etag(tag: &str) -> bool {
    tag.strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .is_some_and(|value| {
            value
                .bytes()
                .all(|b| b == 0x21 || (0x23..=0x7e).contains(&b) || b >= 0x80)
        })
}

/// Whether the provider's event says what ours says, as far as guests see it.
/// Providers rewrite the rest.
fn same_event(ics: &str, row: &SyncRow) -> bool {
    let Ok(Some(there)) = super::sync::parse_resource(ics) else {
        return false;
    };
    let here = &row.event;
    let text = |s: &Option<String>| s.as_deref().unwrap_or_default().trim().to_owned();
    let mut guests: Vec<_> = there
        .attendees
        .iter()
        .map(|a| a.email.to_lowercase())
        .collect();
    let mut wanted: Vec<_> = here
        .attendees
        .iter()
        .map(|a| a.email.to_lowercase())
        .collect();
    // Some add the organizer.
    if let Some(organizer) = here.organizer.as_deref().map(str::to_lowercase) {
        guests.retain(|g| *g != organizer);
        wanted.retain(|g| *g != organizer);
    }
    guests.sort();
    wanted.sort();
    there.uid == row.ical_uid
        && text(&there.summary) == text(&here.summary)
        && text(&there.location) == text(&here.location)
        && there.starts_at_ms == here.starts_at
        && there.ends_at_ms == here.ends_at
        && guests == wanted
}

async fn adopt(
    db: &Db,
    calendar_id: i64,
    href: &str,
    row: &SyncRow,
    server: DavResponse,
) -> Result<()> {
    let (id, uid, href) = (row.event.id, row.ical_uid.clone(), href.to_owned());
    db.write(move |conn| {
        conn.execute(
            "UPDATE calendar_events SET calendar_id = ?3, caldav_href = ?4, etag = ?5,
                    ical_raw = ?6, push_asked = 0, push_safe = NULL
             WHERE id = ?1 AND ical_uid = ?2 AND caldav_href IS NULL",
            rusqlite::params![id, uid, calendar_id, href, server.etag, server.body],
        )?;
        Ok(())
    })
    .await
}

/// An event that was deleted here before the provider answered its creation.
async fn delete_unanswered(db: &Db, t: &dyn Transport, row: &SyncRow) -> Result<()> {
    let (calendar_id, href) = place(db, row.event.account_id, row).await?;
    let calendar = db
        .read(move |conn| repo::caldav::get_calendar(conn, calendar_id))
        .await?
        .ok_or_else(|| super::err("calendar collection missing"))?;
    let url = super::discovery::resolve(&calendar.url, &href)?;
    let there = t.request("GET", &url, None, &[], None).await?;
    let ours = match there.status {
        404 | 410 => return Ok(()),
        200 => super::sync::parse_resource(&there.body)?.is_some_and(|e| e.uid == row.ical_uid),
        status => return Err(super::err(format!("GET {url}: HTTP {status}"))),
    };
    let Some(etag) = there.etag.filter(|_| ours) else {
        return Err(super::err(
            "an event deleted here may still be on the server",
        ));
    };
    outside::before_change(db, row.event.id, row.sequence).await?;
    let done = t
        .request("DELETE", &url, None, &[("If-Match", &etag)], None)
        .await?;
    match done.status {
        200 | 204 | 404 | 410 => Ok(()),
        status => Err(super::err(format!("DELETE {url}: HTTP {status}"))),
    }
}

async fn push_delete(db: &Db, bus: &EventBus, t: &dyn Transport, row: &SyncRow) -> Result<()> {
    if row.caldav_href.is_none() && outside::unanswered(db, row.event.id).await? {
        delete_unanswered(db, t, row).await?;
    }
    if let (Some(calendar_id), Some(href)) = (row.event.calendar_id, &row.caldav_href) {
        let cal = db
            .read(move |conn| repo::caldav::get_calendar(conn, calendar_id))
            .await?
            .ok_or_else(|| super::err("calendar collection missing"))?;
        let url = super::discovery::resolve(&cal.url, href)?;
        let conflict = match write_etag(t, &url, row).await? {
            WriteVersion::Unchanged(etag) => {
                outside::before_change(db, row.event.id, row.sequence).await?;
                let resp = t
                    .request("DELETE", &url, None, &[("If-Match", &etag)], None)
                    .await?;
                match resp.status {
                    200 | 204 | 404 => None,
                    412 => Some(t.request("GET", &url, None, &[], None).await?),
                    s => return Err(super::err(format!("DELETE {url}: HTTP {s}"))),
                }
            }
            WriteVersion::Changed(server) => Some(server),
        };
        if let Some(server) = conflict.filter(|r| r.status != 404) {
            install_server_copy(db, calendar_id, href, row, server).await?;
            bus.emit(CoreEvent::CalendarUpdated {
                account_id: row.event.account_id,
            });
            return Err(super::err(
                "The event changed on the server and was kept. Review it before deleting it again.",
            ));
        }
    }
    let sent = row.clone();
    db.write(move |conn| repo::calendar::finish_delete(conn, &sent))
        .await
}

async fn resolve_conflict(
    db: &Db,
    bus: &EventBus,
    calendar_id: i64,
    href_path: &str,
    row: &SyncRow,
    server: DavResponse,
) -> Result<()> {
    if server.status == 404 {
        // Never attach a vanished remote identity to a retry.
        let sent = row.clone();
        db.write(move |conn| {
            let tx = conn.transaction()?;
            let detached = tx.execute(
                "UPDATE calendar_events SET caldav_href = NULL, etag = NULL
                 WHERE id = ?1 AND ical_uid = ?2 AND calendar_id IS ?3 AND caldav_href IS ?4
                   AND etag IS ?5 AND dirty = 1",
                rusqlite::params![
                    sent.event.id,
                    sent.ical_uid,
                    sent.event.calendar_id,
                    sent.caldav_href,
                    sent.etag
                ],
            )?;
            if detached != 0 {
                repo::actions::discard_held_guest_notices(
                    &tx,
                    sent.event.account_id,
                    Some(sent.event.id),
                )?;
            }
            tx.commit()?;
            Ok(())
        })
        .await?;
        return Err(super::err(
            "calendar resource disappeared; its local edit is awaiting upload",
        ));
    }
    install_server_copy(db, calendar_id, href_path, row, server).await?;
    bus.emit(CoreEvent::CalendarConflict {
        event_id: row.event.id,
        summary: row.event.summary.clone(),
    });
    Ok(())
}

async fn install_server_copy(
    db: &Db,
    calendar_id: i64,
    href_path: &str,
    row: &SyncRow,
    server: DavResponse,
) -> Result<()> {
    if server.status != 200 {
        return Err(super::err(format!(
            "reading conflicting event: HTTP {}",
            server.status
        )));
    }
    let ics = server.body;
    let master = super::sync::parse_resource(&ics)?
        .filter(|ev| ev.uid == row.ical_uid)
        .ok_or_else(|| super::err("conflicting calendar resource has no matching event"))?;
    let sent = row.clone();
    let href = href_path.to_owned();
    db.write(move |conn| {
        let tx = conn.transaction()?;
        // Only the local version that conflicted may be replaced. A newer
        // edit or delete will resolve against the server on its own attempt.
        let matched = tx.execute(
            "UPDATE calendar_events SET dirty = 0, deleted = 0
             WHERE id = ?1 AND ical_uid = ?2 AND sequence = ?3 AND rsvp_status IS ?4
               AND deleted = ?5 AND (dirty = 1 OR deleted = 1)
               AND calendar_id IS ?6 AND caldav_href IS ?7 AND etag IS ?8",
            rusqlite::params![
                sent.event.id,
                sent.ical_uid,
                sent.sequence,
                sent.event.rsvp_status,
                sent.deleted,
                sent.event.calendar_id,
                sent.caldav_href,
                sent.etag
            ],
        )?;
        if matched == 0 {
            return Err(super::err(
                "the event changed while resolving a calendar conflict",
            ));
        }
        repo::actions::discard_held_guest_notices(&tx, sent.event.account_id, Some(sent.event.id))?;
        if !sent.deleted {
            save_conflict_copy(&tx, &sent)?;
        }
        repo::calendar::upsert_remote(
            &tx,
            sent.event.account_id,
            calendar_id,
            &href,
            server.etag.as_deref().unwrap_or_default(),
            &ics,
            &master,
        )?;
        tx.commit()?;
        Ok(())
    })
    .await
}

pub(crate) fn save_conflict_copy(conn: &rusqlite::Connection, sent: &SyncRow) -> Result<()> {
    let mut copy = sent.clone();
    let conflict_uid = format!("{}-conflict-{}", sent.ical_uid, crate::mime::rand_token());
    let summary = format!(
        "{} (conflict copy)",
        sent.event.summary.as_deref().unwrap_or_default()
    );
    copy.event.summary = Some(summary.clone());
    let self_email = repo::accounts::get(conn, copy.event.account_id)?.map(|a| a.email);
    let body = build_put_body(&copy, self_email.as_deref())?;
    let raw = super::ical_edit::rename_uid(&body, &sent.ical_uid, &conflict_uid)?;
    let event = &sent.event;
    let copy_id = repo::calendar::insert_local(
        conn,
        event.account_id,
        None,
        &conflict_uid,
        &summary,
        event.location.as_deref(),
        event.description.as_deref(),
        event.join_url.as_deref(),
        event.organizer.as_deref().unwrap_or_default(),
        &event.attendees,
        event.starts_at,
        event.ends_at.unwrap_or(event.starts_at + 1_800_000),
        event.all_day,
    )?;
    conn.execute(
        "UPDATE calendar_events SET ical_raw = ?2, sequence = ?3, rsvp_status = ?4,
                rrule = ?5, tzid = (SELECT tzid FROM calendar_events WHERE id = ?6)
         WHERE id = ?1",
        rusqlite::params![
            copy_id,
            raw,
            sent.sequence,
            event.rsvp_status,
            event.rrule,
            sent.event.id
        ],
    )?;
    Ok(())
}

fn sanitize_uid(uid: &str) -> String {
    uid.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '@' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// New events start with a calendar shell. For existing events, the server
/// document is authoritative for everything the editor does not represent.
pub(crate) fn build_put_body(row: &SyncRow, self_email: Option<&str>) -> Result<String> {
    if let Some(raw) = row.ical_raw.as_deref() {
        return super::ical_edit::edit(raw, row, self_email);
    }
    if row.caldav_href.is_some() {
        return Err(super::err(
            "cannot edit an existing event without its original calendar data",
        ));
    }
    let ev = &row.event;
    let mut out = String::new();
    push_prop(&mut out, "BEGIN", "VCALENDAR");
    push_prop(&mut out, "PRODID", "-//Comail//Comail Calendar//EN");
    push_prop(&mut out, "VERSION", "2.0");
    push_prop(&mut out, "BEGIN", "VEVENT");
    push_prop(&mut out, "UID", &row.ical_uid);
    push_prop(&mut out, "DTSTAMP", &fmt_utc(now_ms()));
    push_prop(&mut out, "SEQUENCE", &row.sequence.to_string());
    let end = ev
        .ends_at
        .or_else(|| (!ev.all_day).then_some(ev.starts_at + 1_800_000));
    crate::calendar::push_event_dates(&mut out, ev.starts_at, end, ev.all_day);
    if let Some(s) = &ev.summary {
        push_prop(&mut out, "SUMMARY", &escape(s));
    }
    if let Some(l) = &ev.location {
        push_prop(&mut out, "LOCATION", &escape(l));
    }
    if let Some(d) = &ev.description {
        push_prop(&mut out, "DESCRIPTION", &escape(d));
    }
    if let Some(u) = &ev.join_url {
        push_prop(&mut out, "URL", u);
    }
    if let Some(st) = &ev.status {
        push_prop(&mut out, "STATUS", st);
    }
    if let Some(r) = &ev.rrule {
        push_prop(&mut out, "RRULE", r);
    }
    if let Some(o) = &ev.organizer
        && !o.is_empty()
    {
        fold(&format!("ORGANIZER:mailto:{o}"), &mut out);
    }
    for a in &ev.attendees {
        // Our own PARTSTAT reflects the local RSVP.
        let partstat = if self_email.is_some_and(|me| me.eq_ignore_ascii_case(&a.email)) {
            ev.rsvp_status.clone().or_else(|| a.partstat.clone())
        } else {
            a.partstat.clone()
        };
        let ps = partstat.unwrap_or_else(|| "NEEDS-ACTION".into());
        fold(
            &format!("ATTENDEE;PARTSTAT={ps}:mailto:{}", a.email),
            &mut out,
        );
    }
    push_prop(&mut out, "END", "VEVENT");
    push_prop(&mut out, "END", "VCALENDAR");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::caldav::http::{DavResponse, MockTransport};
    use crate::caldav::sync::tests::seed_db;
    use crate::models::UpdateEventArgs;

    async fn seed_synced_event(db: &Db) -> i64 {
        db.write(|c| {
            let ev = crate::calendar::IcsEvent {
                uid: "p1@server".into(),
                summary: Some("Server".into()),
                starts_at_ms: 1_000,
                ends_at_ms: Some(2_000),
                ..Default::default()
            };
            repo::calendar::upsert_remote(
                c,
                1,
                10,
                "/cal/me/work/p1.ics",
                "\"e0\"",
                "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:p1@server\r\nDTSTART:19700101T000001Z\r\nBEGIN:VALARM\r\nTRIGGER:-PT10M\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR",
                &ev,
            )?;
            Ok(())
        })
        .await
        .unwrap();
        db.read(|c| {
            Ok(c.query_row(
                "SELECT id FROM calendar_events WHERE ical_uid = 'p1@server'",
                [],
                |r| r.get(0),
            )?)
        })
        .await
        .unwrap()
    }

    fn edit(db_id: i64) -> UpdateEventArgs {
        UpdateEventArgs {
            online_meeting: None,
            expected: None,
            event_id: db_id,
            summary: "Edited".into(),
            description: None,
            location: None,
            join_url: None,
            starts_at: 5_000,
            ends_at: 6_000,
            all_day: false,
            attendees: vec![],
            notify: false,
        }
    }

    #[tokio::test]
    async fn a_delayed_create_keeps_the_remote_id_for_new_edits_rsvps_and_deletion() {
        let (db, _dir) = seed_db().await;
        db.write(|c| {
            let id = repo::calendar::insert_local(
                c,
                1,
                None,
                "create@local",
                "Original",
                None,
                None,
                None,
                "me@test.dev",
                &[],
                1000,
                2000,
                false,
            )?;
            repo::calendar::mark_dirty(c, id)?;
            let original = repo::calendar::dirty_rows(c, 1)?.remove(0);
            repo::calendar::update_local_fields(c, &edit(id), &[])?;
            let href = "/cal/me/work/new.ics";
            repo::calendar::clear_dirty_set_etag(c, &original, 10, href, Some("e1"), "first")?;
            let edited = repo::calendar::dirty_rows(c, 1)?.remove(0);
            assert_eq!(edited.event.summary.as_deref(), Some("Edited"));
            assert_eq!(edited.caldav_href.as_deref(), Some(href));
            assert_eq!(edited.etag.as_deref(), Some("e1"));

            repo::calendar::set_rsvp(c, id, "TENTATIVE")?;
            repo::calendar::clear_dirty_set_etag(c, &edited, 10, href, Some("e2"), "second")?;
            let rsvp = repo::calendar::dirty_rows(c, 1)?.remove(0);
            assert_eq!(rsvp.event.rsvp_status.as_deref(), Some("TENTATIVE"));
            assert_eq!(rsvp.etag.as_deref(), Some("e2"));
            repo::calendar::mark_deleted(c, id)?;
            repo::calendar::clear_dirty_set_etag(c, &rsvp, 10, href, Some("e3"), "third")?;
            let deleted = repo::calendar::dirty_rows(c, 1)?.remove(0);
            assert!(deleted.deleted);
            assert_eq!(deleted.etag.as_deref(), Some("e3"));
            repo::calendar::finish_delete(c, &deleted)?;
            assert!(repo::calendar::get(c, id)?.is_none());
            Ok(())
        })
        .await
        .unwrap();
    }

    /// Push on a server whose earlier request for the event has no answer.
    async fn push_again(db: &Db, dir: &std::path::Path, t: &MockTransport) -> Result<bool> {
        let staging = crate::files::Staging::plain(dir);
        let bus = EventBus::new();
        let guard = outside::Guard { fence: None };
        outside::guarded(Some(guard), push_dirty(db, &bus, t, 1, &staging)).await
    }

    fn answer(status: u16, body: &str) -> DavResponse {
        DavResponse {
            status,
            etag: Some("\"there\"".into()),
            body: body.into(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn an_invitation_that_arrived_without_its_answer_is_not_repeated() {
        let (db, dir) = seed_db().await;
        let id = db
            .write(|c| {
                let guest = crate::models::EventAttendee {
                    email: "guest@sample.invalid".into(),
                    name: None,
                    partstat: None,
                };
                let id = repo::calendar::insert_local(
                    c,
                    1,
                    None,
                    "op-1@comail",
                    "Planning",
                    None,
                    None,
                    None,
                    "me@test.dev",
                    &[guest],
                    1_000_000,
                    2_000_000,
                    false,
                )?;
                repo::calendar::mark_dirty(c, id)?;
                Ok(id)
            })
            .await
            .unwrap();
        // The first answer is lost.
        assert!(
            push_again(&db, dir.path(), &MockTransport::new(vec![]))
                .await
                .is_err()
        );
        // The provider kept the event in its own words.
        let there = "BEGIN:VCALENDAR\r\nPRODID:-//Provider\r\nBEGIN:VEVENT\r\nUID:op-1@comail\r\nSUMMARY:Planning\r\nDTSTART:19700101T001640Z\r\nDTEND:19700101T003320Z\r\nORGANIZER:mailto:me@test.dev\r\nATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:guest@sample.invalid\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let t = MockTransport::new(vec![answer(412, ""), answer(200, there)]);
        push_again(&db, dir.path(), &t).await.unwrap();
        let methods: Vec<_> = t.seen.lock().unwrap().iter().map(|r| r.0.clone()).collect();
        assert_eq!(methods, ["PUT", "GET"]);
        assert_eq!(t.headers_seen.lock().unwrap()[0]["If-None-Match"], "*");
        let (dirty, events) = db
            .read(move |c| {
                let events: i64 =
                    c.query_row("SELECT COUNT(*) FROM calendar_events", [], |r| r.get(0))?;
                let row = repo::calendar::sync_row_for(c, id)?.unwrap();
                assert!(row.caldav_href.is_some());
                Ok((repo::calendar::dirty_rows(c, 1)?.len(), events))
            })
            .await
            .unwrap();
        // Ours, so no conflict copy either.
        assert_eq!((dirty, events), (0, 1));

        // Deleted here while the answer to its creation is missing.
        db.write(move |c| {
            c.execute(
                "UPDATE calendar_events SET caldav_href = NULL, etag = NULL",
                [],
            )?;
            repo::calendar::mark_deleted(c, id)?;
            outside::doubt_all(c)
        })
        .await
        .unwrap();
        let t = MockTransport::new(vec![answer(200, there), answer(204, "")]);
        push_again(&db, dir.path(), &t).await.unwrap();
        assert_eq!(t.seen.lock().unwrap()[1].0, "DELETE");
        assert_eq!(t.headers_seen.lock().unwrap()[1]["If-Match"], "\"there\"");
    }

    #[tokio::test]
    async fn missing_version_requires_matching_server_bytes_and_a_strong_etag() {
        let (db, _dir) = seed_db().await;
        let id = seed_synced_event(&db).await;
        let mut row = db
            .read(move |c| repo::calendar::sync_row_for(c, id))
            .await
            .unwrap()
            .unwrap();
        let raw = row.ical_raw.clone().unwrap();
        let url = "https://dav.example.org/event.ics";
        for bad in ["*", "W/\"weak\"", "bare", "\"one\", \"two\""] {
            row.etag = Some(bad.to_owned());
            let t = MockTransport::new(vec![DavResponse {
                status: 200,
                etag: Some("\"fresh\"".into()),
                body: raw.clone(),
                ..Default::default()
            }]);
            assert!(
                matches!(write_etag(&t, url, &row).await.unwrap(), WriteVersion::Unchanged(v) if v == "\"fresh\"")
            );
            assert_eq!(t.seen.lock().unwrap()[0].0, "GET");
        }
        let no_tag = MockTransport::new(vec![DavResponse {
            status: 200,
            body: raw.clone(),
            ..Default::default()
        }]);
        assert!(write_etag(&no_tag, url, &row).await.is_err());
        let changed = MockTransport::new(vec![DavResponse {
            status: 200,
            etag: Some("\"different\"".into()),
            body: raw.replace("p1@server", "another"),
            ..Default::default()
        }]);
        assert!(matches!(
            write_etag(&changed, url, &row).await.unwrap(),
            WriteVersion::Changed(_)
        ));
    }

    #[tokio::test]
    async fn failed_or_incomplete_conflict_reads_leave_the_edit_queued() {
        let (db, _dir) = seed_db().await;
        let id = seed_synced_event(&db).await;
        db.write(move |c| repo::calendar::update_local_fields(c, &edit(id), &[]))
            .await
            .unwrap();
        for server in [
            DavResponse {
                status: 503,
                ..Default::default()
            },
            DavResponse {
                status: 200,
                body: "BEGIN:VCALENDAR".into(),
                ..Default::default()
            },
        ] {
            let t = MockTransport::new(vec![
                DavResponse {
                    status: 412,
                    ..Default::default()
                },
                server,
            ]);
            assert!(
                push_dirty(
                    &db,
                    &EventBus::new(),
                    &t,
                    1,
                    &crate::files::Staging::plain(_dir.path())
                )
                .await
                .is_err()
            );
            let dirty = db.read(|c| repo::calendar::dirty_rows(c, 1)).await.unwrap();
            assert_eq!(dirty.len(), 1);
            assert_eq!(dirty[0].event.summary.as_deref(), Some("Edited"));
        }
    }

    #[tokio::test]
    async fn put_update_sends_if_match_and_clears_dirty() {
        let (db, _dir) = seed_db().await;
        let bus = EventBus::new();
        let id = seed_synced_event(&db).await;
        db.write(move |c| repo::calendar::update_local_fields(c, &edit(id), &[]))
            .await
            .unwrap();

        let ok = DavResponse {
            effective_url: None,
            status: 204,
            etag: Some("\"e1\"".into()),
            body: String::new(),
        };
        let t = MockTransport::new(vec![ok]);
        assert!(
            push_dirty(&db, &bus, &t, 1, &crate::files::Staging::plain(_dir.path()))
                .await
                .unwrap()
        );

        {
            let seen = t.seen.lock().unwrap();
            assert_eq!(seen[0].0, "PUT");
            assert!(seen[0].1.ends_with("/cal/me/work/p1.ics"));
            let body = seen[0].2.as_ref().unwrap();
            assert!(body.contains("SUMMARY:Edited"));
            assert!(body.contains("SEQUENCE:1"));
            assert!(!body.contains("METHOD"));
            assert!(body.contains("BEGIN:VALARM"), "alarm carried over");
            let headers = t.headers_seen.lock().unwrap();
            assert_eq!(
                headers[0].get("Content-Type").map(String::as_str),
                Some("text/calendar; charset=utf-8")
            );
            assert_eq!(
                headers[0].get("If-Match").map(String::as_str),
                Some("\"e0\"")
            );
        }

        let row = db
            .read(move |c| repo::calendar::sync_row_for(c, id))
            .await
            .unwrap()
            .unwrap();
        assert!(!row.event.summary.is_none());
        assert_eq!(row.etag.as_deref(), Some("\"e1\""));
        assert!(
            db.read(|c| repo::calendar::dirty_rows(c, 1))
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn create_uses_if_none_match_on_default_calendar() {
        let (db, _dir) = seed_db().await;
        let bus = EventBus::new();
        let id = db
            .write(|c| {
                repo::calendar::insert_local(
                    c,
                    1,
                    None,
                    "new-1@comail",
                    "Fresh",
                    None,
                    None,
                    None,
                    "me@test.dev",
                    &[],
                    1_000,
                    2_000,
                    false,
                )
            })
            .await
            .unwrap();
        db.write(move |c| repo::calendar::mark_dirty(c, id))
            .await
            .unwrap();

        let ok = DavResponse {
            effective_url: None,
            status: 201,
            etag: Some("\"n1\"".into()),
            body: String::new(),
        };
        let t = MockTransport::new(vec![ok]);
        assert!(
            push_dirty(&db, &bus, &t, 1, &crate::files::Staging::plain(_dir.path()))
                .await
                .unwrap()
        );
        {
            let headers = t.headers_seen.lock().unwrap();
            assert_eq!(
                headers[0].get("If-None-Match").map(String::as_str),
                Some("*")
            );
        }
        let row = db
            .read(move |c| repo::calendar::sync_row_for(c, id))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.event.calendar_id, Some(10));
        assert!(
            row.caldav_href
                .as_deref()
                .unwrap()
                .ends_with("new-1@comail.ics")
        );
    }

    #[tokio::test]
    async fn conflict_412_keeps_both_versions() {
        let (db, _dir) = seed_db().await;
        let bus = EventBus::new();
        let id = seed_synced_event(&db).await;
        db.write(move |c| repo::calendar::update_local_fields(c, &edit(id), &[]))
            .await
            .unwrap();

        let precondition = DavResponse {
            effective_url: None,
            status: 412,
            etag: None,
            body: String::new(),
        };
        let server_copy = DavResponse {
            effective_url: None,
            status: 200,
            etag: Some("\"srv\"".into()),
            body: "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:p1@server\r\nSUMMARY:Server truth\r\nDTSTART:20260801T090000Z\r\nDTEND:20260801T100000Z\r\nEND:VEVENT\r\nEND:VCALENDAR".into(),
        };
        let t = MockTransport::new(vec![precondition, server_copy]);
        push_dirty(&db, &bus, &t, 1, &crate::files::Staging::plain(_dir.path()))
            .await
            .unwrap();

        let events = db
            .read(|c| repo::calendar::list_range(c, 0, i64::MAX / 2))
            .await
            .unwrap();
        assert_eq!(events.len(), 2, "server row + conflict copy");
        let summaries: Vec<_> = events.iter().filter_map(|e| e.summary.clone()).collect();
        assert!(summaries.iter().any(|s| s == "Server truth"));
        assert!(summaries.iter().any(|s| s.contains("(conflict copy)")));
        let copy_id = events.iter().find(|e| e.calendar_id.is_none()).unwrap().id;
        let saved = db
            .read(move |c| repo::calendar::sync_row_for(c, copy_id))
            .await
            .unwrap()
            .unwrap();
        let saved_raw = saved.ical_raw.unwrap();
        assert!(saved_raw.contains("BEGIN:VALARM"));
        assert_eq!(
            super::super::sync::parse_resource(&saved_raw)
                .unwrap()
                .map(|ev| ev.uid)
                .as_deref(),
            Some(saved.ical_uid.as_str())
        );
        assert!(
            db.read(|c| repo::calendar::dirty_rows(c, 1))
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn deleting_a_changed_server_event_restores_it_and_reports_the_conflict() {
        let (db, _dir) = seed_db().await;
        let id = seed_synced_event(&db).await;
        db.write(move |c| repo::calendar::mark_deleted(c, id))
            .await
            .unwrap();
        let server = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:p1@server\r\nDTSTART:19700101T000001Z\r\nSUMMARY:Revised\r\nEND:VEVENT\r\nEND:VCALENDAR";
        let t = MockTransport::new(vec![
            DavResponse {
                status: 412,
                ..Default::default()
            },
            DavResponse {
                status: 200,
                etag: Some("\"revised\"".into()),
                body: server.into(),
                ..Default::default()
            },
        ]);
        assert!(
            push_dirty(
                &db,
                &EventBus::new(),
                &t,
                1,
                &crate::files::Staging::plain(_dir.path())
            )
            .await
            .unwrap_err()
            .to_string()
            .contains("was kept")
        );
        let row = db
            .read(move |c| repo::calendar::sync_row_for(c, id))
            .await
            .unwrap()
            .unwrap();
        assert!(!row.deleted);
        assert_eq!(row.event.summary.as_deref(), Some("Revised"));
        assert_eq!(row.etag.as_deref(), Some("\"revised\""));
    }

    #[tokio::test]
    async fn tombstone_delete_sends_if_match() {
        let (db, _dir) = seed_db().await;
        let bus = EventBus::new();
        let id = seed_synced_event(&db).await;
        db.write(move |c| repo::calendar::mark_deleted(c, id))
            .await
            .unwrap();

        let ok = DavResponse {
            effective_url: None,
            status: 204,
            etag: None,
            body: String::new(),
        };
        let t = MockTransport::new(vec![ok]);
        push_dirty(&db, &bus, &t, 1, &crate::files::Staging::plain(_dir.path()))
            .await
            .unwrap();
        assert_eq!(t.seen.lock().unwrap()[0].0, "DELETE");
        assert!(
            db.read(move |c| repo::calendar::sync_row_for(c, id))
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn rsvp_partstat_lands_in_put_body() {
        let (db, _dir) = seed_db().await;
        let bus = EventBus::new();
        let id = db
            .write(|c| {
                let ev = crate::calendar::IcsEvent {
                    uid: "inv-1@remote".into(),
                    summary: Some("Invite".into()),
                    organizer: Some("alice@x".into()),
                    attendees: vec![crate::calendar::IcsAttendee {
                        email: "me@test.dev".into(),
                        name: None,
                        partstat: Some("NEEDS-ACTION".into()),
                    }],
                    starts_at_ms: 1_000,
                    ends_at_ms: Some(2_000),
                    ..Default::default()
                };
                repo::calendar::upsert_remote(
                    c,
                    1,
                    10,
                    "/cal/me/work/inv1.ics",
                    "\"i0\"",
                    "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:inv-1@remote\r\nDTSTART:19700101T000001Z\r\nDTEND:19700101T000002Z\r\nATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:me@test.dev\r\nEND:VEVENT\r\nEND:VCALENDAR",
                    &ev,
                )?;
                let id: i64 = c.query_row(
                    "SELECT id FROM calendar_events WHERE ical_uid = 'inv-1@remote'",
                    [],
                    |r| r.get(0),
                )?;
                repo::calendar::set_rsvp(c, id, "ACCEPTED")?;
                repo::calendar::mark_dirty(c, id)?;
                Ok(id)
            })
            .await
            .unwrap();
        let _ = id;

        let ok = DavResponse {
            effective_url: None,
            status: 204,
            etag: Some("\"i1\"".into()),
            body: String::new(),
        };
        let t = MockTransport::new(vec![ok]);
        push_dirty(&db, &bus, &t, 1, &crate::files::Staging::plain(_dir.path()))
            .await
            .unwrap();
        let seen = t.seen.lock().unwrap();
        let body = seen[0].2.as_ref().unwrap();
        assert!(
            body.contains("ATTENDEE;PARTSTAT=ACCEPTED:mailto:me@test.dev"),
            "{body}"
        );
    }
}
