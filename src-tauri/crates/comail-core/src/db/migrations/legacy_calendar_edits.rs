//! Migration 043. Earlier editors could copy an alarm description, a duration
//! placeholder or a time in the computer's timezone into a queued event edit.
use crate::calendar::{IcsEvent, parse_events, parse_vtimezones, split_prop, unfold};
use crate::db::repo::calendar::{self, SyncRow};
use crate::error::Result;
use rusqlite::Connection;

fn previous_projection(raw: &str, uid: &str) -> Option<IcsEvent> {
    let lines = unfold(raw);
    let zones = parse_vtimezones(&lines);
    let previous: Vec<_> = lines
        .into_iter()
        .filter_map(|line| {
            // The former VEVENT parser treated VALARM properties as its parent's.
            if line.eq_ignore_ascii_case("BEGIN:VALARM") || line.eq_ignore_ascii_case("END:VALARM")
            {
                return None;
            }
            let (key, params, value) = split_prop(&line)?;
            if key == "DURATION" {
                return None;
            }
            if matches!(key.as_str(), "DTSTART" | "DTEND")
                && params
                    .iter()
                    .any(|(k, z)| k == "TZID" && !zones.contains_key(z))
            {
                return Some(format!("{key}:{value}"));
            }
            Some(line)
        })
        .collect();
    parse_events(&previous, &zones)
        .into_iter()
        .find(|e| e.uid == uid && e.recurrence_id_ms.is_none())
}

fn matches_discarded_value<T: PartialEq>(local: &T, previous: &T, current: &T) -> bool {
    local == previous && previous != current
}

fn ambiguous(row: &SyncRow, previous: &IcsEvent, current: &IcsEvent) -> bool {
    let local = &row.event;
    let previous_end = previous
        .ends_at_ms
        .or_else(|| previous.starts_at_ms.checked_add(1_800_000));
    matches_discarded_value(&local.summary, &previous.summary, &current.summary)
        || matches_discarded_value(
            &local.description,
            &previous.description,
            &current.description,
        )
        || matches_discarded_value(&local.location, &previous.location, &current.location)
        || matches_discarded_value(&local.join_url, &previous.join_url, &current.join_url)
        || matches_discarded_value(
            &local.starts_at,
            &previous.starts_at_ms,
            &current.starts_at_ms,
        )
        || (current.ends_at_ms.is_some()
            && matches_discarded_value(&local.ends_at, &previous_end, &current.ends_at_ms))
        || previous.attendees.iter().any(|old| {
            local
                .attendees
                .iter()
                .any(|a| a.email.eq_ignore_ascii_case(&old.email))
                && !current
                    .attendees
                    .iter()
                    .any(|a| a.email.eq_ignore_ascii_case(&old.email))
        })
}

pub(super) fn recover(conn: &Connection) -> Result<()> {
    let mut query = conn.prepare(
        "SELECT id FROM calendar_events
        WHERE dirty = 1 AND deleted = 0 AND is_local = 1 AND calendar_id IS NOT NULL
          AND caldav_href IS NOT NULL AND (ical_raw LIKE '%BEGIN:VALARM%'
               OR ical_raw LIKE '%TZID=%' OR ical_raw LIKE '%DURATION:%')",
    )?;
    let ids: Vec<i64> = query
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in ids {
        let Some(row) = calendar::sync_row_for(conn, id)? else {
            continue;
        };
        let Some(raw) = &row.ical_raw else {
            continue;
        };
        // Damaged resources stay intact and the normal guarded PUT reports the
        // problem. An RSVP alone never rewrites meeting details.
        let Ok(current) = crate::caldav::ical_edit::original_event(raw, &row.ical_uid) else {
            continue;
        };
        if current.sequence == row.sequence {
            continue;
        }
        let Some(old) = previous_projection(raw, &row.ical_uid) else {
            continue;
        };
        if !ambiguous(&row, &old, &current) {
            continue;
        }

        // Copy creation validates the complete document before any write. If
        // this event cannot be serialized, its original stays queued and the
        // same validator blocks uploading it.
        match crate::caldav::push::save_conflict_copy(conn, &row) {
            Err(crate::error::CoreError::CalDav(_)) => continue,
            other => other?,
        }
        // This migration runs on the version 43 schema, before subsequent
        // provider and mail-invitation bookkeeping columns exist.
        let attendees: Vec<_> = current
            .attendees
            .iter()
            .map(|a| crate::models::EventAttendee {
                email: a.email.clone(),
                name: a.name.clone(),
                partstat: a.partstat.clone(),
            })
            .collect();
        conn.execute(
            "UPDATE calendar_events SET dirty=0, summary=?2, description=?3, location=?4,
             organizer=?5, join_url=?6, starts_at=?7, ends_at=?8, all_day=?9, rrule=?10,
             tzid=?11, sequence=?12, status=?13, attendees_json=?14 WHERE id=?1",
            rusqlite::params![
                id,
                current.summary,
                current.description,
                current.location,
                current.organizer,
                current.join_url,
                current.starts_at_ms,
                current.ends_at_ms,
                current.all_day,
                current.rrule,
                current.tzid,
                current.sequence,
                current.status,
                serde_json::to_string(&attendees)?
            ],
        )?;
    }
    Ok(())
}
