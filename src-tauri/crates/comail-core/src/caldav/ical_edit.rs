//! CalDAV PUT replaces an entire resource. Keep the server's content lines and
//! edit only properties of the matching master VEVENT that changed locally.

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

use crate::calendar::{
    calendar_address, escape, fmt_utc, fold, parse_ics, property_parts, split_prop,
};
use crate::db::repo::calendar::SyncRow;
use crate::error::Result;
use crate::models::{UpdateEventArgs, now_ms};

struct Line<'a> {
    raw: &'a str,
    text: Cow<'a, str>,
}

fn content_lines(raw: &str) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    let mut start = 0;
    for end in raw
        .match_indices('\n')
        .map(|(i, _)| i + 1)
        .chain([raw.len()])
    {
        if start == end || raw[end..].starts_with([' ', '\t']) {
            continue;
        }
        let block = &raw[start..end];
        let mut physical = block.lines();
        let mut text = Cow::Borrowed(physical.next().unwrap_or_default());
        for continuation in physical {
            text.to_mut().push_str(&continuation[1..]);
        }
        lines.push(Line { raw: block, text });
        start = end;
    }
    lines
}

#[derive(Default)]
struct Event {
    uid: Option<String>,
    is_override: bool,
    fields: Vec<usize>,
    end: usize,
}

struct Document {
    events: Vec<Event>,
    method: Option<usize>,
}

fn parse_document(lines: &[Line<'_>]) -> Result<Document> {
    let mut stack: Vec<&str> = Vec::new();
    let mut events = Vec::new();
    let mut event = Event::default();
    let mut calendar = false;
    let mut method = None;
    let mut non_event = false;
    let invalid = || super::err("incomplete or ambiguous calendar resource");
    for (i, line) in lines.iter().enumerate() {
        if line.text.is_empty() {
            continue;
        }
        let (left, value) = property_parts(&line.text).ok_or_else(invalid)?;
        let name = left.split(';').next().unwrap_or(left);
        if name.eq_ignore_ascii_case("BEGIN") {
            if stack.is_empty() {
                if calendar || !value.eq_ignore_ascii_case("VCALENDAR") {
                    return Err(invalid());
                }
                calendar = true;
            } else if stack.len() == 1
                && ["VTODO", "VJOURNAL", "VFREEBUSY"]
                    .iter()
                    .any(|v| value.eq_ignore_ascii_case(v))
            {
                non_event = true;
            }
            stack.push(value);
        } else if name.eq_ignore_ascii_case("END") {
            if !stack
                .pop()
                .is_some_and(|open| open.eq_ignore_ascii_case(value))
            {
                return Err(invalid());
            }
            if stack.len() == 1 && value.eq_ignore_ascii_case("VEVENT") {
                if event.uid.is_none() {
                    return Err(invalid());
                }
                event.end = i;
                events.push(std::mem::take(&mut event));
            }
        } else if stack.len() == 1 && name.eq_ignore_ascii_case("METHOD") {
            method = Some(i);
        } else if stack.is_empty() {
            return Err(invalid());
        } else if stack.len() == 2 && stack[1].eq_ignore_ascii_case("VEVENT") {
            event.fields.push(i);
            if name.eq_ignore_ascii_case("UID") {
                if value.trim().is_empty() || event.uid.replace(value.trim().to_owned()).is_some() {
                    return Err(invalid());
                }
            } else if name.eq_ignore_ascii_case("RECURRENCE-ID") {
                event.is_override = true;
            }
        }
    }
    if !calendar || !stack.is_empty() || (events.is_empty() && !non_event) {
        return Err(invalid());
    }
    Ok(Document { events, method })
}

/// A pull can cache one UID per resource. An exception-only resource is valid.
pub(crate) fn resource_identity(raw: &str) -> Result<Option<(String, usize)>> {
    let events = parse_document(&content_lines(raw))?.events;
    let Some(first) = events.first() else {
        return Ok(None);
    };
    if events.iter().any(|e| e.uid != first.uid)
        || events.iter().filter(|e| !e.is_override).count() > 1
    {
        return Err(super::err(
            "calendar resource contains ambiguous event identities",
        ));
    }
    Ok(first.uid.clone().map(|uid| (uid, events.len())))
}

/// Readback can prove an earlier PUT after its acknowledgement was lost.
/// Allow line folding and the regenerated master DTSTAMP value to differ.
pub(super) fn matches_put(sent: &str, fetched: &str, uid: &str) -> bool {
    if sent == fetched {
        return true;
    }
    fn without_stamp_value<'a>(
        lines: &'a [Line<'_>],
        uid: &str,
    ) -> Option<(&'a str, Vec<&'a str>)> {
        let doc = parse_document(lines).ok()?;
        let master = doc
            .events
            .iter()
            .find(|event| !event.is_override && event.uid.as_deref() == Some(uid))?;
        let mut stamps = master.fields.iter().copied().filter_map(|i| {
            let (header, value) = property_parts(&lines[i].text)?;
            let name = header.split(';').next()?;
            (name.eq_ignore_ascii_case("DTSTAMP")
                && chrono::NaiveDateTime::parse_from_str(value, "%Y%m%dT%H%M%SZ").is_ok())
            .then_some((i, header))
        });
        let (stamp, header) = stamps.next()?;
        if stamps.next().is_some() {
            return None;
        }
        Some((
            header,
            lines
                .iter()
                .enumerate()
                .filter_map(|(i, line)| (i != stamp).then_some(line.text.as_ref()))
                .collect(),
        ))
    }

    let sent_lines = content_lines(sent);
    let fetched_lines = content_lines(fetched);
    without_stamp_value(&sent_lines, uid)
        .zip(without_stamp_value(&fetched_lines, uid))
        .is_some_and(|(sent, fetched)| sent == fetched)
}

/// Keep every exception linked to its master in a detached conflict copy.
pub(super) fn rename_uid(raw: &str, old: &str, new: &str) -> Result<String> {
    let lines = content_lines(raw);
    let events = parse_document(&lines)?.events;
    if new.contains(['\r', '\n']) || !events.iter().any(|ev| ev.uid.as_deref() == Some(old)) {
        return Err(super::err("invalid conflict event identity"));
    }
    let mut out = String::new();
    let identifiers: std::collections::HashSet<_> = events
        .iter()
        .filter(|ev| ev.uid.as_deref() == Some(old))
        .flat_map(|ev| ev.fields.iter().copied())
        .filter(|&i| {
            lines[i]
                .text
                .split([';', ':'])
                .next()
                .is_some_and(|key| key.eq_ignore_ascii_case("UID"))
        })
        .collect();
    for (i, line) in lines.iter().enumerate() {
        if identifiers.contains(&i) {
            let (left, _) = property_parts(&line.text).unwrap();
            fold(&format!("{left}:{new}"), &mut out);
        } else {
            for physical in line.raw.lines() {
                out.push_str(physical);
                out.push_str("\r\n");
            }
        }
    }
    Ok(out)
}

struct Editor<'a> {
    lines: Vec<Line<'a>>,
    event: Event,
    replacements: HashMap<usize, Option<String>>,
    additions: Vec<String>,
}

impl Editor<'_> {
    fn fields(&self, key: &str) -> Vec<usize> {
        self.event
            .fields
            .iter()
            .copied()
            .filter(|&i| {
                self.lines[i]
                    .text
                    .split([';', ':'])
                    .next()
                    .is_some_and(|name| name.eq_ignore_ascii_case(key))
            })
            .collect()
    }

    // Preserve parameters (LANGUAGE, ALTREP, provider extensions) when only
    // the property's value changed. DATE/DATE-TIME changes supply a new name.
    fn replace(&mut self, key: &str, left: Option<&str>, value: Option<&str>) -> Result<()> {
        let fields = self.fields(key);
        if fields.len() > 1 {
            return Err(super::err(format!(
                "cannot safely edit multiple {key} properties"
            )));
        }
        if let Some(&i) = fields.first() {
            let (old_left, _) = property_parts(&self.lines[i].text).unwrap();
            self.replacements.insert(
                i,
                value.map(|v| format!("{}:{v}", left.unwrap_or(old_left))),
            );
        } else if let Some(v) = value {
            self.additions.push(format!("{}:{v}", left.unwrap_or(key)));
        }
        Ok(())
    }

    fn set_time(&mut self, key: &str, ms: i64, all_day: bool, raw: &str) -> Result<()> {
        if all_day {
            return self.replace(
                key,
                Some(&format!("{key};VALUE=DATE")),
                Some(&crate::calendar::fmt_local_date(ms)),
            );
        }
        let template = self
            .fields(key)
            .first()
            .copied()
            .or_else(|| self.fields("DTSTART").first().copied());
        if let Some(i) = template {
            let (_, params, old) = split_prop(&self.lines[i].text).unwrap();
            if let Some((_, zone)) = params.iter().find(|(name, _)| name == "TZID") {
                let wall = crate::calendar::wall_time_in_zone(ms, zone, raw).ok_or_else(|| {
                    super::err(format!(
                        "cannot reschedule an event in unknown time zone {zone}"
                    ))
                })?;
                let (left, _) = property_parts(&self.lines[i].text).unwrap();
                let params = left.split_once(';').map(|(_, p)| p).unwrap_or_default();
                return self.replace(
                    key,
                    Some(&format!("{key};{params}")),
                    Some(&wall.format("%Y%m%dT%H%M%S").to_string()),
                );
            }
            if old.contains('T') && !old.ends_with('Z') {
                let dt = chrono::DateTime::from_timestamp_millis(ms)
                    .ok_or_else(|| super::err("invalid event time"))?
                    .with_timezone(&chrono::Local);
                return self.replace(key, None, Some(&dt.format("%Y%m%dT%H%M%S").to_string()));
            }
        }
        self.replace(key, Some(key), Some(&fmt_utc(ms)))
    }

    fn set_attendees(&mut self, row: &SyncRow, self_email: Option<&str>, rsvp_only: bool) {
        let desired: HashSet<_> = row
            .event
            .attendees
            .iter()
            .map(|a| calendar_address(&a.email).to_ascii_lowercase())
            .collect();
        let mut retained = HashSet::new();
        for i in self.fields("ATTENDEE") {
            let (_, params, value) = split_prop(&self.lines[i].text).unwrap();
            let address = calendar_address(&value);
            let normalized = address.to_ascii_lowercase();
            if !rsvp_only && !desired.contains(&normalized) {
                self.replacements.insert(i, None);
                continue;
            }
            retained.insert(normalized);
            if self_email.is_some_and(|me| me.eq_ignore_ascii_case(address))
                && let Some(status) = &row.event.rsvp_status
                && !params
                    .iter()
                    .any(|(k, v)| k == "PARTSTAT" && v.eq_ignore_ascii_case(status))
            {
                let (left, _) = property_parts(&self.lines[i].text).unwrap();
                let mut quoted = false;
                let mut keep = left
                    .split(|c| {
                        if c == '"' {
                            quoted = !quoted;
                        }
                        c == ';' && !quoted
                    })
                    .filter(|p| {
                        !p.split_once('=')
                            .is_some_and(|(k, _)| k.eq_ignore_ascii_case("PARTSTAT"))
                    });
                let mut left = keep.next().unwrap().to_owned();
                for p in keep {
                    left.push(';');
                    left.push_str(p);
                }
                self.replacements
                    .insert(i, Some(format!("{left};PARTSTAT={status}:{value}")));
            }
        }
        if rsvp_only {
            return;
        }
        for attendee in &row.event.attendees {
            if retained.insert(calendar_address(&attendee.email).to_ascii_lowercase()) {
                let status = attendee.partstat.as_deref().unwrap_or("NEEDS-ACTION");
                self.additions.push(format!(
                    "ATTENDEE;PARTSTAT={status}:mailto:{}",
                    attendee.email
                ));
            }
        }
    }

    fn finish(&self) -> Result<String> {
        if self
            .replacements
            .values()
            .flatten()
            .chain(&self.additions)
            .any(|s| s.contains(['\r', '\n']))
        {
            return Err(super::err("invalid newline in event property"));
        }
        let mut result = String::new();
        for (i, line) in self.lines.iter().enumerate() {
            if i == self.event.end {
                for addition in &self.additions {
                    fold(addition, &mut result);
                }
            }
            match self.replacements.get(&i) {
                Some(Some(replacement)) => fold(replacement, &mut result),
                Some(None) => {}
                None => {
                    for physical in line.raw.lines() {
                        result.push_str(physical);
                        result.push_str("\r\n");
                    }
                }
            }
        }
        Ok(result)
    }
}

fn select_event(
    document: &Document,
    raw: &str,
    uid: &str,
) -> Result<(usize, crate::calendar::IcsEvent)> {
    let mut parsed = std::panic::catch_unwind(|| parse_ics(raw))
        .map_err(|_| super::err("cannot read the original calendar resource"))?;
    if parsed.len() != document.events.len()
        || parsed.iter().zip(&document.events).any(|(ev, record)| {
            record.uid.as_ref() != Some(&ev.uid)
                || record.is_override != ev.recurrence_id_ms.is_some()
        })
    {
        return Err(super::err(
            "cannot read every event in the original calendar resource",
        ));
    }
    let single_event = document.events.len() == 1;
    let mut candidates = document
        .events
        .iter()
        .enumerate()
        .filter(|(_, e)| e.uid.as_deref() == Some(uid) && (!e.is_override || single_event));
    let (index, _) = candidates
        .next()
        .ok_or_else(|| super::err("calendar resource has no unambiguous matching event"))?;
    if candidates.next().is_some() {
        return Err(super::err(
            "calendar resource has multiple matching master events",
        ));
    }
    Ok((index, parsed.swap_remove(index)))
}

pub(crate) fn original_event(raw: &str, uid: &str) -> Result<crate::calendar::IcsEvent> {
    let document = parse_document(&content_lines(raw))?;
    select_event(&document, raw, uid).map(|(_, event)| event)
}

/// Old caches could present an alarm's description or a timezone interpreted
/// in the computer's locale. When a user leaves a displayed field untouched,
/// keep the provider's field in both the update invitation and stored event.
pub(crate) fn preserve_untouched_fields(args: &mut UpdateEventArgs, row: &SyncRow) {
    let Some(raw) = row.ical_raw.as_deref() else {
        return;
    };
    if !raw
        .trim_start()
        .get(..15)
        .is_some_and(|s| s.eq_ignore_ascii_case("BEGIN:VCALENDAR"))
    {
        return;
    }
    let Ok(original) = original_event(raw, &row.ical_uid) else {
        return;
    };
    // Another local edit is pending. Its fields take precedence.
    if original.sequence != row.sequence {
        return;
    }
    let cached = &row.event;
    if Some(args.summary.as_str()) == cached.summary.as_deref()
        && let Some(summary) = original.summary
    {
        args.summary = summary;
    }
    for (given, previous, original) in [
        (
            &mut args.description,
            &cached.description,
            original.description,
        ),
        (&mut args.location, &cached.location, original.location),
        (&mut args.join_url, &cached.join_url, original.join_url),
    ] {
        if given == previous {
            *given = original;
        }
    }
    // A legacy row lacking DTEND showed a 30-minute placeholder.
    let cached_end = cached
        .ends_at
        .or_else(|| cached.starts_at.checked_add(1_800_000));
    if args.starts_at == cached.starts_at && args.all_day == cached.all_day {
        args.starts_at = original.starts_at_ms;
        if Some(args.ends_at) == cached_end
            && let Some(end) = original.ends_at_ms
        {
            args.ends_at = end;
        }
    }
    args.attendees.retain_mut(|a| {
        let address = calendar_address(&a.email);
        let previously_shown = cached
            .attendees
            .iter()
            .any(|c| calendar_address(&c.email).eq_ignore_ascii_case(address));
        if previously_shown {
            let Some(person) = original
                .attendees
                .iter()
                .find(|c| c.email.eq_ignore_ascii_case(address))
            else {
                return false;
            };
            a.email = person.email.clone();
        }
        true
    });
}

pub(super) fn edit(raw: &str, row: &SyncRow, self_email: Option<&str>) -> Result<String> {
    let lines = content_lines(raw);
    let mut document = parse_document(&lines)?;
    let (index, original) = select_event(&document, raw, &row.ical_uid)?;
    let event = document.events.swap_remove(index);
    let mut editor = Editor {
        lines,
        event,
        replacements: document.method.into_iter().map(|i| (i, None)).collect(),
        additions: Vec::new(),
    };
    let ev = &row.event;
    if row.sequence == original.sequence {
        editor.set_attendees(row, self_email, true);
        return editor.finish();
    }
    for (key, old, new) in [
        ("SUMMARY", &original.summary, &ev.summary),
        ("LOCATION", &original.location, &ev.location),
        ("DESCRIPTION", &original.description, &ev.description),
    ] {
        if old != new {
            editor.replace(key, None, new.as_deref().map(escape).as_deref())?;
        }
    }
    if original.join_url != ev.join_url {
        let key = if editor.fields("URL").is_empty()
            && !editor.fields("X-GOOGLE-CONFERENCE").is_empty()
        {
            "X-GOOGLE-CONFERENCE"
        } else {
            "URL"
        };
        editor.replace(key, None, ev.join_url.as_deref())?;
    }
    let start_changed = ev.starts_at != original.starts_at_ms || original.all_day != ev.all_day;
    if start_changed {
        editor.set_time("DTSTART", ev.starts_at, ev.all_day, raw)?;
    }
    // A DURATION follows DTSTART; DTEND is a fixed instant. After moving the
    // start, compare against the end the existing document would now produce.
    let inferred_end = if start_changed && !editor.fields("DURATION").is_empty() {
        original_event(&editor.finish()?, &row.ical_uid)?.ends_at_ms
    } else {
        original.ends_at_ms
    };
    if ev.ends_at != inferred_end || original.all_day != ev.all_day {
        if let Some(end) = ev.ends_at {
            // Older cached events without DTEND were shown with a 30 minute
            // placeholder. An unchanged placeholder must not replace DURATION.
            let unchanged_placeholder = original.ends_at_ms.is_none()
                && original.all_day == ev.all_day
                && end.checked_sub(ev.starts_at)
                    == Some(if ev.all_day { 86_400_000 } else { 1_800_000 });
            if !unchanged_placeholder {
                editor.replace("DURATION", None, None)?;
                editor.set_time("DTEND", end, ev.all_day, raw)?;
            }
        }
    }
    if row.sequence != original.sequence {
        editor.replace("SEQUENCE", None, Some(&row.sequence.to_string()))?;
    }
    editor.replace("DTSTAMP", None, Some(&fmt_utc(now_ms())))?;
    editor.set_attendees(row, self_email, false);
    editor.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db::{repo, testutil},
        models::{Address, EventAttendee},
    };

    const RICH: &str = concat!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-SERVER:untouched\r\n",
        "BEGIN:VEVENT\r\nUID:meeting\r\nRECURRENCE-ID:20270314T120000Z\r\n",
        "DTSTART:20270314T130000Z\r\nSUMMARY:Moved\r\nEND:VEVENT\r\n",
        "BEGIN:VEVENT\r\nUID:meeting\r\nSEQUENCE:3\r\n",
        "SUMMARY;LANGUAGE=en:Original\r\nDESCRIPTION:Full meeting notes\r\n",
        "DTSTART;TZID=America/New_York:20270313T090000\r\nDURATION:P1DT30M\r\n",
        "ATTENDEE;CN=\"Doe: Jay; III\";ROLE=CHAIR;PARTSTAT=TENTATIVE:MAILTO:me@test.dev\r\n",
        "ATTENDEE;CN=Peer;ROLE=REQ-PARTICIPANT:mailto:peer@test.dev\r\n",
        "RRULE:FREQ=WEEKLY;COUNT=9\r\nRDATE:20270401T140000Z\r\n",
        "ATTACH;FMTTYPE=image/png;ENCODING=BASE64;VALUE=BINARY:YWJj\r\n ZGVm\r\n",
        "BEGIN:VALARM\r\nDESCRIPTION:Alarm text\r\nACTION:DISPLAY\r\n",
        "ATTENDEE:mailto:alarm@test.dev\r\nTRIGGER:-PT10M\r\nEND:VALARM\r\n",
        "END:VEVENT\r\nEND:VCALENDAR\r\n"
    );

    fn saved(raw: &str) -> SyncRow {
        let c = testutil::conn();
        testutil::seed_account(&c);
        let cal = repo::caldav::upsert_calendar(&c, 1, "/calendar/", None, None, false).unwrap();
        let ev = parse_ics(raw)
            .into_iter()
            .find(|ev| ev.uid == "meeting" && ev.recurrence_id_ms.is_none())
            .unwrap();
        repo::calendar::upsert_remote(&c, 1, cal, "/calendar/m.ics", "e1", raw, &ev).unwrap();
        let id = c
            .query_row("SELECT id FROM calendar_events", [], |row| row.get(0))
            .unwrap();
        repo::calendar::sync_row_for(&c, id).unwrap().unwrap()
    }

    #[test]
    fn title_edit_changes_only_the_matching_master_and_revision() {
        let extra = "BEGIN:VEVENT\r\nUID:other\r\nDTSTART:20271109T010000Z\r\nSUMMARY:Other meeting\r\nEND:VEVENT\r\n";
        let raw = RICH.replace("END:VCALENDAR", &format!("{extra}END:VCALENDAR"));
        let mut row = saved(&raw);
        assert_eq!(row.event.description.as_deref(), Some("Full meeting notes"));
        assert_eq!(row.event.attendees.len(), 2);
        // A nominal day across spring-forward is 23 elapsed hours.
        assert_eq!(
            row.event.ends_at.unwrap() - row.event.starts_at,
            23 * 3_600_000 + 1_800_000
        );
        row.event.summary = Some("Changed".into());
        row.sequence += 1;
        let body = edit(&raw, &row, None).unwrap();
        let without_stamp: String = body
            .split_inclusive('\n')
            .filter(|s| !s.starts_with("DTSTAMP:"))
            .collect();
        assert_eq!(
            without_stamp,
            raw.replace("SEQUENCE:3", "SEQUENCE:4")
                .replace("LANGUAGE=en:Original", "LANGUAGE=en:Changed")
        );
        let renamed = rename_uid(&body, "meeting", "copy").unwrap();
        assert_eq!(renamed, body.replace("UID:meeting\r\n", "UID:copy\r\n"));
        assert!(resource_identity(&raw).is_err());
        assert_eq!(
            resource_identity(RICH).unwrap(),
            Some(("meeting".into(), 2))
        );
        assert!(resource_identity(RICH.trim_end_matches("END:VCALENDAR\r\n")).is_err());
    }

    #[test]
    fn response_changes_only_own_participation_and_omits_scheduling_method() {
        let raw = RICH.replace("VERSION:2.0", "VERSION:2.0\r\nMETHOD:REQUEST");
        let mut row = saved(&raw);
        row.event.rsvp_status = Some("ACCEPTED".into());
        row.event.description = Some("Cached alarm description".into());
        let body = edit(&raw, &row, Some("ME@test.dev")).unwrap();
        let original = RICH.lines().find(|s| s.contains("ROLE=CHAIR")).unwrap();
        let mut expected_line = String::new();
        fold(
            &original.replace("TENTATIVE", "ACCEPTED"),
            &mut expected_line,
        );
        assert_eq!(
            body,
            RICH.replace(&format!("{original}\r\n"), &expected_line)
        );
    }

    #[test]
    fn rescheduling_preserves_the_timezone_and_edits_only_requested_attendees() {
        let mut row = saved(RICH);
        row.sequence += 1;
        row.event.starts_at += 3_600_000;
        row.event.ends_at = Some(row.event.starts_at + 3_600_000);
        row.event.attendees.retain(|a| a.email == "me@test.dev");
        row.event.attendees.push(EventAttendee {
            email: "new@test.dev".into(),
            name: None,
            partstat: None,
        });
        let actual = edit(RICH, &row, None).unwrap();
        assert!(actual.contains("DTSTART;TZID=America/New_York:20270313T100000"));
        assert!(actual.contains("DTEND;TZID=America/New_York:20270313T110000"));
        assert!(!actual.contains("DURATION:") && !actual.contains("mailto:peer@test.dev"));
        assert!(actual.contains("ROLE=CHAIR;PARTSTAT=TENTATIVE:MAILTO:me@test.dev"));
        assert!(actual.contains("ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:new@test.dev"));
    }

    #[test]
    fn moving_only_the_start_keeps_the_chosen_end_of_a_duration_event() {
        let mut row = saved(RICH);
        row.sequence += 1;
        row.event.starts_at += 3_600_000;
        let body = edit(RICH, &row, None).unwrap();
        assert!(!body.contains("DURATION:"));
        let projected = original_event(&body, "meeting").unwrap();
        assert_eq!(projected.starts_at_ms, row.event.starts_at);
        assert_eq!(projected.ends_at_ms, row.event.ends_at);
    }

    #[test]
    fn upgrades_keep_the_server_fields_a_legacy_editor_never_changed() {
        let mut row = saved(RICH);
        row.event.ends_at = None;
        row.event.description = Some("Alarm text".into());
        row.event.attendees.push(EventAttendee {
            email: "alarm@test.dev".into(),
            name: None,
            partstat: None,
        });
        let mut args = UpdateEventArgs {
            expected: None,
            event_id: row.event.id,
            summary: "Renamed".into(),
            location: None,
            description: row.event.description.clone(),
            join_url: None,
            starts_at: row.event.starts_at,
            ends_at: row.event.starts_at + 1_800_000,
            all_day: false,
            notify: true,
            attendees: row
                .event
                .attendees
                .iter()
                .map(|a| Address {
                    name: a.name.clone(),
                    email: a.email.clone(),
                })
                .collect(),
        };
        preserve_untouched_fields(&mut args, &row);
        assert_eq!(args.description.as_deref(), Some("Full meeting notes"));
        assert_eq!(args.ends_at - args.starts_at, 23 * 3_600_000 + 1_800_000);
        assert_eq!(args.attendees.len(), 2);
        assert_eq!(args.summary, "Renamed");
        assert!(!args.attendees.iter().any(|a| a.email == "alarm@test.dev"));
    }
}
