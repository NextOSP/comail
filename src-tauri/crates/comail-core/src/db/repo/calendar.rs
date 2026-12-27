use crate::calendar::IcsEvent;
use crate::error::Result;
use crate::models::{CalendarEvent, EventAttendee, UpdateEventArgs};
use rusqlite::{Connection, OptionalExtension, Row, params};

fn from_row(row: &Row) -> rusqlite::Result<CalendarEvent> {
    let attendees_json: Option<String> = row.get("attendees_json")?;
    let attendees = attendees_json
        .as_deref()
        .and_then(|j| serde_json::from_str(j).ok())
        .unwrap_or_default();
    let mut event = CalendarEvent {
        id: row.get("id")?,
        account_id: row.get("account_id")?,
        message_id: row.get("message_id")?,
        summary: row.get("summary")?,
        location: row.get("location")?,
        organizer: row.get("organizer")?,
        description: row.get("description")?,
        attendees,
        join_url: row.get("join_url")?,
        rsvp_status: row.get("rsvp_status")?,
        is_local: row.get::<_, i64>("is_local")? != 0,
        calendar_id: row.get("calendar_id")?,
        rrule: row.get("rrule")?,
        series_starts_at: None,
        series_ends_at: None,
        starts_at: row.get("starts_at")?,
        ends_at: row.get("ends_at")?,
        all_day: row.get::<_, i64>("all_day")? != 0,
        status: row.get("status")?,
        method: row.get("method")?,
        // Migration 43 reads events before migration 69 adds this column.
        meeting_provider: match row.get("meeting_provider") {
            Err(rusqlite::Error::InvalidColumnName(_)) => None,
            found => found?,
        },
        meeting_pending: false,
        sync_error: None,
    };
    event.meeting_pending =
        event.meeting_provider.as_deref() == Some("teams") && event.join_url.is_none();
    Ok(event)
}

/// A separately mailed change to one occurrence of a recurring invitation.
#[derive(Debug, Clone, Copy)]
pub struct InviteException {
    pub original: i64,
    pub start: i64,
    pub end: Option<i64>,
    pub sequence: i64,
    pub cancelled: bool,
}

/// A stored event with its calendar synchronization and recurrence data.
#[derive(Debug, Clone)]
pub struct SyncRow {
    pub event: CalendarEvent,
    pub ical_uid: String,
    pub sequence: i64,
    pub caldav_href: Option<String>,
    pub etag: Option<String>,
    pub ical_raw: Option<String>,
    pub tzid: Option<String>,
    pub dirty: bool,
    pub deleted: bool,
    pub invite_exceptions: Vec<InviteException>,
}

fn sync_row(row: &Row) -> rusqlite::Result<SyncRow> {
    Ok(SyncRow {
        event: from_row(row)?,
        ical_uid: row.get("ical_uid")?,
        sequence: row.get("sequence")?,
        caldav_href: row.get("caldav_href")?,
        etag: row.get("etag")?,
        ical_raw: row.get("ical_raw")?,
        tzid: row.get("tzid")?,
        dirty: row.get("dirty")?,
        deleted: row.get::<_, i64>("deleted")? != 0,
        invite_exceptions: Vec::new(),
    })
}

fn attendees_json(ev: &IcsEvent) -> Result<Option<String>> {
    if ev.attendees.is_empty() {
        return Ok(None);
    }
    let list: Vec<EventAttendee> = ev
        .attendees
        .iter()
        .map(|a| EventAttendee {
            email: a.email.clone(),
            name: a.name.clone(),
            partstat: a.partstat.clone(),
        })
        .collect();
    Ok(Some(serde_json::to_string(&list)?))
}

fn attendees_to_json(list: &[EventAttendee]) -> Result<Option<String>> {
    if list.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::to_string(list)?))
}

/// Upsert by iCal UID (mail-invite path). CANCEL marks the stored event
/// cancelled - or stores a cancelled tombstone row when the UID is unknown,
/// because archive backfill and body re-decode parse messages out of send
/// order and the matching REQUEST may only arrive later. REQUEST replaces the
/// details only when its SEQUENCE is not older than the stored one, and never
/// revives a CANCELLED event without a strictly newer SEQUENCE. Our own RSVP
/// state, the is_local flag, and CalDAV sync bookkeeping survive updates.
pub fn upsert(conn: &Connection, account_id: i64, message_id: i64, ev: &IcsEvent) -> Result<()> {
    if is_organizer_notice_copy(conn, account_id, message_id, ev)? {
        return Ok(());
    }
    if let Some(original) = ev.recurrence_id_ms {
        if matches!(
            ev.method.as_deref(),
            None | Some("REQUEST" | "PUBLISH" | "CANCEL")
        ) {
            let cancelled =
                ev.method.as_deref() == Some("CANCEL") || ev.status.as_deref() == Some("CANCELLED");
            conn.execute(
                "INSERT INTO calendar_invite_exceptions
                    (account_id, ical_uid, original_at, starts_at, ends_at, sequence, cancelled)
                 VALUES (?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT(account_id, ical_uid, original_at) DO UPDATE SET
                    starts_at = excluded.starts_at, ends_at = excluded.ends_at,
                    sequence = excluded.sequence, cancelled = excluded.cancelled
                 WHERE excluded.sequence > calendar_invite_exceptions.sequence
                    OR (excluded.sequence = calendar_invite_exceptions.sequence
                        AND excluded.cancelled >= calendar_invite_exceptions.cancelled)",
                params![
                    account_id,
                    ev.uid,
                    original,
                    ev.starts_at_ms,
                    ev.ends_at_ms,
                    ev.sequence,
                    cancelled
                ],
            )?;
        }
        return Ok(());
    }
    if ev.method.as_deref() == Some("REPLY")
        && apply_attendee_reply(conn, account_id, message_id, ev)?
    {
        return Ok(());
    }
    if ev.method.as_deref() == Some("CANCEL") || ev.status.as_deref() == Some("CANCELLED") {
        conn.execute(
            "INSERT INTO calendar_events
                (account_id, message_id, ical_uid, method, summary, location, organizer,
                 description, attendees_json, join_url, sequence, rrule, tzid,
                 starts_at, ends_at, all_day, status, last_invite_sequence, last_invite_cancelled)
             VALUES (?1,?2,?3,'CANCEL',?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,'CANCELLED',?10,1)
             ON CONFLICT(account_id, ical_uid) DO UPDATE SET
                status = excluded.status, method = excluded.method,
                last_invite_sequence = excluded.sequence, last_invite_cancelled = 1,
                sequence = CASE WHEN calendar_events.calendar_id IS NULL THEN excluded.sequence
                                ELSE calendar_events.sequence END
             WHERE calendar_events.dirty = 0 AND (
                (calendar_events.calendar_id IS NULL AND calendar_events.method = 'REPLY') OR
                (excluded.sequence >= calendar_events.sequence AND (excluded.sequence, 1) >
                   (COALESCE(calendar_events.last_invite_sequence, -1), calendar_events.last_invite_cancelled)))",
            params![
                account_id,
                message_id,
                ev.uid,
                ev.summary,
                ev.location,
                ev.organizer,
                ev.description,
                attendees_json(ev)?,
                ev.join_url,
                ev.sequence,
                ev.rrule,
                ev.tzid,
                ev.starts_at_ms,
                ev.ends_at_ms,
                ev.all_day as i64,
            ],
        )?;
        return Ok(());
    }
    // A mail invitation may contain only a preview of the provider's event.
    // Link the email and recognize a newer reinstatement without replacing
    // the calendar's description, attendees, dates or editing baseline.
    let linked = conn.execute(
        "UPDATE calendar_events SET message_id = ?3, last_invite_sequence = ?4, last_invite_cancelled = 0,
            status = CASE WHEN last_invite_cancelled = 1 THEN ?5 ELSE status END,
            method = CASE WHEN method = 'CANCEL' THEN ?6 ELSE method END
         WHERE account_id = ?1 AND ical_uid = ?2 AND calendar_id IS NOT NULL AND dirty = 0
           AND ?4 >= sequence AND (?4, 0) >= (COALESCE(last_invite_sequence, -1), last_invite_cancelled)
           AND (last_invite_cancelled = 0 OR COALESCE(?6, 'REQUEST') IN ('REQUEST','PUBLISH'))
           AND (COALESCE(status, '') != 'CANCELLED' OR ?4 > sequence)",
        params![
            account_id,
            ev.uid,
            message_id,
            ev.sequence,
            ev.status,
            ev.method
        ],
    )?;
    if linked != 0 {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO calendar_events
            (account_id, message_id, ical_uid, method, summary, location, organizer,
             description, attendees_json, join_url, sequence, rrule, tzid,
             starts_at, ends_at, all_day, status, ical_raw, last_invite_sequence)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?11)
         ON CONFLICT(account_id, ical_uid) DO UPDATE SET
            message_id = excluded.message_id,
            method = excluded.method,
            summary = excluded.summary,
            location = excluded.location,
            organizer = excluded.organizer,
            description = excluded.description,
            attendees_json = excluded.attendees_json,
            join_url = excluded.join_url,
            sequence = excluded.sequence,
            last_invite_sequence = excluded.sequence, last_invite_cancelled = 0,
            rrule = excluded.rrule,
            tzid = excluded.tzid,
            ical_raw = excluded.ical_raw,
            starts_at = excluded.starts_at,
            ends_at = excluded.ends_at,
            all_day = excluded.all_day,
            status = excluded.status
         WHERE calendar_events.dirty = 0 AND calendar_events.calendar_id IS NULL
           AND (calendar_events.method = 'REPLY' OR (
                (excluded.sequence, 0) >=
                    (COALESCE(calendar_events.last_invite_sequence, -1), calendar_events.last_invite_cancelled)
                AND (excluded.sequence > calendar_events.sequence
                OR (excluded.sequence = calendar_events.sequence
                    AND COALESCE(calendar_events.status, '') != 'CANCELLED'))))",
        params![
            account_id,
            message_id,
            ev.uid,
            ev.method,
            ev.summary,
            ev.location,
            ev.organizer,
            ev.description,
            attendees_json(ev)?,
            ev.join_url,
            ev.sequence,
            ev.rrule,
            ev.tzid,
            ev.starts_at_ms,
            ev.ends_at_ms,
            ev.all_day as i64,
            ev.status,
            ev.ical_raw.as_deref(),
        ],
    )?;
    Ok(())
}

/// A targeted cancellation tells a removed guest to drop their place. Its
/// Sent copy must not cancel the organizer's meeting. Our own REQUEST also
/// cannot update a meeting Comail already manages on the organizer's behalf.
fn is_organizer_notice_copy(
    conn: &Connection,
    account_id: i64,
    message_id: i64,
    ev: &IcsEvent,
) -> Result<bool> {
    use crate::calendar::calendar_address;
    let Some(organizer) = ev.organizer.as_deref().map(calendar_address) else {
        return Ok(false);
    };
    let guest_removal = ev.method.as_deref() == Some("CANCEL")
        && ev.status.as_deref() != Some("CANCELLED")
        && !ev.attendees.is_empty()
        && !ev
            .attendees
            .iter()
            .any(|a| calendar_address(&a.email).eq_ignore_ascii_case(organizer));
    if !guest_removal && ev.method.as_deref() != Some("REQUEST") {
        return Ok(false);
    }
    Ok(conn.query_row(
        "SELECT EXISTS(
             SELECT 1 FROM messages m JOIN accounts a ON a.id = m.account_id
             LEFT JOIN folders f ON f.id = m.folder_id
             WHERE m.id = ?1 AND m.account_id = ?2 AND (m.is_outgoing = 1 OR f.role = 'sent')
               AND m.from_addr = ?3 COLLATE NOCASE
               AND ((?5 AND a.email = ?3 COLLATE NOCASE) OR EXISTS(
                   SELECT 1 FROM calendar_events e WHERE e.account_id = ?2 AND e.ical_uid = ?4
                     AND e.is_local = 1 AND e.organizer = ?3 COLLATE NOCASE)))",
        params![message_id, account_id, organizer, ev.uid, guest_removal],
        |row| row.get(0),
    )?)
}

/// A reply updates the sender's participation in a mail-only event. Its copy
/// of the invitation cannot reschedule the organizer's meeting.
fn apply_attendee_reply(
    conn: &Connection,
    account_id: i64,
    message_id: i64,
    ev: &IcsEvent,
) -> Result<bool> {
    let event = conn
        .query_row(
            "SELECT e.*, m.from_addr AS replying_address FROM calendar_events e
         JOIN messages m ON m.id = ?3 AND m.account_id = e.account_id
         WHERE e.account_id = ?1 AND e.ical_uid = ?2",
            params![account_id, ev.uid, message_id],
            |row| {
                Ok((
                    from_row(row)?,
                    row.get::<_, i64>("sequence")?,
                    row.get::<_, bool>("dirty")? || row.get::<_, bool>("deleted")?,
                    row.get::<_, Option<String>>("replying_address")?,
                ))
            },
        )
        .optional()?;
    let Some((mut event, sequence, pending, sender)) = event else {
        return Ok(false); // Keep the reply card if it is the only copy received.
    };
    if pending
        || event.calendar_id.is_some()
        || event.status.as_deref() == Some("CANCELLED")
        || ev.sequence != sequence
    {
        return Ok(true);
    }
    let Some(sender) = sender else {
        return Ok(true);
    };
    let status = ev
        .attendees
        .iter()
        .find(|a| a.email.eq_ignore_ascii_case(&sender))
        .and_then(|a| a.partstat.as_deref());
    let attendee = event
        .attendees
        .iter_mut()
        .find(|a| a.email.eq_ignore_ascii_case(&sender));
    if let (Some(status), Some(attendee)) = (status, attendee)
        && attendee.partstat.as_deref() != Some(status)
    {
        attendee.partstat = Some(status.to_owned());
        conn.execute(
            "UPDATE calendar_events SET attendees_json = ?2 WHERE id = ?1",
            params![event.id, attendees_to_json(&event.attendees)?],
        )?;
    }
    Ok(true)
}

/// Upsert an event pulled from a CalDAV collection, keyed by (calendar_id,
/// href) with a UID fallback (adopts rows that arrived first as mail
/// invites). Rows with local unsynced edits (dirty/deleted) are never
/// clobbered - the push path resolves them via If-Match.
///
/// Returns `true` when a brand-new row was inserted (not an update of an
/// existing event), so the pull can surface genuinely-new events to the user.
#[allow(clippy::too_many_arguments)]
pub fn upsert_remote(
    conn: &Connection,
    account_id: i64,
    calendar_id: i64,
    href: &str,
    etag: &str,
    ical_raw: &str,
    ev: &IcsEvent,
) -> Result<bool> {
    let existing: Option<(i64, i64, i64, Option<i64>)> = conn
        .query_row(
            "SELECT id, dirty, deleted, calendar_id FROM calendar_events
             WHERE (calendar_id = ?1 AND caldav_href = ?2)
                OR (account_id = ?3 AND ical_uid = ?4)
             LIMIT 1",
            params![calendar_id, href, account_id, ev.uid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;

    match existing {
        Some((_, dirty, _, _)) if dirty != 0 => Ok(false),
        // Tombstone awaiting our own server-side DELETE - the push resolves it.
        Some((_, _, deleted, Some(_))) if deleted != 0 => Ok(false),
        // A deleted row with no collection is a terminal mail-invite
        // tombstone; the event demonstrably exists on the server, so the
        // server wins and the update below revives it (deleted = 0).
        Some((id, _, _, _)) => {
            conn.execute(
                "UPDATE calendar_events SET
                    deleted = 0,
                    calendar_id = ?2, caldav_href = ?3, etag = ?4, ical_raw = ?5,
                    summary = ?6, location = ?7, organizer = ?8, description = ?9,
                    attendees_json = ?10,
                    join_url = COALESCE(?11, CASE WHEN meeting_provider = 'zoom' THEN join_url END),
                    sequence = ?12,
                    rrule = ?13, tzid = ?14, starts_at = ?15, ends_at = ?16,
                    all_day = ?17,
                    status = CASE WHEN last_invite_cancelled = 1 AND status = 'CANCELLED'
                                  AND ?12 <= last_invite_sequence
                                  AND (?12 > 0 OR calendar_id IS NULL OR etag IS ?4)
                                 THEN status ELSE ?18 END,
                    method = CASE WHEN method = 'CANCEL' THEN NULL ELSE method END
                 WHERE id = ?1",
                params![
                    id,
                    calendar_id,
                    href,
                    etag,
                    ical_raw,
                    ev.summary,
                    ev.location,
                    ev.organizer,
                    ev.description,
                    attendees_json(ev)?,
                    ev.join_url,
                    ev.sequence,
                    ev.rrule,
                    ev.tzid,
                    ev.starts_at_ms,
                    ev.ends_at_ms,
                    ev.all_day as i64,
                    ev.status,
                ],
            )?;
            Ok(false)
        }
        None => {
            conn.execute(
                "INSERT INTO calendar_events
                    (account_id, calendar_id, caldav_href, etag, ical_raw, ical_uid,
                     summary, location, organizer, description, attendees_json,
                     join_url, sequence, rrule, tzid, starts_at, ends_at, all_day, status)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
                params![
                    account_id,
                    calendar_id,
                    href,
                    etag,
                    ical_raw,
                    ev.uid,
                    ev.summary,
                    ev.location,
                    ev.organizer,
                    ev.description,
                    attendees_json(ev)?,
                    ev.join_url,
                    ev.sequence,
                    ev.rrule,
                    ev.tzid,
                    ev.starts_at_ms,
                    ev.ends_at_ms,
                    ev.all_day as i64,
                    ev.status,
                ],
            )?;
            Ok(true)
        }
    }
}

/// Insert an event created in Comail (we are the organizer).
#[allow(clippy::too_many_arguments)]
pub fn insert_local(
    conn: &Connection,
    account_id: i64,
    calendar_id: Option<i64>,
    uid: &str,
    summary: &str,
    location: Option<&str>,
    description: Option<&str>,
    join_url: Option<&str>,
    organizer: &str,
    attendees: &[EventAttendee],
    starts_at: i64,
    ends_at: i64,
    all_day: bool,
) -> Result<i64> {
    let attendees_json = attendees_to_json(attendees)?;
    conn.execute(
        "INSERT INTO calendar_events
            (account_id, calendar_id, ical_uid, method, summary, location, organizer,
             description, attendees_json, join_url, is_local,
             starts_at, ends_at, all_day, status, id)
         VALUES (?1,?2,?3,'REQUEST',?4,?5,?6,?7,?8,?9,1,?10,?11,?12,'CONFIRMED',?13)",
        params![
            account_id,
            calendar_id,
            uid,
            summary,
            location,
            organizer,
            description,
            attendees_json,
            join_url,
            starts_at,
            ends_at,
            all_day as i64,
            crate::replication::schema::local_id(conn)?,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Apply a local edit: replace the user-editable fields, bump SEQUENCE, and
/// flag the row dirty so the CalDAV push picks it up.
pub fn update_local_fields(
    conn: &Connection,
    args: &UpdateEventArgs,
    attendees: &[EventAttendee],
) -> Result<()> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    update_local_fields_in(&tx, args, attendees)?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn update_local_fields_in(
    tx: &rusqlite::Transaction<'_>,
    args: &UpdateEventArgs,
    attendees: &[EventAttendee],
) -> Result<()> {
    let row = sync_row_for(tx, args.event_id)?
        .filter(|row| !row.deleted && row.event.status.as_deref() != Some("CANCELLED"))
        .ok_or_else(|| {
            if args.expected.is_some() {
                crate::error::CoreError::CalendarEventChanged
            } else {
                crate::error::CoreError::NotFound("event".into())
            }
        })?;
    if args
        .expected
        .as_ref()
        .is_some_and(|expected| expected != &crate::models::CalendarEditSnapshot::from(&row.event))
    {
        return Err(crate::error::CoreError::CalendarEventChanged);
    }
    // A fetched Graph row may contain a legacy preview. Keep the editor's
    // exact baseline before this first local modification.
    let needs_base: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM calendar_events e JOIN caldav_config c ON c.account_id = e.account_id
         WHERE e.id = ?1 AND c.kind = 'microsoft' AND e.caldav_href IS NOT NULL
           AND (e.dirty = 0 OR e.ical_raw = 'graph:review-edit'))",
        [args.event_id], |r| r.get(0),
    )?;
    let graph_base = if needs_base {
        Some(crate::graphcal::edit_projection(&row.event)?.to_string())
    } else {
        None
    };
    tx.execute(
        "UPDATE calendar_events SET
            summary = ?2, description = ?3, location = ?4, join_url = ?5,
            starts_at = ?6, ends_at = ?7, all_day = ?8, attendees_json = ?9,
            sequence = sequence + 1, dirty = 1, ical_raw = COALESCE(?10, ical_raw)
         WHERE id = ?1 AND deleted = 0",
        params![
            args.event_id,
            args.summary,
            args.description,
            args.location,
            args.join_url,
            args.starts_at,
            args.ends_at,
            args.all_day as i64,
            attendees_to_json(attendees)?,
            graph_base,
        ],
    )?;
    Ok(())
}

/// Record which service hosts an event's meeting, and its link once known.
pub fn set_meeting(
    conn: &Connection,
    event_id: i64,
    provider: Option<&str>,
    join_url: Option<&str>,
) -> Result<()> {
    conn.execute(
        "UPDATE calendar_events SET meeting_provider = ?2, join_url = ?3 WHERE id = ?1",
        params![event_id, provider, join_url],
    )?;
    Ok(())
}

/// The id a meeting service knows this event's meeting by.
pub fn set_meeting_ref(conn: &Connection, event_id: i64, meeting_ref: Option<&str>) -> Result<()> {
    conn.execute(
        "UPDATE calendar_events SET meeting_ref = ?2 WHERE id = ?1",
        params![event_id, meeting_ref],
    )?;
    Ok(())
}

pub fn meeting_ref(conn: &Connection, event_id: i64) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT meeting_ref FROM calendar_events WHERE id = ?1",
            [event_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten())
}

/// Outlook decides whether an event it holds is a Teams meeting. Rows with
/// unsent edits keep their own answer until those are pushed.
pub fn set_remote_teams(
    conn: &Connection,
    calendar_id: i64,
    href: &str,
    teams: bool,
) -> Result<()> {
    conn.execute(
        "UPDATE calendar_events SET meeting_provider = CASE WHEN ?3 THEN 'teams' END
         WHERE calendar_id = ?1 AND caldav_href = ?2 AND dirty = 0 AND deleted = 0
           AND meeting_provider IS NOT 'zoom'",
        params![calendar_id, href, teams],
    )?;
    Ok(())
}

/// Flag our own RSVP change for the CalDAV push (PARTSTAT PUT).
pub fn mark_dirty(conn: &Connection, event_id: i64) -> Result<()> {
    conn.execute(
        "UPDATE calendar_events SET dirty = 1 WHERE id = ?1",
        params![event_id],
    )?;
    Ok(())
}

/// Tombstone: hidden from every listing, deleted on the server at next push.
pub fn mark_deleted(conn: &Connection, event_id: i64) -> Result<()> {
    conn.execute(
        "UPDATE calendar_events SET deleted = 1, status = 'CANCELLED' WHERE id = ?1",
        params![event_id],
    )?;
    Ok(())
}

pub fn hard_delete(conn: &Connection, event_id: i64) -> Result<()> {
    conn.execute(
        "DELETE FROM calendar_events WHERE id = ?1",
        params![event_id],
    )?;
    Ok(())
}

/// The provider accepted this snapshot. Always retain its remote identity so a
/// second edit can update the same resource and a concurrent delete can remove
/// it. Only the exact edit and RSVP sent to the server are clean.
pub fn clear_dirty_set_etag(
    conn: &Connection,
    sent: &SyncRow,
    calendar_id: i64,
    href: &str,
    etag: Option<&str>,
    ical_raw: &str,
) -> Result<bool> {
    Ok(conn
        .query_row(
            "UPDATE calendar_events
         SET dirty = CASE WHEN sequence = ?2 AND rsvp_status IS ?3 AND deleted = 0
                          THEN 0 ELSE dirty END,
             calendar_id = ?4, caldav_href = ?5, etag = ?6, ical_raw = ?7
         WHERE id = ?1 AND ical_uid = ?8 AND calendar_id IS ?9 AND caldav_href IS ?10
           AND etag IS ?11 AND (dirty = 1 OR deleted = 1)
         RETURNING dirty = 0 AND deleted = 0",
            params![
                sent.event.id,
                sent.sequence,
                sent.event.rsvp_status,
                calendar_id,
                href,
                etag,
                ical_raw,
                sent.ical_uid,
                sent.event.calendar_id,
                sent.caldav_href,
                sent.etag
            ],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(false))
}

/// A completed provider deletion can only settle the tombstone that was sent.
/// Keep a mail-backed tombstone so indexing the old invitation cannot revive it.
pub fn finish_delete(conn: &Connection, sent: &SyncRow) -> Result<()> {
    let sql = if sent.event.message_id.is_some() {
        "UPDATE calendar_events SET calendar_id = NULL, caldav_href = NULL, etag = NULL, dirty = 0
         WHERE message_id IS NOT NULL"
    } else {
        "DELETE FROM calendar_events WHERE message_id IS NULL"
    };
    conn.execute(
        &format!(
            "{sql} AND id = ?1 AND ical_uid = ?2 AND deleted = 1
                  AND calendar_id IS ?3 AND caldav_href IS ?4 AND etag IS ?5"
        ),
        params![
            sent.event.id,
            sent.ical_uid,
            sent.event.calendar_id,
            sent.caldav_href,
            sent.etag
        ],
    )?;
    Ok(())
}

/// Rows with unsynced local changes (edits and tombstones) for one account.
/// Deleted mail-invite rows that no CalDAV collection ever adopted are
/// terminal tombstones with nothing to delete remotely - the push paths must
/// not see them, or they would purge the row and let the next archive
/// re-parse of the invitation email resurrect the event.
pub fn dirty_rows(conn: &Connection, account_id: i64) -> Result<Vec<SyncRow>> {
    let mut stmt = conn.prepare(
        "SELECT * FROM calendar_events
         WHERE account_id = ?1 AND (dirty = 1 OR deleted = 1)
           AND NOT (deleted = 1 AND calendar_id IS NULL AND message_id IS NOT NULL)",
    )?;
    let rows = stmt
        .query_map(params![account_id], sync_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn sync_row_for(conn: &Connection, event_id: i64) -> Result<Option<SyncRow>> {
    let mut stmt = conn.prepare("SELECT * FROM calendar_events WHERE id = ?1")?;
    let mut rows = stmt.query_map(params![event_id], sync_row)?;
    Ok(rows.next().transpose()?)
}

/// (id, href, etag) for every synced event of one collection - the pull pass
/// diffs this against the server listing to find remote deletions/changes.
pub fn hrefs_for_calendar(
    conn: &Connection,
    calendar_id: i64,
) -> Result<Vec<(i64, String, Option<String>)>> {
    let mut stmt = conn.prepare(
        "SELECT id, caldav_href, etag FROM calendar_events
         WHERE calendar_id = ?1 AND caldav_href IS NOT NULL",
    )?;
    let rows = stmt
        .query_map(params![calendar_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Remove an event the server no longer has (unless locally dirty). Rows that
/// also exist as a mail invite become terminal tombstones instead: purging
/// them would let the next re-parse of the archived invitation email (fresh
/// index, body re-decode) resurrect an event that was deleted everywhere.
///
/// `id` is matched against either `caldav_href` (the normal case - the
/// server dropped exactly this resource/instance) or `series_master_id`
/// (Microsoft Graph: deleting a whole recurring series sends one `@removed`
/// item carrying the series master's id, which was never stored as its own
/// row - see `graphcal.rs` - so it must cascade to every occurrence row that
/// recorded it as their master).
pub fn delete_by_href(conn: &Connection, calendar_id: i64, href: &str) -> Result<()> {
    conn.execute(
        "UPDATE calendar_events
         SET deleted = 1, status = 'CANCELLED',
             calendar_id = NULL, caldav_href = NULL, etag = NULL
         WHERE calendar_id = ?1 AND (caldav_href = ?2 OR series_master_id = ?2)
           AND dirty = 0 AND deleted = 0 AND message_id IS NOT NULL",
        params![calendar_id, href],
    )?;
    conn.execute(
        "DELETE FROM calendar_events
         WHERE calendar_id = ?1 AND (caldav_href = ?2 OR series_master_id = ?2)
           AND dirty = 0 AND deleted = 0",
        params![calendar_id, href],
    )?;
    Ok(())
}

/// Record which (unstored) series master an occurrence/exception row belongs
/// to, so a later series-wide deletion can find it via `delete_by_href`.
pub fn set_series_master(
    conn: &Connection,
    calendar_id: i64,
    href: &str,
    series_master_id: &str,
) -> Result<()> {
    conn.execute(
        "UPDATE calendar_events SET series_master_id = ?3
         WHERE calendar_id = ?1 AND caldav_href = ?2",
        params![calendar_id, href, series_master_id],
    )?;
    Ok(())
}

/// Record our RSVP (ACCEPTED | TENTATIVE | DECLINED).
pub fn set_rsvp(conn: &Connection, event_id: i64, status: &str) -> Result<()> {
    conn.execute(
        "UPDATE calendar_events SET rsvp_status = ?2 WHERE id = ?1",
        params![event_id, status],
    )?;
    Ok(())
}

pub fn get(conn: &Connection, event_id: i64) -> Result<Option<CalendarEvent>> {
    let mut stmt = conn.prepare("SELECT * FROM calendar_events WHERE id = ?1")?;
    let mut rows = stmt.query_map(params![event_id], from_row)?;
    Ok(rows.next().transpose()?)
}

/// The stored iCal UID + sequence (needed to build an RSVP reply).
pub fn uid_and_sequence(conn: &Connection, event_id: i64) -> Result<Option<(String, i64)>> {
    let mut stmt = conn.prepare(
        "SELECT ical_uid, MAX(sequence, COALESCE(last_invite_sequence, 0))
         FROM calendar_events WHERE id = ?1",
    )?;
    let mut rows = stmt.query_map(params![event_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.next().transpose()?)
}

/// Events in calendars the user turned off stay stored, so turning one back on
/// restores them, but they are left out here and in the reminder queries.
pub fn list_range(conn: &Connection, start_ms: i64, end_ms: i64) -> Result<Vec<CalendarEvent>> {
    let mut stmt = conn.prepare(
        "SELECT * FROM calendar_events
         WHERE deleted = 0 AND starts_at < ?2
           AND (calendar_id IS NULL OR calendar_id IN (SELECT id FROM calendars WHERE enabled = 1))
           AND (starts_at >= ?1 OR COALESCE(ends_at, starts_at + 1800000) > ?1)
         ORDER BY starts_at ASC",
    )?;
    let rows = stmt
        .query_map(params![start_ms, end_ms], from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// A detached occurrence can move before its master's start. The saved
/// calendar resource may carry such an override even when the email
/// exception table has none; the expander checks its actual dates.
pub fn recurring_masters(conn: &Connection, end_ms: i64) -> Result<Vec<SyncRow>> {
    let mut stmt = conn.prepare(
        "SELECT m.*, ex.original_at, ex.starts_at AS exception_start, ex.ends_at AS exception_end,
                ex.sequence AS exception_sequence, ex.cancelled AS exception_cancelled
         FROM calendar_events m LEFT JOIN calendar_invite_exceptions ex
           ON ex.account_id = m.account_id AND ex.ical_uid = m.ical_uid
             AND ex.sequence >= COALESCE(m.last_invite_sequence, 0)
         WHERE m.deleted = 0 AND m.rrule IS NOT NULL
           AND (m.calendar_id IS NULL OR m.calendar_id IN (SELECT id FROM calendars WHERE enabled = 1))
           AND (m.starts_at < ?1 OR ex.starts_at < ?1 OR m.ical_raw IS NOT NULL)
         ORDER BY m.id",
    )?;
    let mut rows = stmt.query([end_ms])?;
    let mut masters: Vec<SyncRow> = Vec::new();
    while let Some(row) = rows.next()? {
        let id = row.get::<_, i64>("id")?;
        if masters.last().is_none_or(|last| last.event.id != id) {
            masters.push(sync_row(row)?);
        }
        if let (Some(master), Some(original)) = (masters.last_mut(), row.get("original_at")?) {
            master.invite_exceptions.push(InviteException {
                original,
                start: row.get("exception_start")?,
                end: row.get("exception_end")?,
                sequence: row.get("exception_sequence")?,
                cancelled: row.get("exception_cancelled")?,
            });
        }
    }
    Ok(masters)
}

/// Events attached to one message (for the invite card in the thread view).
pub fn for_message(conn: &Connection, message_id: i64) -> Result<Vec<CalendarEvent>> {
    let mut stmt = conn.prepare(
        "SELECT * FROM calendar_events WHERE message_id = ?1 AND deleted = 0 ORDER BY starts_at",
    )?;
    let rows = stmt
        .query_map(params![message_id], from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Non-recurring events starting within the reminder window that have not
/// been notified for this start time yet. (Recurring occurrences are handled
/// by the caller via the expander; the notified_at gate is per-occurrence.)
pub fn upcoming_for_notify(
    conn: &Connection,
    now: i64,
    lead_ms: i64,
) -> Result<Vec<CalendarEvent>> {
    let mut stmt = conn.prepare(
        "SELECT * FROM calendar_events
         WHERE deleted = 0 AND all_day = 0 AND rrule IS NULL
           AND (calendar_id IS NULL OR calendar_id IN (SELECT id FROM calendars WHERE enabled = 1))
           AND COALESCE(status,'') != 'CANCELLED'
           AND COALESCE(rsvp_status,'') != 'DECLINED'
           AND starts_at > ?1 AND starts_at <= ?1 + ?2
           AND (notified_at IS NULL OR notified_at < starts_at)
         ORDER BY starts_at LIMIT 20",
    )?;
    let rows = stmt
        .query_map(params![now, lead_ms], from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn set_notified(conn: &Connection, event_id: i64, occurrence_start: i64) -> Result<()> {
    conn.execute(
        "UPDATE calendar_events SET notified_at = ?2 WHERE id = ?1",
        params![event_id, occurrence_start],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::IcsAttendee;
    use crate::db::testutil;
    use crate::models::Address;

    fn sample_ics_event() -> IcsEvent {
        IcsEvent {
            uid: "evt-1@test".into(),
            method: Some("REQUEST".into()),
            summary: Some("Sync".into()),
            organizer: Some("alice@test.dev".into()),
            description: Some("agenda".into()),
            attendees: vec![IcsAttendee {
                email: "me@test.dev".into(),
                name: Some("Me".into()),
                partstat: Some("NEEDS-ACTION".into()),
            }],
            join_url: Some("https://meet.google.com/x".into()),
            sequence: 1,
            starts_at_ms: 1_000_000,
            ends_at_ms: Some(2_000_000),
            ..Default::default()
        }
    }

    fn seed_calendar(c: &Connection) -> i64 {
        c.execute(
            "INSERT INTO calendars (account_id, url, display_name) VALUES (1, 'https://cal/x/', 'Main')",
            [],
        )
        .unwrap();
        c.last_insert_rowid()
    }

    #[test]
    fn upsert_roundtrips_details_and_preserves_rsvp() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let (_t, msg) = testutil::seed_message(&c, "alice@test.dev", "Sync", false);

        upsert(&c, 1, msg, &sample_ics_event()).unwrap();
        let ev = &for_message(&c, msg).unwrap()[0];
        assert_eq!(ev.description.as_deref(), Some("agenda"));
        assert_eq!(ev.join_url.as_deref(), Some("https://meet.google.com/x"));
        assert_eq!(ev.attendees.len(), 1);
        assert_eq!(ev.attendees[0].email, "me@test.dev");
        assert!(!ev.is_local);

        // RSVP survives a later invite update.
        set_rsvp(&c, ev.id, "ACCEPTED").unwrap();
        let mut updated = sample_ics_event();
        updated.summary = Some("Sync v2".into());
        upsert(&c, 1, msg, &updated).unwrap();
        let ev2 = get(&c, ev.id).unwrap().unwrap();
        assert_eq!(ev2.summary.as_deref(), Some("Sync v2"));
        assert_eq!(ev2.rsvp_status.as_deref(), Some("ACCEPTED"));
        assert_eq!(uid_and_sequence(&c, ev.id).unwrap().unwrap().1, 1);
    }

    #[test]
    fn bundled_instance_can_move_before_its_future_master() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let cal_id = seed_calendar(&c);
        let raw = "BEGIN:VCALENDAR
BEGIN:VEVENT
UID:future
DTSTART:20260701T100000Z
DTEND:20260701T110000Z
RRULE:FREQ=WEEKLY;COUNT=3
END:VEVENT
BEGIN:VEVENT
UID:future
RECURRENCE-ID:20260708T100000Z
DTSTART:20260525T100000Z
DTEND:20260525T110000Z
END:VEVENT
END:VCALENDAR";
        let events = crate::calendar::parse_ics(raw);
        upsert_remote(&c, 1, cal_id, "/future.ics", "v1", raw, &events[0]).unwrap();
        let moved = &events[1];
        let end = moved.ends_at_ms.unwrap();
        assert!(events[0].starts_at_ms > end);
        let rows = recurring_masters(&c, end).unwrap();
        assert_eq!(rows.len(), 1);
        let dates = crate::caldav::rrule::expand(&rows[0], moved.starts_at_ms, end).unwrap();
        assert_eq!(
            dates,
            [crate::caldav::rrule::Occurrence {
                start: moved.starts_at_ms,
                end
            }]
        );
    }

    #[test]
    fn dense_calendar_range_includes_the_last_booking() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        c.execute(
            "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<501)
             INSERT INTO calendar_events (account_id,ical_uid,starts_at,ends_at)
             SELECT 1,'booking-'||i,i*1000,i*1000+500 FROM n",
            [],
        )
        .unwrap();
        let all = list_range(&c, 0, 600_000).unwrap();
        assert_eq!(all.len(), 501);
        assert_eq!(all.last().unwrap().starts_at, 501_000);
        let only_last = list_range(&c, 501_000, 502_000).unwrap();
        assert_eq!(only_last.len(), 1);
        assert_eq!(only_last[0].id, all.last().unwrap().id);
    }

    #[test]
    fn insert_local_lists_in_range() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let id = insert_local(
            &c,
            1,
            None,
            "local-1@comail",
            "Planning",
            Some("Room 9"),
            None,
            None,
            "me@test.dev",
            &[],
            5_000,
            6_000,
            false,
        )
        .unwrap();
        let ev = get(&c, id).unwrap().unwrap();
        assert!(ev.is_local);
        assert_eq!(ev.organizer.as_deref(), Some("me@test.dev"));
        assert_eq!(list_range(&c, 0, 10_000).unwrap().len(), 1);
        assert_eq!(list_range(&c, 7_000, 10_000).unwrap().len(), 0);
    }

    #[test]
    fn guest_response_does_not_invalidate_an_open_organizer_edit() {
        let conn = testutil::conn();
        testutil::seed_account(&conn);
        let mut guest = EventAttendee {
            email: "guest@example.test".into(),
            name: Some("Guest".into()),
            partstat: Some("NEEDS-ACTION".into()),
        };
        let id = insert_local(
            &conn,
            1,
            None,
            "uid",
            "Review",
            None,
            None,
            None,
            "organizer@example.test",
            std::slice::from_ref(&guest),
            100,
            200,
            false,
        )
        .unwrap();
        let opening = get(&conn, id).unwrap().unwrap();
        guest.partstat = Some("ACCEPTED".into());
        conn.execute(
            "UPDATE calendar_events SET attendees_json = ?1 WHERE id = ?2",
            (attendees_to_json(std::slice::from_ref(&guest)).unwrap(), id),
        )
        .unwrap();
        let edit = UpdateEventArgs {
            online_meeting: None,
            event_id: id,
            expected: Some(crate::models::CalendarEditSnapshot::from(&opening)),
            summary: "New title".into(),
            attendees: vec![Address {
                email: guest.email.clone(),
                name: guest.name.clone(),
            }],
            description: None,
            location: None,
            join_url: None,
            starts_at: 100,
            ends_at: 200,
            all_day: false,
            notify: false,
        };
        update_local_fields(&conn, &edit, &[guest]).unwrap();
        let saved = get(&conn, id).unwrap().unwrap();
        assert_eq!(saved.summary.as_deref(), Some("New title"));
        assert_eq!(saved.attendees[0].partstat.as_deref(), Some("ACCEPTED"));
    }

    #[test]
    fn stale_editor_cannot_overwrite_a_provider_change() {
        let conn = testutil::conn();
        testutil::seed_account(&conn);
        let calendar = seed_calendar(&conn);
        let id = insert_local(
            &conn,
            1,
            Some(calendar),
            "uid",
            "Review",
            None,
            Some("Original notes"),
            None,
            "local@example.test",
            &[],
            100,
            200,
            false,
        )
        .unwrap();
        let opening = get(&conn, id).unwrap().unwrap();
        let mut proposal = UpdateEventArgs {
            online_meeting: None,
            event_id: id,
            expected: Some(crate::models::CalendarEditSnapshot::from(&opening)),
            summary: "New title".into(),
            location: None,
            description: opening.description.clone(),
            join_url: None,
            starts_at: 100,
            ends_at: 200,
            all_day: false,
            attendees: vec![],
            notify: true,
        };
        let server = IcsEvent {
            uid: "uid".into(),
            summary: Some("Review".into()),
            description: Some("Updated remotely".into()),
            starts_at_ms: 100,
            ends_at_ms: Some(200),
            ..Default::default()
        };
        upsert_remote(&conn, 1, calendar, "/meeting", "v2", "", &server).unwrap();
        let error = update_local_fields(&conn, &proposal, &[]).unwrap_err();
        assert_eq!(error.code(), "calendar_event_changed");
        assert!(dirty_rows(&conn, 1).unwrap().is_empty());
        let latest = get(&conn, id).unwrap().unwrap();
        assert_eq!(latest.summary.as_deref(), Some("Review"));
        assert_eq!(latest.description.as_deref(), Some("Updated remotely"));
        proposal.expected = Some(crate::models::CalendarEditSnapshot::from(&latest));
        proposal.description = latest.description;
        update_local_fields(&conn, &proposal, &[]).unwrap();
        let saved = get(&conn, id).unwrap().unwrap();
        assert_eq!(saved.summary.as_deref(), Some("New title"));
        assert_eq!(saved.description.as_deref(), Some("Updated remotely"));
    }

    #[test]
    fn dirty_and_tombstone_lifecycle() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let cal = seed_calendar(&c);
        let id = insert_local(
            &c,
            1,
            Some(cal),
            "u1@comail",
            "Edit me",
            None,
            None,
            None,
            "me@test.dev",
            &[],
            5_000,
            6_000,
            false,
        )
        .unwrap();
        assert_eq!(get(&c, id).unwrap().unwrap().calendar_id, Some(cal));

        // Local edit bumps sequence and flags dirty.
        let args = UpdateEventArgs {
            online_meeting: None,
            expected: None,
            event_id: id,
            summary: "Edited".into(),
            description: None,
            location: Some("Room 1".into()),
            join_url: None,
            starts_at: 7_000,
            ends_at: 8_000,
            all_day: false,
            attendees: vec![Address {
                name: None,
                email: "bob@test.dev".into(),
            }],
            notify: true,
        };
        let atts = vec![EventAttendee {
            email: "bob@test.dev".into(),
            name: None,
            partstat: Some("NEEDS-ACTION".into()),
        }];
        update_local_fields(&c, &args, &atts).unwrap();
        let rows = dirty_rows(&c, 1).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].sequence, 1);
        assert_eq!(rows[0].event.summary.as_deref(), Some("Edited"));

        // Remote pull must not clobber the dirty row.
        let mut remote = sample_ics_event();
        remote.uid = "u1@comail".into();
        remote.summary = Some("Server version".into());
        upsert_remote(
            &c,
            1,
            cal,
            "/cal/u1.ics",
            "\"e1\"",
            "BEGIN:VCALENDAR",
            &remote,
        )
        .unwrap();
        assert_eq!(
            get(&c, id).unwrap().unwrap().summary.as_deref(),
            Some("Edited")
        );

        // Successful push clears dirty and records server identity.
        clear_dirty_set_etag(&c, &rows[0], cal, "/cal/u1.ics", Some("\"e2\""), "ICSDATA").unwrap();
        assert!(dirty_rows(&c, 1).unwrap().is_empty());
        let row = sync_row_for(&c, id).unwrap().unwrap();
        assert_eq!(row.etag.as_deref(), Some("\"e2\""));
        assert_eq!(row.caldav_href.as_deref(), Some("/cal/u1.ics"));

        // Now the same remote upsert applies (row is clean).
        upsert_remote(&c, 1, cal, "/cal/u1.ics", "\"e3\"", "ICS2", &remote).unwrap();
        assert_eq!(
            get(&c, id).unwrap().unwrap().summary.as_deref(),
            Some("Server version")
        );

        // Tombstone hides from listings, shows in dirty_rows, hard delete ends it.
        mark_deleted(&c, id).unwrap();
        assert!(list_range(&c, 0, 100_000).unwrap().is_empty());
        assert_eq!(dirty_rows(&c, 1).unwrap().len(), 1);
        hard_delete(&c, id).unwrap();
        assert!(dirty_rows(&c, 1).unwrap().is_empty());
    }

    #[test]
    fn cancel_arriving_first_blocks_late_request() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let (_t, msg) = testutil::seed_message(&c, "alice@test.dev", "Cancel", false);

        // Backfill parses the CANCEL before the REQUEST it belongs to.
        let mut cancel = sample_ics_event();
        cancel.method = Some("CANCEL".into());
        cancel.sequence = 2;
        upsert(&c, 1, msg, &cancel).unwrap();
        let id = for_message(&c, msg).unwrap()[0].id;
        assert_eq!(
            get(&c, id).unwrap().unwrap().status.as_deref(),
            Some("CANCELLED")
        );

        // Original invite (older sequence) must not resurrect the event.
        upsert(&c, 1, msg, &sample_ics_event()).unwrap();
        assert_eq!(
            get(&c, id).unwrap().unwrap().status.as_deref(),
            Some("CANCELLED")
        );

        // Same sequence as the cancel: still cancelled.
        let mut same = sample_ics_event();
        same.sequence = 2;
        upsert(&c, 1, msg, &same).unwrap();
        assert_eq!(
            get(&c, id).unwrap().unwrap().status.as_deref(),
            Some("CANCELLED")
        );

        // A genuinely newer invite revives it.
        let mut newer = sample_ics_event();
        newer.sequence = 3;
        newer.status = Some("CONFIRMED".into());
        upsert(&c, 1, msg, &newer).unwrap();
        let ev = get(&c, id).unwrap().unwrap();
        assert_eq!(ev.status.as_deref(), Some("CONFIRMED"));

        // Still a single row throughout.
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM calendar_events", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn stale_request_never_downgrades_newer_state() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let (_t, msg) = testutil::seed_message(&c, "alice@test.dev", "Sync", false);

        let mut v5 = sample_ics_event();
        v5.sequence = 5;
        v5.summary = Some("Moved to Friday".into());
        upsert(&c, 1, msg, &v5).unwrap();
        let id = for_message(&c, msg).unwrap()[0].id;

        // The original invite email re-parsed later (body re-decode).
        upsert(&c, 1, msg, &sample_ics_event()).unwrap();
        let ev = get(&c, id).unwrap().unwrap();
        assert_eq!(ev.summary.as_deref(), Some("Moved to Friday"));
        assert_eq!(uid_and_sequence(&c, id).unwrap().unwrap().1, 5);
    }

    #[test]
    fn removing_a_guest_does_not_cancel_the_organizers_meeting_via_sent_mail() {
        use crate::calendar::{
            InviteSpec, build_cancel_ics, build_request_ics, cancellation_ics, parse_ics_guarded,
        };
        let c = testutil::conn();
        testutil::seed_account(&c);
        c.execute_batch(
            "INSERT INTO accounts (id,email,provider,auth_kind,username,imap_host,imap_port,smtp_host,smtp_port,created_at)
             VALUES (2,'guest@test.dev','imap','password','guest','h',993,'h',587,0);
             INSERT INTO folders (id,account_id,imap_name,role) VALUES (2,1,'Sent','sent'),(3,2,'INBOX','inbox');
             INSERT INTO messages (id,account_id,folder_id,from_addr,date,is_outgoing,message_id) VALUES
                (1,1,2,'me@test.dev',2,1,'remove@test'), (2,2,3,'me@test.dev',1,0,'invite@test'),
                (3,2,3,'me@test.dev',2,0,'remove@test');"
        ).unwrap();
        let host = Address {
            email: "me@test.dev".into(),
            name: None,
        };
        let removed = Address {
            email: "guest@test.dev".into(),
            name: None,
        };
        let retained = EventAttendee {
            email: "staying@test.dev".into(),
            name: None,
            partstat: Some("ACCEPTED".into()),
        };
        let spec = InviteSpec {
            uid: "planning@test",
            sequence: 1,
            summary: "Planning",
            description: None,
            location: None,
            join_url: None,
            organizer: &host,
            attendees: std::slice::from_ref(&removed),
            starts_at_ms: 1_800_000_000_000,
            ends_at_ms: Some(1_800_003_600_000),
            all_day: false,
            dtstamp_ms: 1_790_000_000_000,
        };
        let request = parse_ics_guarded(&build_request_ics(&spec)).pop().unwrap();
        let cal = seed_calendar(&c);
        let id = insert_local(
            &c,
            1,
            Some(cal),
            spec.uid,
            spec.summary,
            None,
            None,
            None,
            &host.email,
            std::slice::from_ref(&retained),
            spec.starts_at_ms,
            spec.ends_at_ms.unwrap(),
            false,
        )
        .unwrap();
        upsert(&c, 1, 1, &request).unwrap();
        upsert(&c, 2, 2, &request).unwrap();
        let guest_id = for_message(&c, 2).unwrap()[0].id;

        // Both mailboxes index identical wire contents with the same Message-ID.
        let removal = cancellation_ics(
            &InviteSpec {
                sequence: 2,
                ..spec
            },
            false,
        );
        let cancel = parse_ics_guarded(&removal).pop().unwrap();
        assert_eq!(cancel.status, None); // This notice cancels only the recipient's place.
        upsert(&c, 1, 1, &cancel).unwrap();
        upsert(&c, 2, 3, &cancel).unwrap();
        let organizer = get(&c, id).unwrap().unwrap();
        assert_eq!(organizer.status.as_deref(), Some("CONFIRMED"));
        assert_eq!(organizer.attendees[0].partstat.as_deref(), Some("ACCEPTED"));
        assert_eq!(organizer.message_id, None);
        assert_eq!(
            get(&c, guest_id).unwrap().unwrap().status.as_deref(),
            Some("CANCELLED")
        );

        let mut synced = request;
        synced.sequence = 2;
        synced.status = Some("CONFIRMED".into());
        synced.attendees.clear();
        upsert_remote(&c, 1, cal, "/plan.ics", "new", "", &synced).unwrap();
        upsert(&c, 1, 1, &cancel).unwrap();
        assert_eq!(
            get(&c, id).unwrap().unwrap().status.as_deref(),
            Some("CONFIRMED")
        );

        // Mail-only meetings created in another client still import from Sent.
        let external = InviteSpec {
            uid: "other-client@test",
            ..spec
        };
        let external_request = parse_ics_guarded(&build_request_ics(&external))
            .pop()
            .unwrap();
        upsert(&c, 1, 1, &external_request).unwrap();
        let mail_only = for_message(&c, 1).unwrap().pop().unwrap();
        assert_eq!(mail_only.method.as_deref(), Some("REQUEST"));
        assert!(!mail_only.is_local);
        let external_cancel = parse_ics_guarded(&build_cancel_ics(&InviteSpec {
            sequence: 2,
            ..external
        }))
        .pop()
        .unwrap();
        upsert(&c, 1, 1, &external_cancel).unwrap();
        assert_eq!(
            get(&c, mail_only.id).unwrap().unwrap().status.as_deref(),
            Some("CANCELLED")
        );

        // The explicit whole-meeting cancellation can also cancel the organizer's managed event.
        let whole = parse_ics_guarded(&build_cancel_ics(&InviteSpec {
            sequence: 3,
            ..spec
        }))
        .pop()
        .unwrap();
        upsert(&c, 1, 1, &whole).unwrap();
        assert_eq!(
            get(&c, id).unwrap().unwrap().status.as_deref(),
            Some("CANCELLED")
        );
    }

    #[test]
    fn older_cancel_does_not_hide_newer_invitation_or_change_its_reply() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let (_, msg) = testutil::seed_message(&c, "alice@test.dev", "Moved meeting", false);
        let mut current = sample_ics_event();
        current.sequence = 5;
        current.status = Some("CONFIRMED".into());
        upsert(&c, 1, msg, &current).unwrap();
        let id = for_message(&c, msg).unwrap()[0].id;
        set_rsvp(&c, id, "ACCEPTED").unwrap();
        let mut cancel = current.clone();
        cancel.sequence = 4;
        cancel.method = Some("CANCEL".into());

        upsert(&c, 1, msg, &cancel).unwrap();
        let event = get(&c, id).unwrap().unwrap();
        assert_eq!(event.status.as_deref(), Some("CONFIRMED"));
        assert_eq!(event.method.as_deref(), Some("REQUEST"));
        assert_eq!(event.rsvp_status.as_deref(), Some("ACCEPTED"));
        // Re-downloading the inbox can replay both messages in either order.
        upsert(&c, 1, msg, &current).unwrap();
        upsert(&c, 1, msg, &cancel).unwrap();
        assert_eq!(uid_and_sequence(&c, id).unwrap().unwrap().1, 5);
        assert_eq!(get(&c, id).unwrap().unwrap().status, current.status);
    }

    #[test]
    fn attendee_reply_changes_only_their_response_and_cannot_reinstate_a_cancelled_meeting() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let (_, request_msg) = testutil::seed_message(&c, "alice@test.dev", "Planning", false);
        let (_, reply_msg) = testutil::seed_message(&c, "me@test.dev", "Accepted", false);
        let mut invite = sample_ics_event();
        invite.attendees.push(IcsAttendee {
            email: "guest@test.dev".into(),
            ..Default::default()
        });
        upsert(&c, 1, request_msg, &invite).unwrap();
        let id = for_message(&c, request_msg).unwrap()[0].id;
        let mut reply = invite.clone();
        reply.method = Some("REPLY".into());
        reply.summary = None;
        reply.description = None;
        reply.attendees[0].partstat = Some("ACCEPTED".into());
        reply.attendees[1].partstat = Some("DECLINED".into());
        upsert(&c, 1, reply_msg, &reply).unwrap();
        let event = get(&c, id).unwrap().unwrap();
        assert_eq!(event.attendees[0].partstat.as_deref(), Some("ACCEPTED"));
        assert_eq!(event.attendees[1].partstat, None);
        assert_eq!(event.summary, invite.summary);
        assert_eq!(event.description, invite.description);
        assert_eq!(event.message_id, Some(request_msg));
        invite.sequence += 1;
        invite.method = Some("CANCEL".into());
        upsert(&c, 1, request_msg, &invite).unwrap();
        reply.sequence = invite.sequence + 1;
        upsert(&c, 1, reply_msg, &reply).unwrap();
        assert_eq!(
            get(&c, id).unwrap().unwrap().status.as_deref(),
            Some("CANCELLED")
        );
    }

    #[test]
    fn recurring_mail_invites_keep_their_source_without_overwriting_the_server_copy() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let (_, msg) = testutil::seed_message(&c, "alice@test.dev", "Weekly", false);
        let mut invite = sample_ics_event();
        invite.rrule = Some("FREQ=WEEKLY".into());
        let first = "RRULE:FREQ=WEEKLY\r\nEXDATE:20260108T090000Z";
        invite.ical_raw = Some(first.into());
        upsert(&c, 1, msg, &invite).unwrap();
        let id = for_message(&c, msg).unwrap()[0].id;
        let stored = || sync_row_for(&c, id).unwrap().unwrap().ical_raw.unwrap();
        assert_eq!(stored(), first);

        let revised = "RRULE:FREQ=WEEKLY\r\nEXDATE:20260115T090000Z";
        invite.sequence += 1;
        invite.ical_raw = Some(revised.into());
        upsert(&c, 1, msg, &invite).unwrap();
        assert_eq!(stored(), revised);
        let calendar = seed_calendar(&c);
        let server_copy = "RRULE:FREQ=WEEKLY\r\nX-SERVER:private";
        upsert_remote(&c, 1, calendar, "/e.ics", "v1", server_copy, &invite).unwrap();
        upsert(&c, 1, msg, &invite).unwrap();
        assert_eq!(stored(), server_copy);
    }

    #[test]
    fn mailed_copies_do_not_replace_provider_details_or_lose_invitation_order() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let (_, msg) = testutil::seed_message(&c, "alice@test.dev", "Agenda", false);
        let calendar = seed_calendar(&c);
        let mut provider = sample_ics_event();
        provider.sequence = 0; // Microsoft does not expose an ICS sequence.
        provider.description = Some("Full description with all the agenda items".into());
        provider.status = Some("CONFIRMED".into());
        upsert_remote(
            &c,
            1,
            calendar,
            "/meeting",
            "v1",
            "server original",
            &provider,
        )
        .unwrap();
        let mut mail = provider.clone();
        mail.description = Some("Short preview".into());
        mail.attendees.clear();
        upsert(&c, 1, msg, &mail).unwrap();
        let id = for_message(&c, msg).unwrap()[0].id;
        mail.sequence = 5;
        upsert(&c, 1, msg, &mail).unwrap();
        upsert_remote(
            &c,
            1,
            calendar,
            "/meeting",
            "v2",
            "server original",
            &provider,
        )
        .unwrap();
        let mut cancel = mail.clone();
        cancel.method = Some("CANCEL".into());
        cancel.sequence = 4;
        upsert(&c, 1, msg, &cancel).unwrap();
        let stored = get(&c, id).unwrap().unwrap();
        assert_eq!(stored.description, provider.description);
        assert_eq!(stored.status.as_deref(), Some("CONFIRMED"));
        assert_eq!(stored.attendees.len(), 1);
        assert_eq!(sync_row_for(&c, id).unwrap().unwrap().sequence, 0);
        assert_eq!(uid_and_sequence(&c, id).unwrap().unwrap().1, 5);

        cancel.sequence = 5;
        upsert(&c, 1, msg, &cancel).unwrap();
        upsert(&c, 1, msg, &mail).unwrap();
        assert_eq!(
            get(&c, id).unwrap().unwrap().status.as_deref(),
            Some("CANCELLED")
        );
        mail.sequence = 6;
        upsert(&c, 1, msg, &mail).unwrap();
        let restored = get(&c, id).unwrap().unwrap();
        assert_eq!(restored.description, provider.description);
        assert_eq!(restored.status.as_deref(), Some("CONFIRMED"));
        assert_eq!(restored.calendar_id, Some(calendar));

        // Replaying a cached server snapshot cannot revive this cancellation.
        // An actual provider change can, even when it has no schedule sequence.
        cancel.sequence = 7;
        upsert(&c, 1, msg, &cancel).unwrap();
        upsert_remote(
            &c,
            1,
            calendar,
            "/meeting",
            "v2",
            "server original",
            &provider,
        )
        .unwrap();
        assert_eq!(
            get(&c, id).unwrap().unwrap().status.as_deref(),
            Some("CANCELLED")
        );
        upsert_remote(
            &c,
            1,
            calendar,
            "/meeting",
            "v3",
            "server update",
            &provider,
        )
        .unwrap();
        upsert(&c, 1, msg, &cancel).unwrap();
        assert_eq!(
            get(&c, id).unwrap().unwrap().status.as_deref(),
            Some("CONFIRMED")
        );
    }

    #[test]
    fn separately_mailed_exceptions_preserve_siblings_and_versions_after_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("calendar.sqlite");
        let mut c = Connection::open(&path).unwrap();
        crate::db::migrations::run(&mut c).unwrap();
        testutil::seed_account(&c);
        let (_, msg) = testutil::seed_message(&c, "alice@test.dev", "Daily planning", false);
        let parse = |method: &str, sequence: i64, lines: &str| {
            let raw = format!(
                "BEGIN:VCALENDAR\r\nMETHOD:{method}\r\nBEGIN:VEVENT\r\nUID:planning@test\r\nSEQUENCE:{sequence}\r\n{lines}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
            );
            crate::calendar::parse_ics_guarded(&raw).pop().unwrap()
        };
        let master = parse(
            "REQUEST",
            2,
            "DTSTART:20261201T090000Z\r\nDTEND:20261201T093000Z\r\nRRULE:FREQ=DAILY;COUNT=4",
        );
        let second = "RECURRENCE-ID:20261202T090000Z";
        let move_to = |sequence: i64, hour: &str| {
            parse(
                "REQUEST",
                sequence,
                &format!("{second}\r\nDTSTART:20261202T{hour}0000Z"),
            )
        };
        // Backfill received the moved occurrence before the series itself.
        upsert(&c, 1, msg, &move_to(3, "11")).unwrap();
        upsert(&c, 1, msg, &master).unwrap();
        let starts = |conn: &Connection| {
            let end = master.starts_at_ms + 4 * 86_400_000;
            let masters = recurring_masters(conn, end).unwrap();
            assert_eq!(masters.len(), 1);
            crate::caldav::rrule::expand(&masters[0], master.starts_at_ms, end)
                .unwrap()
                .into_iter()
                .map(|occ| (occ.start - master.starts_at_ms) / 3_600_000)
                .collect::<Vec<_>>()
        };
        assert_eq!(starts(&c), [0, 26, 48, 72]);
        upsert(&c, 1, msg, &parse("CANCEL", 2, second)).unwrap();
        assert_eq!(starts(&c), [0, 26, 48, 72]);
        // One cancellation with no DTSTART, then an equal-version replay.
        upsert(&c, 1, msg, &parse("CANCEL", 3, second)).unwrap();
        upsert(&c, 1, msg, &move_to(3, "11")).unwrap();
        drop(c);
        let c = Connection::open(path).unwrap();
        assert_eq!(starts(&c), [0, 48, 72]);
        // A newer update restores only that occurrence.
        upsert(&c, 1, msg, &move_to(4, "12")).unwrap();
        assert_eq!(starts(&c), [0, 27, 48, 72]);
    }

    #[test]
    fn range_includes_an_event_without_an_end_for_its_displayed_half_hour() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let (_, msg) = testutil::seed_message(&c, "alice@test.dev", "Overnight", false);
        let mut event = sample_ics_event();
        event.starts_at_ms = 86_400_000 - 10 * 60_000;
        event.ends_at_ms = None;
        upsert(&c, 1, msg, &event).unwrap();
        let id = for_message(&c, msg).unwrap()[0].id;
        assert_eq!(list_range(&c, 86_400_000, 90_000_000).unwrap()[0].id, id);
        assert!(
            list_range(&c, event.starts_at_ms + 30 * 60_000, 90_000_000)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn deleted_mail_invite_stays_deleted_across_reparse() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let (_t, msg) = testutil::seed_message(&c, "alice@test.dev", "Ghost", false);

        upsert(&c, 1, msg, &sample_ics_event()).unwrap();
        let id = for_message(&c, msg).unwrap()[0].id;
        mark_deleted(&c, id).unwrap();

        // Terminal tombstone: hidden from the push (which would purge it)…
        assert!(dirty_rows(&c, 1).unwrap().is_empty());
        // …and a re-parse of the archived invite does not resurrect it.
        upsert(&c, 1, msg, &sample_ics_event()).unwrap();
        assert!(list_range(&c, 0, i64::MAX / 2).unwrap().is_empty());
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM calendar_events", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn delete_by_href_cascades_to_occurrences_via_series_master() {
        // Microsoft Graph expands a recurring series into per-occurrence rows
        // (see graphcal.rs) and never stores the series master itself. When
        // the whole series is deleted, Graph's delta sends a single @removed
        // item for the master's id - which must cascade to every occurrence
        // that recorded it as their series_master_id.
        let c = testutil::conn();
        testutil::seed_account(&c);
        let cal = seed_calendar(&c);

        let mut day = sample_ics_event();
        day.uid = "occ-1@graph".into();
        upsert_remote(&c, 1, cal, "occ-1", "\"e1\"", "", &day).unwrap();
        let mut day2 = sample_ics_event();
        day2.uid = "occ-2@graph".into();
        upsert_remote(&c, 1, cal, "occ-2", "\"e1\"", "", &day2).unwrap();
        set_series_master(&c, cal, "occ-1", "series-master-1").unwrap();
        set_series_master(&c, cal, "occ-2", "series-master-1").unwrap();

        assert_eq!(list_range(&c, 0, i64::MAX / 2).unwrap().len(), 2);

        // The removed delta item carries the series master's id, not either
        // occurrence's own id.
        delete_by_href(&c, cal, "series-master-1").unwrap();

        assert!(list_range(&c, 0, i64::MAX / 2).unwrap().is_empty());
    }

    #[test]
    fn server_deletion_tombstones_mail_backed_row() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let (_t, msg) = testutil::seed_message(&c, "alice@test.dev", "Weekly", false);
        let cal = seed_calendar(&c);

        // Invite email lands first, then the CalDAV pull adopts the row.
        upsert(&c, 1, msg, &sample_ics_event()).unwrap();
        upsert_remote(
            &c,
            1,
            cal,
            "/cal/evt-1.ics",
            "\"e1\"",
            "ICS",
            &sample_ics_event(),
        )
        .unwrap();
        let id = for_message(&c, msg).unwrap()[0].id;

        // Event deleted on the server: keep a terminal tombstone.
        delete_by_href(&c, cal, "/cal/evt-1.ics").unwrap();
        let row = sync_row_for(&c, id).unwrap().unwrap();
        assert!(row.deleted);
        assert_eq!(row.event.calendar_id, None);
        assert!(list_range(&c, 0, i64::MAX / 2).unwrap().is_empty());

        // Re-parsing the archived invite does not bring it back.
        upsert(&c, 1, msg, &sample_ics_event()).unwrap();
        assert!(list_range(&c, 0, i64::MAX / 2).unwrap().is_empty());

        // But if the server has the event again, the server wins.
        upsert_remote(
            &c,
            1,
            cal,
            "/cal/evt-1.ics",
            "\"e2\"",
            "ICS",
            &sample_ics_event(),
        )
        .unwrap();
        let ev = get(&c, id).unwrap().unwrap();
        assert_eq!(ev.calendar_id, Some(cal));
        assert_eq!(list_range(&c, 0, i64::MAX / 2).unwrap().len(), 1);

        // Rows without a mail source are simply purged on server deletion.
        let mut pure = sample_ics_event();
        pure.uid = "srv-only@test".into();
        upsert_remote(&c, 1, cal, "/cal/srv.ics", "\"e1\"", "ICS", &pure).unwrap();
        delete_by_href(&c, cal, "/cal/srv.ics").unwrap();
        let n: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM calendar_events WHERE ical_uid = 'srv-only@test'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn upsert_remote_adopts_mail_invite_row_by_uid() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let (_t, msg) = testutil::seed_message(&c, "alice@test.dev", "Sync", false);
        upsert(&c, 1, msg, &sample_ics_event()).unwrap();
        let cal = seed_calendar(&c);

        upsert_remote(
            &c,
            1,
            cal,
            "/cal/evt-1.ics",
            "\"e1\"",
            "ICS",
            &sample_ics_event(),
        )
        .unwrap();
        // Still one row, now carrying CalDAV identity.
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM calendar_events", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        let ev = &for_message(&c, msg).unwrap()[0];
        assert_eq!(ev.calendar_id, Some(cal));
    }

    #[test]
    fn turned_off_calendars_leave_the_grid_and_reminders() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        c.execute_batch(
            "INSERT INTO calendars (id, account_id, url) VALUES (1, 1, 'https://cal/on/'),
                                                               (2, 1, 'https://cal/off/');
             INSERT INTO calendar_events (account_id, calendar_id, ical_uid, starts_at, rrule) VALUES
                (1, NULL, 'local', 1000, NULL),
                (1, 1, 'on', 1000, NULL), (1, 1, 'on-weekly', 1000, 'FREQ=WEEKLY'),
                (1, 2, 'off', 1000, NULL), (1, 2, 'off-weekly', 1000, 'FREQ=WEEKLY');",
        )
        .unwrap();
        let counts = || {
            (
                list_range(&c, 0, 2000).unwrap().len(),
                recurring_masters(&c, 2000).unwrap().len(),
                upcoming_for_notify(&c, 0, 2000).unwrap().len(),
            )
        };
        assert_eq!(counts(), (5, 2, 3));

        crate::db::repo::caldav::set_calendar_enabled(&c, 2, false).unwrap();
        assert_eq!(counts(), (3, 1, 2));

        crate::db::repo::caldav::set_calendar_enabled(&c, 2, true).unwrap();
        assert_eq!(counts(), (5, 2, 3));
    }

    #[test]
    fn notify_window_and_gate() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let id = insert_local(
            &c,
            1,
            None,
            "n1@comail",
            "Standup",
            None,
            None,
            None,
            "me@test.dev",
            &[],
            100_000,
            101_000,
            false,
        )
        .unwrap();
        // Outside the window.
        assert!(upcoming_for_notify(&c, 0, 10_000).unwrap().is_empty());
        // Inside the window.
        assert_eq!(upcoming_for_notify(&c, 95_000, 10_000).unwrap().len(), 1);
        set_notified(&c, id, 100_000).unwrap();
        assert!(upcoming_for_notify(&c, 95_000, 10_000).unwrap().is_empty());
        // Declined events never notify.
        let id2 = insert_local(
            &c,
            1,
            None,
            "n2@comail",
            "Skip",
            None,
            None,
            None,
            "me@test.dev",
            &[],
            100_000,
            101_000,
            false,
        )
        .unwrap();
        set_rsvp(&c, id2, "DECLINED").unwrap();
        assert!(upcoming_for_notify(&c, 95_000, 10_000).unwrap().is_empty());
    }
}
