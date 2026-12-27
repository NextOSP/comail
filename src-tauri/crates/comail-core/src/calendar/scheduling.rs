//! Guest scheduling policy for calendar-backed organizer edits and deletions.
use super::{fold, split_prop, unfold};
use crate::Core;
use crate::caldav;
use crate::db::repo;
use crate::db::repo::calendar::SyncRow;
use crate::error::{CoreError, Result};
use crate::models::{CalendarEvent, SaveDraftArgs};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

fn in_provider(reason: &str) -> CoreError {
    CoreError::CalDav(format!(
        "{reason}. Open the meeting in your calendar provider to finish the change."
    ))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Agent {
    Default,
    Client,
    None,
}

fn guest_agents(raw: &str) -> BTreeSet<Agent> {
    let mut agents = BTreeSet::new();
    let mut stack: Vec<String> = Vec::new();
    for line in unfold(raw) {
        if let Some((key, params, value)) = split_prop(&line) {
            match key.as_str() {
                "BEGIN" => stack.push(value.to_ascii_uppercase()),
                "END" => {
                    stack.pop();
                }
                "ATTENDEE" if stack.len() == 2 && stack[1] == "VEVENT" => {
                    let param = params
                        .iter()
                        .find(|(p, _)| p == "SCHEDULE-AGENT")
                        .map(|(_, v)| v.to_ascii_uppercase());
                    agents.insert(match param.as_deref() {
                        None | Some("SERVER") => Agent::Default,
                        Some("CLIENT") => Agent::Client,
                        _ => Agent::None,
                    });
                }
                _ => {}
            }
        }
    }
    agents
}

#[derive(Clone, Copy)]
pub(crate) enum ClientNotices {
    None,
    Local,
    CalDav(i64),
}

impl ClientNotices {
    pub(crate) fn sends(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// Decide who will notify guests before the edit can change their meeting.
pub(crate) async fn client_notifies(
    core: &Core,
    account_id: i64,
    chosen: Option<i64>,
    original: Option<&str>,
    notify: bool,
    adding_guests: bool,
) -> Result<ClientNotices> {
    let Some((cfg, collection, cached)) = core
        .db
        .read(move |conn| {
            let Some(cfg) = repo::caldav::get_config(conn, account_id)? else {
                if chosen.is_some() {
                    return Err(in_provider(
                        "Reconnect the calendar before changing a meeting with guests",
                    ));
                }
                return Ok(None);
            };
            let collection = match chosen {
                Some(id) => repo::caldav::get_calendar(conn, id)?,
                None => repo::caldav::default_calendar(conn, account_id)?,
            }
            .ok_or_else(|| {
                in_provider("Choose a writable calendar before changing a meeting with guests")
            })?;
            let cached: Option<bool> = conn.query_row(
                "SELECT auto_schedules FROM calendars WHERE id = ?1",
                [collection.id],
                |r| r.get(0),
            )?;
            Ok(Some((cfg, collection, cached)))
        })
        .await?
    else {
        return Ok(if notify {
            ClientNotices::Local
        } else {
            ClientNotices::None
        });
    };
    let calendar_id = collection.id;
    if !cfg.enabled
        || !collection.enabled
        || collection.read_only
        || collection.account_id != account_id
    {
        return Err(in_provider(
            "The meeting's calendar is disabled or read-only",
        ));
    }
    let server_notifies = if cfg.kind == "microsoft" {
        true
    } else {
        let mut agents = original.map(guest_agents).unwrap_or_default();
        if agents.is_empty() || adding_guests {
            agents.insert(Agent::Default);
        }
        if agents.contains(&Agent::None) && notify {
            return Err(in_provider(
                "This meeting has guests whose scheduling is disabled",
            ));
        }
        let mut server = false;
        if agents.contains(&Agent::Default) {
            server = if let Some(value) = cached {
                value
            } else {
                let transport = caldav::task::transport_for(&core.db, &core.tokens, account_id)
                    .await?
                    .ok_or_else(|| in_provider("Reconnect the calendar to check guest notices"))?;
                let value = transport.auto_schedules(&collection.url).await
                    .map_err(|_| in_provider("Slim Email could not confirm who sends guest notices. Reconnect and try again"))?;
                let url = collection.url.clone();
                core.db
                    .write(move |conn| {
                        conn.execute(
                            "UPDATE calendars SET auto_schedules = ?1 WHERE id = ?2 AND url = ?3",
                            rusqlite::params![value, calendar_id, url],
                        )?;
                        Ok(())
                    })
                    .await?;
                value
            };
        }
        if server && agents.contains(&Agent::Client) {
            return Err(in_provider(
                "This meeting splits guest notices between Slim Email and the calendar server",
            ));
        }
        server
    };
    if server_notifies && !notify {
        return Err(CoreError::CalDav("This calendar automatically notifies guests. Choose to notify them before saving or deleting this meeting.".into()));
    }
    Ok(if notify && !server_notifies {
        ClientNotices::CalDav(calendar_id)
    } else {
        ClientNotices::None
    })
}

#[derive(Default)]
struct Component {
    lines: String,
    guests: BTreeSet<String>,
    organizer: Option<String>,
    uid: Option<String>,
    override_event: bool,
    start: bool,
    sequence: i64,
    zones: BTreeSet<String>,
}

fn safe_property(name: &str, params: &[(String, String)], value: &str) -> Result<String> {
    if name == "ATTACH" {
        let binary = params
            .iter()
            .any(|(k, v)| k == "VALUE" && v.eq_ignore_ascii_case("BINARY"));
        if !binary
            && !url::Url::parse(value).is_ok_and(|u| {
                matches!(u.scheme(), "https" | "http")
                    && u.username().is_empty()
                    && u.password().is_none()
            })
        {
            return Err(in_provider(
                "This invitation contains an attachment that cannot be shared by email",
            ));
        }
    }
    let mut left = name.to_owned();
    for (key, value) in params {
        if !matches!(
            key.as_str(),
            "VALUE"
                | "TZID"
                | "LANGUAGE"
                | "CN"
                | "ROLE"
                | "PARTSTAT"
                | "RSVP"
                | "CUTYPE"
                | "RANGE"
                | "FMTTYPE"
                | "ENCODING"
                | "FILENAME"
                | "FEATURE"
                | "LABEL"
        ) {
            continue;
        }
        if value.contains(['\r', '\n', '"']) {
            return Err(in_provider(
                "The calendar has an unreadable property parameter",
            ));
        }
        left.push(';');
        left.push_str(key);
        left.push('=');
        if value.contains([':', ';', ',']) {
            left.push('"');
            left.push_str(value);
            left.push('"');
        } else {
            left.push_str(value);
        }
    }
    Ok(format!("{left}:{value}"))
}

/// Copy only iTIP guest-facing properties. Provider storage metadata, nested
/// alarms and vendor parameters can contain information private to the organizer.
pub(crate) fn invitation(row: &SyncRow, organizer: &str, cancel: bool) -> Result<String> {
    let raw = caldav::push::build_put_body(row, Some(organizer)).map_err(|_| {
        in_provider("The original calendar data is incomplete or cannot be edited safely")
    })?;
    let identity = caldav::ical_edit::resource_identity(&raw)?;
    if identity
        .as_ref()
        .is_none_or(|(uid, _)| uid != &row.ical_uid)
    {
        return Err(in_provider(
            "The original calendar event could not be identified",
        ));
    }
    let guests: BTreeSet<_> = row
        .event
        .attendees
        .iter()
        .map(|a| a.email.to_ascii_lowercase())
        .collect();
    let mut stack = Vec::<String>::new();
    let mut events = Vec::new();
    let mut ev = Component::default();
    let mut zones = std::collections::BTreeMap::new();
    let (mut zone_id, mut zone) = (String::new(), String::new());
    for line in unfold(&raw) {
        if line.is_empty() {
            continue;
        }
        let (key, params, value) = split_prop(&line)
            .ok_or_else(|| in_provider("The calendar contains an unreadable line"))?;
        let name = key.as_str();
        if name == "BEGIN" {
            let kind = value.to_ascii_uppercase();
            stack.push(kind.clone());
            if stack.len() == 2 && kind == "VTIMEZONE" {
                zone_id.clear();
                zone = "BEGIN:VTIMEZONE\r\n".into();
            } else if stack.len() == 3
                && stack[1] == "VTIMEZONE"
                && matches!(kind.as_str(), "STANDARD" | "DAYLIGHT")
            {
                fold(&format!("BEGIN:{kind}"), &mut zone);
            }
            continue;
        }
        if name == "END" {
            let kind = stack
                .pop()
                .ok_or_else(|| in_provider("The calendar component is incomplete"))?;
            if stack.len() == 1 && kind == "VEVENT" {
                events.push(std::mem::take(&mut ev));
            }
            if stack.len() == 1 && kind == "VTIMEZONE" {
                zone.push_str("END:VTIMEZONE\r\n");
                if zone_id.is_empty()
                    || zones
                        .insert(zone_id.clone(), std::mem::take(&mut zone))
                        .is_some()
                {
                    return Err(in_provider(
                        "The meeting has ambiguous time zone definitions",
                    ));
                }
            } else if stack.len() == 2
                && stack[1] == "VTIMEZONE"
                && matches!(kind.as_str(), "STANDARD" | "DAYLIGHT")
            {
                fold(&format!("END:{kind}"), &mut zone);
            }
            continue;
        }
        if stack.len() >= 2 && stack[1] == "VTIMEZONE" {
            if stack.len() == 2 && name == "TZID" {
                zone_id = value.clone();
            }
            if (stack.len() == 2 && name == "TZID")
                || (stack.len() == 3
                    && matches!(stack[2].as_str(), "STANDARD" | "DAYLIGHT")
                    && matches!(
                        name,
                        "DTSTART" | "TZOFFSETFROM" | "TZOFFSETTO" | "RRULE" | "RDATE" | "TZNAME"
                    ))
            {
                fold(&safe_property(name, &params, &value)?, &mut zone);
            }
            continue;
        }
        if stack.len() != 2 || stack[1] != "VEVENT" {
            continue;
        }
        match name {
            "UID" => ev.uid = Some(value.clone()),
            "ORGANIZER" => {
                if ev
                    .organizer
                    .replace(super::calendar_address(&value).to_ascii_lowercase())
                    .is_some()
                {
                    return Err(in_provider("The meeting has more than one organizer"));
                }
            }
            "ATTENDEE" => {
                ev.guests
                    .insert(super::calendar_address(&value).to_ascii_lowercase());
            }
            "DTSTART" => ev.start = true,
            "RECURRENCE-ID" => ev.override_event = true,
            "SEQUENCE" => {
                ev.sequence = value
                    .parse()
                    .map_err(|_| in_provider("The event has an unreadable update number"))?;
                continue;
            }
            _ => (),
        }
        let allowed = matches!(
            name,
            "UID" | "ORGANIZER" | "ATTENDEE" | "SUMMARY" | "DTSTART" | "DTEND" | "DURATION"
        ) || (!cancel
            && matches!(
                name,
                "RECURRENCE-ID"
                    | "RRULE"
                    | "RDATE"
                    | "EXDATE"
                    | "DESCRIPTION"
                    | "ATTACH"
                    | "CONFERENCE"
                    | "LOCATION"
                    | "URL"
                    | "STATUS"
                    | "CLASS"
                    | "TRANSP"
                    | "GEO"
                    | "PRIORITY"
            ));
        if allowed {
            for (_, tzid) in params.iter().filter(|(k, _)| k == "TZID") {
                ev.zones.insert(tzid.clone());
            }
            fold(&safe_property(name, &params, &value)?, &mut ev.lines);
        }
    }
    // Overrides with different guest lists need per-recipient invitations.
    // Combining them into one attachment would disclose those occurrences.
    for event in &events {
        if event.uid.as_deref() != Some(&row.ical_uid)
            || !event.start
            || event.guests != guests
            || event
                .organizer
                .as_deref()
                .is_none_or(|a| !a.eq_ignore_ascii_case(organizer))
        {
            return Err(in_provider(
                "This meeting has incomplete scheduling data or different guests for individual occurrences",
            ));
        }
    }
    if events.iter().filter(|e| !e.override_event).count() != 1 {
        return Err(in_provider("The meeting's complete series is unavailable"));
    }
    let max_sequence = events
        .iter()
        .map(|ev| ev.sequence)
        .max()
        .unwrap_or(row.sequence)
        .max(row.sequence);
    if cancel {
        events.retain(|e| !e.override_event);
    }
    let mut result = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Comail//Calendar//EN\r\nMETHOD:{}\r\n",
        if cancel { "CANCEL" } else { "REQUEST" }
    );
    let referenced: BTreeSet<_> = events.iter().flat_map(|ev| ev.zones.iter()).collect();
    for id in referenced {
        if let Some(zone) = zones.get(id) {
            result.push_str(zone);
        } else {
            return Err(in_provider(
                "The meeting uses a time zone with no shareable definition",
            ));
        }
    }
    let stamp = super::fmt_utc(crate::models::now_ms());
    for ev in events {
        result.push_str("BEGIN:VEVENT\r\n");
        result.push_str(&ev.lines);
        let seq = if cancel {
            max_sequence
                .checked_add(1)
                .ok_or_else(|| in_provider("The event has no valid next update number"))?
        } else {
            ev.sequence.max(row.sequence)
        };
        fold(&format!("SEQUENCE:{seq}"), &mut result);
        fold(&format!("DTSTAMP:{stamp}"), &mut result);
        if cancel {
            result.push_str("STATUS:CANCELLED\r\n");
        }
        result.push_str("END:VEVENT\r\n");
    }
    result.push_str("END:VCALENDAR\r\n");
    Ok(result)
}

pub(crate) fn check_snapshot(
    tx: &rusqlite::Transaction<'_>,
    expected: &SyncRow,
) -> Result<SyncRow> {
    let current = repo::calendar::sync_row_for(tx, expected.event.id)?
        .ok_or(CoreError::CalendarEventChanged)?;
    if current.deleted
        || current.ical_uid != expected.ical_uid
        || current.ical_raw.as_deref().map(guest_agents)
            != expected.ical_raw.as_deref().map(guest_agents)
        || current.event.calendar_id != expected.event.calendar_id
        || crate::models::CalendarEditSnapshot::from(&current.event)
            != crate::models::CalendarEditSnapshot::from(&expected.event)
    {
        return Err(CoreError::CalendarEventChanged);
    }
    Ok(current)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoticeKind {
    Create,
    Update,
    Cancel,
    Remove,
}

pub(crate) struct QueuedNotice {
    file: tempfile::TempPath,
    threads: Vec<i64>,
    dispatch_at: i64,
}

#[derive(Serialize, Deserialize)]
struct PreparedNotice {
    draft: SaveDraftArgs,
    ics: String,
}

/// The event, calendar action and mail queue have a single commit. A file
/// that fails to stage or a queue failure rolls back all three.
pub(crate) fn queue_notice(
    tx: &rusqlite::Transaction<'_>,
    staging: &Path,
    row: &SyncRow,
    kind: NoticeKind,
) -> Result<QueuedNotice> {
    queue_prepared_notice(tx, staging, prepare_notice(tx, row, kind)?)
}

fn prepare_notice(conn: &Connection, row: &SyncRow, kind: NoticeKind) -> Result<PreparedNotice> {
    use crate::models::{Address, CreateEventArgs, now_ms};
    let cancel = kind == NoticeKind::Cancel;
    let ev = &row.event;
    let account = repo::accounts::get(conn, ev.account_id)?
        .ok_or_else(|| CoreError::NotFound("account".into()))?;
    let organizer = Address {
        name: account.display_name,
        email: account.email,
    };
    if ev
        .organizer
        .as_deref()
        .is_some_and(|o| !super::calendar_address(o).eq_ignore_ascii_case(&organizer.email))
    {
        return Err(in_provider(
            "The connected account is not the organizer of this meeting",
        ));
    }
    let guests: Vec<_> = ev
        .attendees
        .iter()
        .map(|a| Address {
            name: a.name.clone(),
            email: a.email.clone(),
        })
        .collect();
    let title = ev.summary.as_deref().unwrap_or("(no title)");
    let ics = if kind != NoticeKind::Remove
        && (row.caldav_href.is_some() || row.ical_raw.is_some() || ev.rrule.is_some())
    {
        invitation(row, &organizer.email, cancel)?
    } else {
        let spec = super::InviteSpec {
            uid: &row.ical_uid,
            sequence: row
                .sequence
                .checked_add(i64::from(cancel))
                .ok_or_else(|| in_provider("The event has no valid next update number"))?,
            summary: title,
            description: ev.description.as_deref(),
            location: ev.location.as_deref(),
            join_url: ev.join_url.as_deref(),
            organizer: &organizer,
            attendees: &guests,
            starts_at_ms: ev.starts_at,
            ends_at_ms: ev.ends_at,
            all_day: ev.all_day,
            dtstamp_ms: now_ms(),
        };
        if cancel || kind == NoticeKind::Remove {
            super::cancellation_ics(&spec, cancel)
        } else {
            super::request_ics(&spec, &ev.attendees)
        }
    };
    let (subject, body_text) = if kind == NoticeKind::Remove {
        (
            format!("Cancelled invitation: {title}"),
            format!("Your invitation to {title} has been cancelled."),
        )
    } else if cancel {
        (
            format!("Cancelled: {title}"),
            format!("{title} has been cancelled."),
        )
    } else {
        (
            if kind == NoticeKind::Create {
                format!("Invitation: {title}")
            } else {
                format!("Updated invitation: {title}")
            },
            crate::invite_body_text(&CreateEventArgs {
                account_id: ev.account_id,
                calendar_id: ev.calendar_id,
                summary: title.into(),
                description: ev.description.clone(),
                location: ev.location.clone(),
                join_url: ev.join_url.clone(),
                starts_at: ev.starts_at,
                ends_at: ev.ends_at.unwrap_or(ev.starts_at),
                all_day: ev.all_day,
                attendees: guests.clone(),
                online_meeting: None,
            }),
        )
    };
    let draft = SaveDraftArgs {
        draft_id: None,
        account_id: ev.account_id,
        to: guests,
        cc: vec![],
        bcc: vec![],
        subject,
        body_text,
        body_html: None,
        mode: "new".into(),
        in_reply_to_message_id: None,
        attachments: vec![],
        planned_send_at: None,
        planned_done: false,
    };
    Ok(PreparedNotice { draft, ics })
}

fn queue_prepared_notice(
    tx: &rusqlite::Transaction<'_>,
    staging: &Path,
    notice: PreparedNotice,
) -> Result<QueuedNotice> {
    use crate::models::{DraftAttachmentIn, now_ms};
    use std::io::Write;

    std::fs::create_dir_all(staging)?;
    let mut file = tempfile::Builder::new()
        .prefix("invite-")
        .suffix(".ics")
        .tempfile_in(staging)?;
    file.write_all(notice.ics.as_bytes())?;
    let file = file.into_temp_path();
    let attachment = DraftAttachmentIn {
        filename: "invite.ics".into(),
        file_path: file.to_string_lossy().into_owned(),
    };
    let (draft_id, threads, _) = crate::persist_draft(tx, notice.draft, &[attachment])?;
    let dispatch_at = now_ms() + repo::settings::get(tx)?.undo_send_seconds * 1000;
    repo::actions::queue_send(tx, draft_id, dispatch_at)?;
    Ok(QueuedNotice {
        file,
        threads,
        dispatch_at,
    })
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HeldGuestNotices {
    uid: String,
    sequence: i64,
    calendar_id: i64,
    href: Option<String>,
    // A later edit can supersede the PUT before anybody saw its guest list.
    previous: CalendarEvent,
    notices: Vec<PreparedNotice>,
}

impl HeldGuestNotices {
    fn matches_target(&self, calendar_id: i64, href: Option<&str>) -> bool {
        self.calendar_id == calendar_id
            && self
                .href
                .as_deref()
                .is_none_or(|original| Some(original) == href)
    }
}

fn held_guest_notices(conn: &Connection, row: &SyncRow) -> Result<Option<(i64, HeldGuestNotices)>> {
    let held: Option<(i64, String)> = conn
        .query_row(
            "SELECT id, json_extract(payload, '$.guestNotices') FROM pending_actions
             WHERE account_id = ?1 AND kind = 'cal_put'
               AND CASE WHEN json_valid(payload) THEN json_extract(payload, '$.eventId') = ?2
                 AND json_extract(payload, '$.guestNotices.uid') = ?3
                 AND json_extract(payload, '$.guestNotices.sequence') = ?4 ELSE 0 END",
            params![
                row.event.account_id,
                row.event.id,
                row.ical_uid,
                row.sequence
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    held.map(|(id, json)| Ok((id, serde_json::from_str(&json)?)))
        .transpose()
}

pub(crate) fn has_held_guest_notices(conn: &Connection, row: &SyncRow) -> Result<bool> {
    Ok(held_guest_notices(conn, row)?.is_some())
}

pub(crate) fn holds_guest_notices_for_put(
    conn: &Connection,
    row: &SyncRow,
    calendar_id: i64,
    href: &str,
) -> Result<bool> {
    Ok(held_guest_notices(conn, row)?
        .is_some_and(|(_, held)| held.matches_target(calendar_id, Some(href))))
}

pub(crate) fn delete_notices(
    tx: &rusqlite::Transaction<'_>,
    staging: &Path,
    mut row: SyncRow,
    delivery: ClientNotices,
) -> Result<Vec<QueuedNotice>> {
    let account_id = row.event.account_id;
    let event_id = row.event.id;
    let mut notices = Vec::new();
    if delivery.sends() {
        // Keep accepted revisions ahead of a newer cancellation in the mail queue.
        notices = release_accepted_guest_notices(tx, staging, account_id, event_id)?;
        if let Some((_, held)) = held_guest_notices(tx, &row)? {
            row.event = held.previous;
        }
        if !row.event.attendees.is_empty() {
            notices.push(queue_notice(tx, staging, &row, NoticeKind::Cancel)?);
        }
    }
    repo::actions::discard_held_guest_notices(tx, account_id, Some(event_id))?;
    Ok(notices)
}

/// Removed guests receive their own cancellation for the last meeting they
/// saw. Retained/new guests receive the updated details and never that CANCEL.
pub(crate) fn update_notices(
    tx: &rusqlite::Transaction<'_>,
    staging: &Path,
    mut previous: SyncRow,
    saved: &SyncRow,
    delivery: ClientNotices,
) -> Result<Vec<QueuedNotice>> {
    let account_id = saved.event.account_id;
    let event_id = saved.event.id;
    let held = if matches!(delivery, ClientNotices::CalDav(_)) {
        held_guest_notices(tx, &previous)?
    } else {
        None
    };
    repo::actions::discard_held_guest_notices(tx, account_id, Some(event_id))?;
    let action_id = queue_put(tx, event_id, account_id)?;
    if !delivery.sends() {
        return Ok(Vec::new());
    }

    let baseline = match (delivery, held) {
        (ClientNotices::CalDav(calendar_id), Some((_, held))) => {
            let matches_target = held.matches_target(calendar_id, saved.caldav_href.as_deref());
            let mut baseline = held.previous;
            if !matches_target {
                baseline.attendees.clear();
            }
            baseline
        }
        _ => previous.event.clone(),
    };
    let mut queued = release_accepted_guest_notices(tx, staging, account_id, event_id)?;
    let mut notices = Vec::new();
    previous.event = baseline.clone();
    previous.event.attendees.retain(|old| {
        !saved
            .event
            .attendees
            .iter()
            .any(|a| a.email.eq_ignore_ascii_case(&old.email))
    });
    let removes_guests = !previous.event.attendees.is_empty();
    if removes_guests {
        if previous.caldav_href.is_some()
            || previous.ical_raw.is_some()
            || previous.event.rrule.is_some()
        {
            let raw = previous.ical_raw.as_deref().ok_or_else(|| {
                in_provider("The original calendar data is missing for this guest removal")
                    .localized("calendar_remove_guest_original_missing")
            })?;
            let single_master = caldav::ical_edit::resource_identity(raw)
                .ok()
                .flatten()
                .is_some_and(|(uid, count)| uid == previous.ical_uid && count == 1)
                && !unfold(raw)
                    .iter()
                    .any(|line| split_prop(line).is_some_and(|(k, _, _)| k == "RECURRENCE-ID"));
            if !single_master {
                return Err(in_provider(
                    "This meeting has separate occurrences whose guest lists must be changed in the original calendar",
                ).localized("calendar_remove_guest_series"));
            }
        }
        previous.sequence = saved.sequence;
        notices.push(prepare_notice(tx, &previous, NoticeKind::Remove)?);
    }
    if !saved.event.attendees.is_empty() {
        notices.push(prepare_notice(tx, saved, NoticeKind::Update)?);
    }
    if let ClientNotices::CalDav(calendar_id) = delivery
        && removes_guests
    {
        let action_id = action_id.ok_or(CoreError::CalendarEventChanged)?;
        let held = HeldGuestNotices {
            uid: saved.ical_uid.clone(),
            sequence: saved.sequence,
            calendar_id,
            href: saved.caldav_href.clone(),
            previous: baseline,
            notices,
        };
        tx.execute(
            "UPDATE pending_actions SET payload = json_set(payload, '$.guestNotices', json(?2))
             WHERE id = ?1",
            params![action_id, serde_json::to_string(&held)?],
        )?;
        return Ok(queued);
    }
    for notice in notices {
        queued.push(queue_prepared_notice(tx, staging, notice)?);
    }
    Ok(queued)
}

pub(crate) fn queue_put(
    tx: &rusqlite::Transaction<'_>,
    id: i64,
    account_id: i64,
) -> Result<Option<i64>> {
    if repo::caldav::get_config(tx, account_id)?.is_none() {
        return Ok(None);
    }
    repo::calendar::mark_dirty(tx, id)?;
    let action_id = repo::actions::enqueue(
        tx,
        account_id,
        "cal_put",
        None,
        None,
        &serde_json::json!({"eventId":id}),
        None,
    )?;
    Ok(Some(action_id))
}

/// Persist the provider revision and release eligibility before staging mail.
pub(crate) fn acknowledge_put(
    conn: &mut Connection,
    sent: &SyncRow,
    calendar_id: i64,
    href: &str,
    etag: Option<&str>,
    ical_raw: &str,
) -> Result<bool> {
    let Some((action_id, held)) = held_guest_notices(conn, sent)? else {
        repo::calendar::clear_dirty_set_etag(conn, sent, calendar_id, href, etag, ical_raw)?;
        return Ok(false);
    };

    let synchronous: i64 = conn.pragma_query_value(None, "synchronous", |row| row.get(0))?;
    conn.pragma_update(None, "synchronous", "FULL")?;
    let result = (|| {
        let tx = conn.transaction()?;
        let accepted =
            repo::calendar::clear_dirty_set_etag(&tx, sent, calendar_id, href, etag, ical_raw)?;
        let release = accepted && held.matches_target(calendar_id, Some(href));
        if accepted {
            if release {
                tx.execute(
                    "UPDATE pending_actions SET payload = json_set(payload,
                       '$.acceptedGuestNotices', json_extract(payload, '$.guestNotices.notices'))
                     WHERE id = ?1",
                    [action_id],
                )?;
            }
            repo::actions::discard_held_guest_notices(
                &tx,
                sent.event.account_id,
                Some(sent.event.id),
            )?;
        }
        tx.commit()?;
        Ok(release)
    })();
    conn.pragma_update(None, "synchronous", synchronous)?;
    result
}

pub(crate) fn accepted_guest_notice_events(conn: &Connection, account_id: i64) -> Result<Vec<i64>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT json_extract(payload, '$.eventId') FROM pending_actions
         WHERE account_id = ?1 AND kind = 'cal_put'
           AND CASE WHEN json_valid(payload) THEN json_type(payload, '$.acceptedGuestNotices') = 'array' ELSE 0 END",
    )?;
    let ids = stmt.query_map([account_id], |r| r.get(0))?;
    Ok(ids.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub(crate) fn release_accepted_guest_notices(
    tx: &rusqlite::Transaction<'_>,
    staging: &Path,
    account_id: i64,
    event_id: i64,
) -> Result<Vec<QueuedNotice>> {
    let mut stmt = tx.prepare(
        "SELECT id, json_extract(payload, '$.acceptedGuestNotices') FROM pending_actions
         WHERE account_id = ?1 AND kind = 'cal_put'
           AND CASE WHEN json_valid(payload) THEN json_extract(payload, '$.eventId') = ?2
               AND json_type(payload, '$.acceptedGuestNotices') = 'array' ELSE 0 END
         ORDER BY id",
    )?;
    let batches = stmt
        .query_map(params![account_id, event_id], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut queued = Vec::new();
    for (id, json) in batches {
        for notice in serde_json::from_str::<Vec<PreparedNotice>>(&json)? {
            queued.push(queue_prepared_notice(tx, staging, notice)?);
        }
        tx.execute(
            "UPDATE pending_actions SET payload = json_remove(payload, '$.acceptedGuestNotices')
             WHERE id = ?1",
            [id],
        )?;
    }
    Ok(queued)
}

pub(crate) fn commit(
    tx: rusqlite::Transaction<'_>,
    notices: impl IntoIterator<Item = QueuedNotice>,
) -> Result<Option<(Vec<i64>, i64)>> {
    tx.commit()?;
    let mut threads = Vec::new();
    let mut wake_at: Option<i64> = None;
    for mut notice in notices {
        notice.file.disable_cleanup(true);
        threads.append(&mut notice.threads);
        wake_at = Some(wake_at.unwrap_or(0).max(notice.dispatch_at));
    }
    Ok(wake_at.map(|time| (threads, time)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        caldav::http::{DavResponse, MockTransport},
        config::Paths,
        db::testutil,
        models::{Address, UpdateEventArgs},
    };
    const RICH: &str = "BEGIN:VCALENDAR\nVERSION:2.0\nX-PRIVATE:secret-root\nBEGIN:VTIMEZONE\nTZID:America/New_York\nBEGIN:STANDARD\nDTSTART:20261101T020000\nTZOFFSETFROM:-0400\nTZOFFSETTO:-0500\nEND:STANDARD\nEND:VTIMEZONE\nBEGIN:VEVENT\nUID:sample\nSEQUENCE:4\nDTSTART;TZID=America/New_York:20261201T110000\nDTEND;TZID=America/New_York:20261201T120000\nSUMMARY:Weekly planning\nORGANIZER:mailto:me@test.dev\nATTENDEE;CN=Pat;X-PRIVATE=secret-param:mailto:guest@sample.invalid\nRRULE:FREQ=WEEKLY;COUNT=10\nEXDATE;TZID=America/New_York:20261208T110000\nATTACH;FMTTYPE=text/plain;ENCODING=BASE64;VALUE=BINARY:Y2hlY2s=\nBEGIN:VALARM\nACTION:EMAIL\nATTENDEE:mailto:private@sample.invalid\nDESCRIPTION:secret-alarm\nEND:VALARM\nEND:VEVENT\nBEGIN:VEVENT\nUID:sample\nRECURRENCE-ID;TZID=America/New_York:20261215T110000\nDTSTART;TZID=America/New_York:20261215T130000\nDTEND;TZID=America/New_York:20261215T140000\nSUMMARY:Moved session\nORGANIZER:mailto:me@test.dev\nATTENDEE:mailto:guest@sample.invalid\nEND:VEVENT\nEND:VCALENDAR";

    async fn fixture(
        raw: String,
        kind: &'static str,
        auto: bool,
    ) -> (tempfile::TempDir, Core, i64) {
        let temp = tempfile::tempdir().unwrap();
        let core = Core::start(Paths::for_tests(temp.path())).await.unwrap();
        let id=core.db.write(move |conn| {
            testutil::seed_account(conn);
            let cal=repo::caldav::upsert_calendar(conn,1,"https://dav.sample.invalid/work/",None,None,false)?;
            conn.execute("INSERT INTO caldav_config (account_id,kind,base_url) VALUES (1,?1,'https://dav.sample.invalid/')",[kind])?;
            conn.execute("UPDATE calendars SET auto_schedules=?1 WHERE id=?2",(auto,cal))?;
            let ev=crate::calendar::parse_ics(&raw).into_iter().find(|e|e.recurrence_id_ms.is_none()).unwrap();
            repo::calendar::upsert_remote(conn,1,cal,"/work/sample","\"initial\"",&raw,&ev)?;
            // A Comail-created meeting that the organizer subsequently enriched on the server.
            conn.execute("UPDATE calendar_events SET is_local=1 WHERE ical_uid='sample'",[])?;
            Ok(conn.query_row("SELECT id FROM calendar_events WHERE ical_uid='sample'",[],|r|r.get(0))?)
        }).await.unwrap();
        (temp, core, id)
    }

    async fn update(core: &Core, id: i64, notify: bool) -> Result<crate::models::CalendarEvent> {
        let ev = core
            .db
            .read(move |c| repo::calendar::get(c, id))
            .await?
            .unwrap();
        let attendees = ev
            .attendees
            .iter()
            .map(|a| Address {
                email: a.email.clone(),
                name: a.name.clone(),
            })
            .collect();
        core.update_event(edit_args(ev, attendees, notify)).await
    }

    fn edit_args(
        ev: crate::models::CalendarEvent,
        attendees: Vec<Address>,
        notify: bool,
    ) -> UpdateEventArgs {
        UpdateEventArgs {
            event_id: ev.id,
            expected: Some((&ev).into()),
            summary: "Planning renamed".into(),
            description: ev.description,
            location: ev.location,
            join_url: ev.join_url,
            starts_at: ev.starts_at,
            ends_at: ev.ends_at.unwrap(),
            all_day: ev.all_day,
            attendees,
            notify,
            online_meeting: None,
        }
    }

    async fn mail(core: &Core) -> Vec<String> {
        core.db.read(|conn|{
            let mut stmt=conn.prepare("SELECT da.file_path FROM pending_actions a JOIN draft_attachments da ON da.draft_id=a.message_id WHERE a.kind='send' ORDER BY a.id")?;
            let files=stmt.query_map([],|r|r.get::<_,String>(0))?.collect::<std::result::Result<Vec<_>,_>>()?;
            files.into_iter().map(|p|std::fs::read_to_string(p).map_err(Into::into)).collect()
        }).await.unwrap()
    }

    const TWO_GUESTS: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:sample\r\nSEQUENCE:4\r\nDTSTART:20261201T160000Z\r\nDTEND:20261201T170000Z\r\nSUMMARY:Original planning\r\nORGANIZER:mailto:me@test.dev\r\nATTENDEE:mailto:guest@sample.invalid\r\nATTENDEE:mailto:removed@sample.invalid\r\nEND:VEVENT\r\nEND:VCALENDAR";

    async fn remove_guest(core: &Core, id: i64) -> crate::models::CalendarEvent {
        let event = core
            .db
            .read(move |c| repo::calendar::get(c, id))
            .await
            .unwrap()
            .unwrap();
        core.update_event(edit_args(event, new_guests().attendees, true))
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn caldav_guest_notices_wait_for_a_successful_put() {
        let (_temp, core, id) = fixture(TWO_GUESTS.into(), "generic", false).await;
        remove_guest(&core, id).await;
        assert!(mail(&core).await.is_empty());

        let staging = core.paths.draft_attachments_dir();
        let transport = MockTransport::new(vec![
            DavResponse {
                status: 503,
                ..Default::default()
            },
            DavResponse {
                status: 204,
                etag: Some("\"saved\"".into()),
                ..Default::default()
            },
        ]);
        assert!(
            caldav::push::push_dirty(&core.db, &core.bus, &transport, 1, &staging)
                .await
                .is_err()
        );
        assert!(mail(&core).await.is_empty());
        assert!(
            caldav::push::push_dirty(&core.db, &core.bus, &transport, 1, &staging)
                .await
                .unwrap()
        );
        assert!(
            !caldav::push::push_dirty(&core.db, &core.bus, &transport, 1, &staging)
                .await
                .unwrap()
        );

        let notices = mail(&core).await;
        assert_eq!(notices.len(), 2);
        assert!(notices[0].contains("METHOD:CANCEL"));
        assert!(notices[0].contains("SUMMARY:Original planning"));
        assert!(notices[0].contains("removed@sample.invalid"));
        assert!(!notices[0].contains("mailto:guest@sample.invalid"));
        assert!(notices[1].contains("METHOD:REQUEST"));
        assert!(!notices[1].contains("removed@sample.invalid"));
    }

    async fn push(core: &Core, responses: Vec<DavResponse>) -> Result<bool> {
        let transport = MockTransport::new(responses);
        let staging = core.paths.draft_attachments_dir();
        let result = caldav::push::push_dirty(&core.db, &core.bus, &transport, 1, &staging).await;
        assert!(transport.responses.lock().unwrap().is_empty());
        result
    }

    fn saved() -> DavResponse {
        DavResponse {
            status: 204,
            etag: Some("\"saved\"".into()),
            ..Default::default()
        }
    }

    struct EditDuringPut<'a> {
        core: &'a Core,
        edit: std::sync::Mutex<Option<UpdateEventArgs>>,
    }

    #[async_trait::async_trait]
    impl caldav::Transport for EditDuringPut<'_> {
        async fn request(
            &self,
            method: &str,
            _url: &str,
            _depth: Option<&str>,
            _extra: &[(&str, &str)],
            _body: Option<String>,
        ) -> Result<DavResponse> {
            assert_eq!(method, "PUT");
            let edit = self.edit.lock().unwrap().take().unwrap();
            self.core.update_event(edit).await?;
            Ok(saved())
        }
    }

    #[tokio::test]
    async fn caldav_delete_before_put_cancels_for_the_last_notified_guests() {
        for keep_guest in [false, true] {
            let (_temp, core, id) = fixture(TWO_GUESTS.into(), "generic", false).await;
            let event = core
                .db
                .read(move |c| repo::calendar::get(c, id))
                .await
                .unwrap()
                .unwrap();
            let mut guests = Vec::new();
            if keep_guest {
                guests.extend(new_guests().attendees);
                guests.push(Address {
                    name: None,
                    email: "never-invited@sample.invalid".into(),
                });
            }
            core.update_event(edit_args(event, guests, true))
                .await
                .unwrap();
            assert!(mail(&core).await.is_empty());

            core.delete_event(id, true).await.unwrap();
            let transport = MockTransport::new(vec![saved()]);
            assert!(
                caldav::push::push_dirty(
                    &core.db,
                    &core.bus,
                    &transport,
                    1,
                    &core.paths.draft_attachments_dir(),
                )
                .await
                .unwrap()
            );
            assert_eq!(transport.seen.lock().unwrap()[0].0, "DELETE");

            let notices = mail(&core).await;
            assert_eq!(notices.len(), 1);
            for expected in [
                "METHOD:CANCEL",
                "SEQUENCE:6",
                "SUMMARY:Original planning",
                "mailto:guest@sample.invalid",
                "mailto:removed@sample.invalid",
            ] {
                assert!(notices[0].contains(expected));
            }
            assert!(!notices[0].contains("Planning renamed"));
            assert!(!notices[0].contains("never-invited@sample.invalid"));
            let subject = core
                .db
                .read(|conn| {
                    Ok(conn.query_row(
                        "SELECT m.subject FROM pending_actions a
                         JOIN messages m ON m.id = a.message_id WHERE a.kind = 'send'",
                        [],
                        |r| r.get::<_, String>(0),
                    )?)
                })
                .await
                .unwrap();
            assert_eq!(subject, "Cancelled: Original planning");
        }
    }

    #[tokio::test]
    async fn caldav_conflict_drops_guest_notices_even_when_a_later_edit_reuses_the_sequence() {
        let (_temp, core, id) = fixture(TWO_GUESTS.into(), "generic", false).await;
        remove_guest(&core, id).await;
        let server = TWO_GUESTS.replace("Original planning", "Server planning");
        assert!(
            push(
                &core,
                vec![
                    DavResponse {
                        status: 412,
                        ..Default::default()
                    },
                    DavResponse {
                        status: 200,
                        etag: Some("\"server\"".into()),
                        body: server,
                        ..Default::default()
                    },
                ]
            )
            .await
            .unwrap()
        );
        assert!(mail(&core).await.is_empty());
        let event = core
            .db
            .read(move |c| repo::calendar::get(c, id))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(event.summary.as_deref(), Some("Server planning"));
        assert_eq!(event.attendees.len(), 2);

        update(&core, id, false).await.unwrap();
        assert!(push(&core, vec![saved()]).await.unwrap());
        assert!(mail(&core).await.is_empty());
    }

    #[tokio::test]
    async fn caldav_recreating_a_missing_resource_does_not_release_old_guest_notices() {
        let (_temp, core, id) = fixture(TWO_GUESTS.into(), "generic", false).await;
        remove_guest(&core, id).await;
        assert!(
            push(
                &core,
                vec![
                    DavResponse {
                        status: 412,
                        ..Default::default()
                    },
                    DavResponse {
                        status: 404,
                        ..Default::default()
                    },
                ]
            )
            .await
            .is_err()
        );
        assert!(
            push(
                &core,
                vec![DavResponse {
                    status: 201,
                    ..saved()
                },]
            )
            .await
            .unwrap()
        );
        assert!(mail(&core).await.is_empty());
    }

    #[tokio::test]
    async fn caldav_upload_to_a_new_default_cannot_release_the_old_destinations_notices() {
        let (_temp, core, _) = fixture(TWO_GUESTS.into(), "generic", false).await;
        let mut args = new_guests();
        args.attendees.push(Address {
            name: None,
            email: "removed@sample.invalid".into(),
        });
        let created = core.create_event(args).await.unwrap();
        remove_guest(&core, created.id).await;
        core.db
            .write(|conn| {
                let id = repo::caldav::upsert_calendar(
                    conn,
                    1,
                    "https://dav.sample.invalid/other/",
                    None,
                    None,
                    false,
                )?;
                repo::caldav::set_default_calendar(conn, 1, id)
            })
            .await
            .unwrap();
        assert!(
            push(
                &core,
                vec![DavResponse {
                    status: 201,
                    ..saved()
                }]
            )
            .await
            .unwrap()
        );
        let notices = mail(&core).await;
        assert_eq!(notices.len(), 1);
        assert!(notices[0].contains("METHOD:REQUEST"));
    }

    #[tokio::test]
    async fn caldav_delete_after_default_change_cancels_for_previous_guests() {
        for auto_schedules in [false, true] {
            let (_temp, core, _) = fixture(TWO_GUESTS.into(), "generic", false).await;
            let created = core.create_event(new_guests()).await.unwrap();
            assert!(created.calendar_id.is_none());
            let id = created.id;
            core.update_event(edit_args(created, Vec::new(), true))
                .await
                .unwrap();
            core.db
                .write(move |conn| {
                    let calendar_id = repo::caldav::upsert_calendar(
                        conn,
                        1,
                        "https://dav.sample.invalid/other/",
                        None,
                        None,
                        false,
                    )?;
                    conn.execute(
                        "UPDATE calendars SET auto_schedules = ?1 WHERE id = ?2",
                        params![auto_schedules, calendar_id],
                    )?;
                    repo::caldav::set_default_calendar(conn, 1, calendar_id)
                })
                .await
                .unwrap();

            core.delete_event(id, true).await.unwrap();

            let notices = mail(&core).await;
            assert_eq!(
                notices.len(),
                2,
                "new default auto-schedules: {auto_schedules}"
            );
            assert!(notices[0].contains("METHOD:REQUEST"));
            for expected in [
                "METHOD:CANCEL",
                "SUMMARY:New guest meeting",
                "mailto:guest@sample.invalid",
            ] {
                assert!(notices[1].contains(expected));
            }
        }
    }

    #[tokio::test]
    async fn caldav_superseding_edit_cancels_only_guests_from_the_last_notified_list() {
        let (_temp, core, id) = fixture(TWO_GUESTS.into(), "generic", false).await;
        let mut guests = new_guests().attendees;
        let retained = guests[0].clone();
        let restored = Address {
            name: None,
            email: "removed@sample.invalid".into(),
        };
        guests.push(Address {
            name: None,
            email: "never-invited@sample.invalid".into(),
        });
        let original = core
            .db
            .read(move |c| repo::calendar::get(c, id))
            .await
            .unwrap()
            .unwrap();
        let revised = core
            .update_event(edit_args(original, guests, true))
            .await
            .unwrap();
        let transport = EditDuringPut {
            core: &core,
            edit: std::sync::Mutex::new(Some(edit_args(revised, vec![restored], true))),
        };
        let staging = core.paths.draft_attachments_dir();
        assert!(
            caldav::push::push_dirty(&core.db, &core.bus, &transport, 1, &staging)
                .await
                .unwrap()
        );
        assert!(mail(&core).await.is_empty());
        assert!(
            push(
                &core,
                vec![DavResponse {
                    etag: Some("\"latest\"".into()),
                    ..saved()
                }]
            )
            .await
            .unwrap()
        );

        let notices = mail(&core).await;
        assert_eq!(notices.len(), 2);
        assert!(notices[0].contains("METHOD:CANCEL"));
        assert!(notices[0].contains(&retained.email));
        assert!(!notices[0].contains("removed@sample.invalid"));
        assert!(!notices[0].contains("never-invited@sample.invalid"));
        assert!(notices[0].contains("SEQUENCE:6"));
        assert!(notices[1].contains("METHOD:REQUEST"));
        assert!(notices[1].contains("removed@sample.invalid"));
    }

    #[tokio::test]
    async fn caldav_accepted_put_retries_guest_release_without_another_put() {
        let (_temp, core, id) = fixture(TWO_GUESTS.into(), "generic", false).await;
        remove_guest(&core, id).await;
        core.db.write(|conn| {
            conn.execute_batch(
                "CREATE TRIGGER fail_second_notice BEFORE INSERT ON pending_actions
                 WHEN NEW.kind = 'send' AND EXISTS(SELECT 1 FROM pending_actions WHERE kind = 'send')
                 BEGIN SELECT RAISE(ABORT, 'mail queue unavailable'); END;"
            )?;
            Ok(())
        }).await.unwrap();
        assert!(push(&core, vec![saved()]).await.is_err());
        assert!(mail(&core).await.is_empty());
        core.db
            .read(move |conn| {
                let row = repo::calendar::sync_row_for(conn, id)?.unwrap();
                assert!(!row.dirty);
                assert_eq!(row.etag.as_deref(), Some("\"saved\""));
                let drafts: i64 =
                    conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))?;
                assert_eq!(drafts, 0);
                Ok(())
            })
            .await
            .unwrap();
        core.db
            .write(|conn| {
                conn.execute_batch("DROP TRIGGER fail_second_notice;")?;
                // The sync task can finish the PUT action while mail is still pending.
                conn.execute("UPDATE pending_actions SET state = 'done', finished_at = 1 WHERE kind = 'cal_put'", [])?;
                repo::actions::gc(conn, 2)
            })
            .await
            .unwrap();

        assert!(push(&core, vec![]).await.unwrap());
        let notices = mail(&core).await;
        assert_eq!(notices.len(), 2);
        assert!(notices[0].contains("METHOD:CANCEL"));
        assert!(notices[1].contains("METHOD:REQUEST"));
        assert!(!push(&core, vec![]).await.unwrap());
        assert_eq!(mail(&core).await, notices);
    }

    #[tokio::test]
    async fn caldav_lost_put_acknowledgement_requires_matching_readback() {
        for (sent_params, returned_params, provider_edit) in [
            ("", "", false),
            ("", "", true),
            (";X-SOURCE=calendar", ";X-SOURCE=calendar", false),
            (";X-SOURCE=calendar", ";X-SOURCE=other", false),
        ] {
            let original = TWO_GUESTS.replace(
                "SEQUENCE:4\r\n",
                &format!("SEQUENCE:4\r\nDTSTAMP{sent_params}:20261101T000000Z\r\n"),
            );
            let (_temp, core, id) = fixture(original, "generic", false).await;
            remove_guest(&core, id).await;
            core.db
                .write(|conn| {
                    conn.execute_batch(
                        "CREATE TRIGGER fail_calendar_ack BEFORE UPDATE OF etag ON calendar_events
                         BEGIN SELECT RAISE(ABORT, 'calendar acknowledgement unavailable'); END;",
                    )?;
                    Ok(())
                })
                .await
                .unwrap();

            let transport = MockTransport::new(vec![saved()]);
            assert!(
                caldav::push::push_dirty(
                    &core.db,
                    &core.bus,
                    &transport,
                    1,
                    &core.paths.draft_attachments_dir(),
                )
                .await
                .is_err()
            );
            assert!(mail(&core).await.is_empty());
            let mut body = transport.seen.lock().unwrap()[0].2.clone().unwrap();
            let stamp = body
                .lines()
                .find(|line| line.starts_with(&format!("DTSTAMP{sent_params}:")))
                .unwrap();
            body = body.replace(stamp, &format!("DTSTAMP{returned_params}:20261101T000000Z"));
            if provider_edit {
                body = body.replace("END:VEVENT", "X-PROVIDER-EDIT:other\r\nEND:VEVENT");
            }
            core.db
                .write(|conn| {
                    conn.execute_batch("DROP TRIGGER fail_calendar_ack;")?;
                    Ok(())
                })
                .await
                .unwrap();

            assert!(
                push(
                    &core,
                    vec![
                        DavResponse {
                            status: 412,
                            ..Default::default()
                        },
                        DavResponse {
                            status: 200,
                            body,
                            ..saved()
                        },
                    ],
                )
                .await
                .unwrap()
            );
            let notices = mail(&core).await;
            let expected_count = if provider_edit || sent_params != returned_params {
                0
            } else {
                2
            };
            assert_eq!(
                notices.len(),
                expected_count,
                "{sent_params:?} vs {returned_params:?}"
            );
            assert!(!push(&core, vec![]).await.unwrap());
            assert_eq!(mail(&core).await, notices);
        }
    }

    #[tokio::test]
    async fn organizer_title_change_and_cancel_queue_faithful_guest_notices() {
        let (_temp, core, id) = fixture(RICH.into(), "generic", false).await;
        update(&core, id, true).await.unwrap();
        let invitations = mail(&core).await;
        assert_eq!(invitations.len(), 1);
        let ics = &invitations[0];
        for field in [
            "METHOD:REQUEST",
            "SUMMARY:Planning renamed",
            "SEQUENCE:5",
            "RRULE:FREQ=WEEKLY;COUNT=10",
            "RECURRENCE-ID;TZID=America/New_York:20261215T110000",
            "EXDATE;TZID=America/New_York:20261208T110000",
            "DTSTART;TZID=America/New_York:20261201T110000",
            "BEGIN:VTIMEZONE",
            "Y2hlY2s=",
            "SUMMARY:Moved session",
        ] {
            assert!(ics.contains(field), "missing {field}");
        }
        for private in [
            "secret-root",
            "secret-alarm",
            "secret-param",
            "private@sample.invalid",
            "VALARM",
        ] {
            assert!(!ics.contains(private), "{private}");
        }
        assert_eq!(ics.matches("BEGIN:VEVENT").count(), 2);
        core.delete_event(id, true).await.unwrap();
        let notices = mail(&core).await;
        assert_eq!(notices.len(), 2);
        let cancel = &notices[1];
        assert!(
            cancel.contains("METHOD:CANCEL")
                && cancel.contains("UID:sample")
                && cancel.contains("SEQUENCE:6")
                && cancel.contains("STATUS:CANCELLED")
        );
        assert_eq!(cancel.matches("BEGIN:VEVENT").count(), 1);
        assert!(!cancel.contains("RECURRENCE-ID") && !cancel.contains("ATTACH"));
    }

    #[tokio::test]
    async fn private_exception_or_mixed_scheduling_leaves_event_and_queues_alone() {
        let changed = RICH.replace(
            "ATTENDEE:mailto:guest@sample.invalid\nEND:VEVENT",
            "ATTENDEE:mailto:other@sample.invalid\nEND:VEVENT",
        );
        for (raw, auto) in [
            (changed, false),
            (
                RICH.replacen(
                    "ATTENDEE;CN=Pat",
                    "ATTENDEE;SCHEDULE-AGENT=CLIENT;CN=Pat",
                    1,
                ),
                true,
            ),
        ] {
            let (_temp, core, id) = fixture(raw, "generic", auto).await;
            assert!(
                update(&core, id, true)
                    .await
                    .unwrap_err()
                    .to_string()
                    .contains("provider")
            );
            assert!(core.delete_event(id, true).await.is_err());
            core.db
                .read(move |conn| {
                    let row = repo::calendar::sync_row_for(conn, id)?.unwrap();
                    assert_eq!(row.event.summary.as_deref(), Some("Weekly planning"));
                    assert_eq!(row.sequence, 4);
                    assert!(!row.dirty && !row.deleted);
                    let n: i64 =
                        conn.query_row("SELECT COUNT(*) FROM pending_actions", [], |r| r.get(0))?;
                    assert_eq!(n, 0);
                    Ok(())
                })
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    async fn automatic_providers_queue_only_the_calendar_write_and_respect_a_silent_request() {
        for kind in ["generic", "microsoft"] {
            let (_temp, core, id) = fixture(RICH.into(), kind, true).await;
            assert!(update(&core, id, false).await.is_err());
            assert!(core.delete_event(id, false).await.is_err());
            let event = core
                .db
                .read(move |c| repo::calendar::get(c, id))
                .await
                .unwrap()
                .unwrap();
            core.update_event(edit_args(event, vec![], true))
                .await
                .unwrap();
            core.delete_event(id, true).await.unwrap();
            assert!(mail(&core).await.is_empty());
            core.db.read(|conn|{
                let n:i64=conn.query_row("SELECT COUNT(*) FROM pending_actions WHERE kind IN ('cal_put','cal_delete')",[],|r|r.get(0))?;
                assert_eq!(n,2);Ok(())
            }).await.unwrap();
        }
    }

    #[tokio::test]
    async fn failed_send_queue_rolls_back_guest_mail_and_calendar_change() {
        let (_temp, core, id) = fixture(RICH.into(), "generic", false).await;
        core.db.write(|c|{
            c.execute_batch("CREATE TRIGGER fail_calendar_mail BEFORE INSERT ON pending_actions WHEN NEW.kind='send' BEGIN SELECT RAISE(ABORT,'mail unavailable'); END;")?;
            Ok(())
        }).await.unwrap();
        assert!(update(&core, id, true).await.is_err());
        assert!(core.delete_event(id, true).await.is_err());
        core.db
            .read(move |c| {
                let row = repo::calendar::sync_row_for(c, id)?.unwrap();
                assert_eq!(row.sequence, 4);
                assert!(!row.deleted && !row.dirty);
                let n: i64 = c.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))?;
                assert_eq!(n, 0);
                let n: i64 =
                    c.query_row("SELECT COUNT(*) FROM pending_actions", [], |r| r.get(0))?;
                assert_eq!(n, 0);
                Ok(())
            })
            .await
            .unwrap();
    }
    fn new_guests() -> crate::models::CreateEventArgs {
        crate::models::CreateEventArgs {
            account_id: 1,
            calendar_id: None,
            summary: "New guest meeting".into(),
            location: None,
            description: None,
            join_url: None,
            starts_at: 1_800_000_000_000,
            ends_at: 1_800_003_600_000,
            all_day: false,
            attendees: vec![Address {
                name: None,
                email: "guest@sample.invalid".into(),
            }],
            online_meeting: None,
        }
    }

    #[tokio::test]
    async fn removing_guests_sends_only_their_cancellation_and_keeps_new_details_private() {
        let (_temp, core, _) = fixture(RICH.into(), "generic", false).await;
        core.db
            .write(|conn| repo::caldav::delete_config(conn, 1))
            .await
            .unwrap();
        let mut args = new_guests();
        let retained = args.attendees[0].clone();
        let removed = Address {
            name: None,
            email: "removed@sample.invalid".into(),
        };
        args.attendees.push(removed.clone());
        let event = core.create_event(args).await.unwrap();
        let id = event.id;
        core.db.write(move |conn| {
            conn.execute("UPDATE calendar_events SET attendees_json=json_set(attendees_json, '$[0].partstat', 'ACCEPTED') WHERE id=?1", [id])?;
            Ok(())
        }).await.unwrap();
        let updated = core
            .update_event(edit_args(event, vec![retained.clone()], true))
            .await
            .unwrap();
        core.update_event(edit_args(updated, vec![], true))
            .await
            .unwrap();

        let messages = mail(&core).await;
        assert_eq!(messages.len(), 4);
        let first_removal = &messages[1];
        let remaining_request = unfold(&messages[2]).join("\n");
        let last_removal = &messages[3];
        let uid = messages[0]
            .lines()
            .find(|line| line.starts_with("UID:"))
            .unwrap();
        for (ics, guest, other, sequence) in [
            (first_removal, &removed, &retained, 1),
            (last_removal, &retained, &removed, 2),
        ] {
            for field in [
                "METHOD:CANCEL",
                uid,
                &guest.email,
                &format!("SEQUENCE:{sequence}"),
            ] {
                assert!(ics.contains(field), "missing {field}");
            }
            assert!(!ics.contains("STATUS:CANCELLED") && !ics.contains(&other.email));
        }
        assert!(
            first_removal.contains("SUMMARY:New guest meeting")
                && !first_removal.contains("Planning renamed")
        );
        for field in [
            "METHOD:REQUEST",
            "SUMMARY:Planning renamed",
            "SEQUENCE:1",
            "PARTSTAT=ACCEPTED",
            uid,
            &retained.email,
        ] {
            assert!(remaining_request.contains(field), "missing {field}");
        }
        assert!(!remaining_request.contains(&removed.email));
        let actual = core
            .db
            .read(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT m.to_json FROM pending_actions a JOIN messages m ON m.id=a.message_id
                 WHERE a.kind='send' ORDER BY a.id",
                )?;
                let rows = stmt
                    .query_map([], |row| row.get::<_, String>(0))?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                let mut recipients = Vec::new();
                for json in rows {
                    let addresses: Vec<Address> = serde_json::from_str(&json).unwrap();
                    recipients.push(addresses.into_iter().map(|a| a.email).collect::<Vec<_>>());
                }
                Ok(recipients)
            })
            .await
            .unwrap();
        assert_eq!(
            actual,
            vec![
                vec![retained.email.clone(), removed.email.clone()],
                vec![removed.email],
                vec![retained.email.clone()],
                vec![retained.email],
            ]
        );
    }

    #[tokio::test]
    async fn new_guest_meetings_use_one_sender_on_connected_and_unconnected_microsoft_accounts() {
        for connected in [true, false] {
            let (_temp, core, _) = fixture(RICH.into(), "microsoft", true).await;
            core.db
                .write(move |conn| {
                    conn.execute("UPDATE accounts SET provider='microsoft' WHERE id=1", [])?;
                    if !connected {
                        repo::caldav::delete_config(conn, 1)?;
                    }
                    Ok(())
                })
                .await
                .unwrap();
            let ev = core.create_event(new_guests()).await.unwrap();
            assert!(ev.is_local);
            let notices = mail(&core).await;
            assert_eq!(notices.len(), usize::from(!connected));
            if let Some(ics) = notices.first() {
                assert!(
                    ics.contains("METHOD:REQUEST") && ics.contains("SUMMARY:New guest meeting")
                );
            }
            // The default provider target has not assigned a calendar_id yet.
            update(&core, ev.id, true).await.unwrap();
            core.delete_event(ev.id, true).await.unwrap();
            assert_eq!(mail(&core).await.len(), if connected { 0 } else { 3 });
        }
    }

    #[tokio::test]
    async fn only_auto_scheduling_advertised_on_the_calendar_assigns_notices_to_the_server() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        for (dav, expected) in [
            ("1, calendar-access, calendar-schedule", Some(false)),
            ("calendar-access, calendar-auto-schedule", Some(true)),
            ("1", None),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/calendar/", listener.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0; 4096];
                let n = stream.read(&mut buf).unwrap();
                assert!(
                    std::str::from_utf8(&buf[..n])
                        .unwrap()
                        .starts_with("OPTIONS /calendar/ ")
                );
                write!(stream,"HTTP/1.1 200 OK\r\nDAV: {dav}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            });
            let t = caldav::HttpTransport::new(
                caldav::DavAuth::Basic("test".into(), "test".into()),
                &url,
            )
            .unwrap();
            assert_eq!(t.auto_schedules(&url).await.ok(), expected);
            server.join().unwrap();
        }
    }
}
