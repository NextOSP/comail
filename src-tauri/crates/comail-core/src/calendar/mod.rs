//! Minimal iCalendar (RFC 5545) parsing and generation - enough for meeting
//! invites carried in text/calendar MIME parts: VEVENT with UID/SUMMARY/
//! DTSTART/DTEND/LOCATION/ORGANIZER/STATUS/DESCRIPTION/ATTENDEE plus the
//! calendar-level METHOD, and building REQUEST (new invite) / REPLY (RSVP)
//! calendars for outbound mail.

pub(crate) mod scheduling;

use crate::models::Address;
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, Offset, TimeZone, Utc, Weekday};
use std::collections::HashMap;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct IcsAttendee {
    pub email: String,
    pub name: Option<String>,
    /// NEEDS-ACTION | ACCEPTED | TENTATIVE | DECLINED
    pub partstat: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct IcsEvent {
    pub uid: String,
    pub method: Option<String>,
    pub summary: Option<String>,
    pub location: Option<String>,
    pub organizer: Option<String>,
    pub description: Option<String>,
    pub attendees: Vec<IcsAttendee>,
    /// Video-call link: explicit URL/X-GOOGLE-CONFERENCE property, or the
    /// first meeting-service URL found in location/description.
    pub join_url: Option<String>,
    pub sequence: i64,
    /// Raw RRULE value (e.g. "FREQ=WEEKLY;BYDAY=MO"); None = one-off event.
    pub rrule: Option<String>,
    /// Zone in which the series repeats. UTC starts use "UTC"; floating dates have no zone.
    pub tzid: Option<String>,
    pub exdates: Vec<i64>,
    /// Original recurring mail invitation, including its exceptions and custom zone.
    pub ical_raw: Option<std::sync::Arc<str>>,
    /// For recurrence overrides: the original occurrence start this VEVENT
    /// replaces (RECURRENCE-ID).
    pub recurrence_id_ms: Option<i64>,
    pub starts_at_ms: i64,
    pub ends_at_ms: Option<i64>,
    pub all_day: bool,
    pub status: Option<String>,
}

/// Unfold RFC 5545 folded lines (continuations start with space or tab).
pub(crate) fn unfold(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in text.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if (line.starts_with(' ') || line.starts_with('\t')) && !out.is_empty() {
            let cont = &line[1..];
            out.last_mut().unwrap().push_str(cont);
        } else {
            out.push(line.to_string());
        }
    }
    out
}

/// Split a content line without treating a colon inside a quoted parameter as its delimiter.
pub(crate) fn property_parts(line: &str) -> Option<(&str, &str)> {
    let mut quoted = false;
    for (i, ch) in line.char_indices() {
        match ch {
            '"' => quoted = !quoted,
            ':' if !quoted => return Some((&line[..i], &line[i + 1..])),
            _ => {}
        }
    }
    None
}

pub(crate) fn split_prop(line: &str) -> Option<(String, Vec<(String, String)>, String)> {
    let (lhs, value) = property_parts(line)?;
    // Split the name/param section on ';' outside double quotes.
    let mut parts: Vec<String> = vec![String::new()];
    let mut quoted = false;
    for ch in lhs.chars() {
        match ch {
            '"' => quoted = !quoted,
            ';' if !quoted => parts.push(String::new()),
            _ => parts.last_mut().unwrap().push(ch),
        }
    }
    let mut parts = parts.into_iter();
    let key = parts.next()?.to_ascii_uppercase();
    let params = parts
        .filter_map(|p| {
            let (k, v) = p.split_once('=')?;
            Some((k.to_ascii_uppercase(), v.trim_matches('"').to_string()))
        })
        .collect();
    Some((key, params, value.to_string()))
}

fn param<'a>(params: &'a [(String, String)], key: &str) -> Option<&'a str> {
    params
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

/// RFC 5545 DATE (`YYYYMMDD`) or DATE-TIME (`YYYYMMDDTHHMMSS[Z]`), checked
/// before chrono sees the value: chrono's `%Y` also accepts a signed year of
/// any length and skips spaces, so `-262143 0101T000000Z` from a hostile
/// invite would parse to the edge of chrono's range, where later date
/// arithmetic overflows.
fn is_ical_date_or_datetime(v: &str) -> bool {
    let b = v.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    match b.len() {
        8 => digits(0..8),
        15 | 16 => {
            digits(0..8) && b[8] == b'T' && digits(9..15) && (b.len() == 15 || b[15] == b'Z')
        }
        _ => false,
    }
}

/// Parse "20260711", "20260711T130000", "20260711T130000Z" to (ms, all_day).
/// A bare naive datetime is treated as machine-local; callers with a TZID and a
/// VTIMEZONE table use [`resolve_dt`] instead so the invite's own zone wins.
pub(crate) fn parse_dt(value: &str) -> Option<(i64, bool)> {
    let v = value.trim();
    if !is_ical_date_or_datetime(v) {
        return None;
    }
    if let Ok(d) = NaiveDate::parse_from_str(v, "%Y%m%d") {
        let dt = d.and_hms_opt(0, 0, 0)?;
        let ms = chrono::Local
            .from_local_datetime(&dt)
            .earliest()?
            .timestamp_millis();
        return Some((ms, true));
    }
    if let Some(stripped) = v.strip_suffix('Z') {
        let dt = NaiveDateTime::parse_from_str(stripped, "%Y%m%dT%H%M%S").ok()?;
        return Some((Utc.from_utc_datetime(&dt).timestamp_millis(), false));
    }
    let dt = NaiveDateTime::parse_from_str(v, "%Y%m%dT%H%M%S").ok()?;
    Some((
        chrono::Local
            .from_local_datetime(&dt)
            .earliest()?
            .timestamp_millis(),
        false,
    ))
}

/// One STANDARD/DAYLIGHT observance from a VTIMEZONE: the UTC offset it applies
/// and, for zones with DST, the yearly rule for when it takes effect.
#[derive(Debug, Clone)]
pub(crate) struct TzObservance {
    /// Offset from UTC in seconds (TZOFFSETTO). Wall clock = UTC + this.
    offset_to: i32,
    /// Transition month (BYMONTH), 1-12. None for a fixed, ruleless observance.
    month: Option<u32>,
    /// Nth weekday of the month (BYDAY): 1..=5, or -1 for "last".
    nth: i32,
    weekday: Option<Weekday>,
    /// Seconds past midnight the switch happens (from the observance DTSTART).
    time_sec: u32,
}

/// The two ASCII digits at byte offset `at` as a number. None when the input
/// is too short or holds anything else there; working on bytes means a
/// multi-byte character in hostile input can never split a slice mid-char.
fn two_digits(s: &str, at: usize) -> Option<u32> {
    match *s.as_bytes().get(at..at.checked_add(2)?)? {
        [a @ b'0'..=b'9', b @ b'0'..=b'9'] => Some(u32::from(a - b'0') * 10 + u32::from(b - b'0')),
        _ => None,
    }
}

/// Parse "+0700" / "-0430" (±HHMM) to an offset in seconds.
fn parse_offset(v: &str) -> Option<i32> {
    let v = v.trim();
    let (sign, rest) = match v.strip_prefix('-') {
        Some(r) => (-1, r),
        None => (1, v.strip_prefix('+').unwrap_or(v)),
    };
    let h = two_digits(rest, 0)? as i32;
    let m = two_digits(rest, 2)? as i32;
    Some(sign * (h * 3600 + m * 60))
}

/// Parse a BYDAY token like "2SU" or "-1SU" into (nth, weekday). A month
/// holds at most five of any weekday, so other ordinals are rejected.
fn parse_byday(v: &str) -> Option<(i32, Weekday)> {
    let v = v.trim();
    let (num, day) = v.split_at_checked(v.len().checked_sub(2)?)?;
    let weekday = match day.to_ascii_uppercase().as_str() {
        "SU" => Weekday::Sun,
        "MO" => Weekday::Mon,
        "TU" => Weekday::Tue,
        "WE" => Weekday::Wed,
        "TH" => Weekday::Thu,
        "FR" => Weekday::Fri,
        "SA" => Weekday::Sat,
        _ => return None,
    };
    let nth = if num.is_empty() { 1 } else { num.parse().ok()? };
    ((-5..=5).contains(&nth) && nth != 0).then_some((nth, weekday))
}

/// Date of the nth `weekday` in `year`/`month` (nth = -1 means the last one).
fn nth_weekday(year: i32, month: u32, weekday: Weekday, nth: i32) -> Option<NaiveDate> {
    // Validates year/month first, so the `+ 1`s below cannot overflow.
    let first = NaiveDate::from_ymd_opt(year, month, 1)?;
    if nth < 0 {
        // Walk back from the last day of the month.
        let first_next = if month == 12 {
            NaiveDate::from_ymd_opt(year + 1, 1, 1)?
        } else {
            NaiveDate::from_ymd_opt(year, month + 1, 1)?
        };
        let mut d = first_next.pred_opt()?;
        while d.weekday() != weekday {
            d = d.pred_opt()?;
        }
        return Some(d);
    }
    let shift = (7 + weekday.num_days_from_sunday() as i64
        - first.weekday().num_days_from_sunday() as i64)
        % 7;
    let day = 1 + shift + (nth as i64 - 1) * 7;
    NaiveDate::from_ymd_opt(year, month, u32::try_from(day).ok()?)
}

/// Collect VTIMEZONE definitions into TZID -> observances. Uses the offsets the
/// invite carries in-band, so we never need a Windows/IANA zone-name table.
pub(crate) fn parse_vtimezones(lines: &[String]) -> HashMap<String, Vec<TzObservance>> {
    let mut map: HashMap<String, Vec<TzObservance>> = HashMap::new();
    // Most calendar files use UTC or IANA names without embedded zone
    // definitions. Avoid parsing every property twice when none is present.
    if !lines.iter().any(|line| {
        line.rsplit(':')
            .next()
            .is_some_and(|v| v.eq_ignore_ascii_case("VTIMEZONE"))
    }) {
        return map;
    }
    let mut tzid: Option<String> = None;
    let mut in_sub = false;
    let mut cur: Option<TzObservance> = None;

    for line in lines {
        let Some((key, _params, value)) = split_prop(line) else {
            continue;
        };
        match key.as_str() {
            "BEGIN" if value.eq_ignore_ascii_case("VTIMEZONE") => tzid = Some(String::new()),
            "END" if value.eq_ignore_ascii_case("VTIMEZONE") => tzid = None,
            "TZID" if tzid.is_some() && !in_sub => tzid = Some(value.trim().to_string()),
            "BEGIN"
                if value.eq_ignore_ascii_case("STANDARD")
                    || value.eq_ignore_ascii_case("DAYLIGHT") =>
            {
                in_sub = true;
                cur = Some(TzObservance {
                    offset_to: 0,
                    month: None,
                    nth: 1,
                    weekday: None,
                    time_sec: 0,
                });
            }
            "END"
                if value.eq_ignore_ascii_case("STANDARD")
                    || value.eq_ignore_ascii_case("DAYLIGHT") =>
            {
                if let (Some(id), Some(obs)) = (tzid.as_deref(), cur.take()) {
                    if !id.is_empty() {
                        map.entry(id.to_string()).or_default().push(obs);
                    }
                }
                in_sub = false;
            }
            "TZOFFSETTO" if in_sub => {
                if let (Some(c), Some(off)) = (cur.as_mut(), parse_offset(&value)) {
                    c.offset_to = off;
                }
            }
            "DTSTART" if in_sub => {
                if let (Some(c), Some((_, hms))) = (cur.as_mut(), value.trim().split_once('T'))
                    && let (Some(h), Some(m), Some(s)) =
                        (two_digits(hms, 0), two_digits(hms, 2), two_digits(hms, 4))
                {
                    c.time_sec = h * 3600 + m * 60 + s;
                }
            }
            "RRULE" if in_sub => {
                if let Some(c) = cur.as_mut() {
                    for kv in value.split(';') {
                        match kv.split_once('=') {
                            Some((k, v)) if k.eq_ignore_ascii_case("BYMONTH") => {
                                c.month = v.trim().parse().ok().filter(|m| (1..=12).contains(m));
                            }
                            Some((k, v)) if k.eq_ignore_ascii_case("BYDAY") => {
                                if let Some((n, wd)) = parse_byday(v) {
                                    c.nth = n;
                                    c.weekday = Some(wd);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
    }
    map
}

/// The UTC offset (seconds) a zone applies at a given wall-clock instant. For a
/// no-DST zone (one observance, or all offsets equal) this is constant; for a
/// DST zone we pick the observance whose yearly transition most recently
/// preceded `local`, which is the standard "which side of the boundary" rule.
fn offset_for(obs: &[TzObservance], local: NaiveDateTime) -> Option<i32> {
    match obs.len() {
        0 => None,
        1 => Some(obs[0].offset_to),
        _ => {
            let year = local.year();
            // Transition wall-clock time for each observance in this year.
            let mut with_trans: Vec<(NaiveDateTime, i32)> = obs
                .iter()
                .filter_map(|o| {
                    let (month, wd) = (o.month?, o.weekday?);
                    let date = nth_weekday(year, month, wd, o.nth)?;
                    let dt = date
                        .and_hms_opt(0, 0, 0)?
                        .checked_add_signed(Duration::seconds(o.time_sec as i64))?;
                    Some((dt, o.offset_to))
                })
                .collect();
            if with_trans.len() < 2 {
                // Missing rules: fall back to the first offset.
                return Some(obs[0].offset_to);
            }
            with_trans.sort_by_key(|(dt, _)| *dt);
            // Latest transition at or before `local`; before the year's first
            // transition, the last one (previous year's) is still in effect.
            let chosen = with_trans
                .iter()
                .rev()
                .find(|(dt, _)| *dt <= local)
                .or_else(|| with_trans.last())
                .map(|(_, off)| *off);
            chosen
        }
    }
}

/// One wall clock throughout a recurrence, including dates when daylight saving changes.
pub(crate) enum EventZone<'a> {
    Named(chrono_tz::Tz),
    Embedded(&'a [TzObservance]),
    Floating,
}

impl<'a> EventZone<'a> {
    pub(crate) fn find(
        id: Option<&str>,
        zones: &'a HashMap<String, Vec<TzObservance>>,
    ) -> Option<Self> {
        let Some(id) = id else {
            return Some(Self::Floating);
        };
        // Named zones include their historical transition dates. A provider's
        // custom identifier instead uses the observances carried by the event.
        if let Ok(tz) = id.trim_start_matches('/').parse() {
            return Some(Self::Named(tz));
        }
        zones.get(id).map(|obs| Self::Embedded(obs))
    }

    pub(crate) fn to_ms(&self, wall: NaiveDateTime) -> Option<i64> {
        match self {
            Self::Named(tz) => Some(tz.from_local_datetime(&wall).earliest()?.timestamp_millis()),
            Self::Floating => Some(
                chrono::Local
                    .from_local_datetime(&wall)
                    .earliest()?
                    .timestamp_millis(),
            ),
            Self::Embedded(obs) => {
                Some(wall.and_utc().timestamp_millis() - i64::from(offset_for(obs, wall)?) * 1000)
            }
        }
    }

    pub(crate) fn wall(&self, ms: i64) -> Option<NaiveDateTime> {
        let utc = chrono::DateTime::from_timestamp_millis(ms)?.naive_utc();
        match self {
            Self::Named(tz) => utc.checked_add_offset(tz.offset_from_utc_datetime(&utc).fix()),
            Self::Floating => utc.checked_add_offset(chrono::Local.offset_from_utc_datetime(&utc)),
            Self::Embedded(obs) => obs.iter().find_map(|o| {
                let wall = utc.checked_add_signed(Duration::seconds(i64::from(o.offset_to)))?;
                (offset_for(obs, wall)? == o.offset_to).then_some(wall)
            }),
        }
    }
}

/// Preserve the server's TZID syntax when updating an existing timed event.
pub(crate) fn wall_time_in_zone(ms: i64, tzid: &str, raw: &str) -> Option<NaiveDateTime> {
    EventZone::find(Some(tzid), &parse_vtimezones(&unfold(raw)))?.wall(ms)
}

fn resolve_dt(
    value: &str,
    tzid: Option<&str>,
    tztable: &HashMap<String, Vec<TzObservance>>,
) -> Option<(i64, bool)> {
    let v = value.trim();
    if v.ends_with('Z') || !v.contains('T') || tzid.is_none() {
        return parse_dt(v);
    }
    if !is_ical_date_or_datetime(v) {
        return None;
    }
    let wall = NaiveDateTime::parse_from_str(v, "%Y%m%dT%H%M%S").ok()?;
    let zone = EventZone::find(tzid, tztable).unwrap_or(EventZone::Floating);
    Some((zone.to_ms(wall)?, false))
}

pub(crate) fn calendar_address(value: &str) -> &str {
    let uri = value.trim();
    if uri
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("mailto:"))
    {
        &uri[7..]
    } else {
        uri
    }
}

fn unescape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') | Some('N') => out.push('\n'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// Hosts whose URLs are treated as video-call join links.
const MEETING_HOSTS: &[&str] = &[
    "zoom.us",
    "meet.google.com",
    "teams.microsoft.com",
    "teams.live.com",
    "webex.com",
    "whereby.com",
    "meet.jit.si",
];

/// First meeting-service URL inside free text (location or description).
pub fn find_join_url(text: &str) -> Option<String> {
    for (idx, _) in text.match_indices("https://") {
        let rest = &text[idx..];
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '>' | '"' | '\'' | ')' | ','))
            .unwrap_or(rest.len());
        let url = rest[..end].trim_end_matches(['.', ';']);
        if MEETING_HOSTS.iter().any(|h| {
            url.split('/')
                .nth(2)
                .is_some_and(|host| host == *h || host.ends_with(&format!(".{h}")))
        }) {
            return Some(url.to_string());
        }
    }
    None
}

/// [`parse_ics`] for invites in synced mail. Any sender reaches the parser
/// with no click, so a parser bug that panics skips that calendar part
/// instead of killing the body worker that called it. The panic payload may
/// quote the invite, so only a fixed message is logged.
pub fn parse_ics_guarded(text: &str) -> Vec<IcsEvent> {
    std::panic::catch_unwind(|| {
        let mut events = parse_ics(text);
        let masters: std::collections::HashSet<_> = events
            .iter()
            .filter(|e| e.rrule.is_some() && e.recurrence_id_ms.is_none())
            .map(|e| e.uid.clone())
            .collect();
        // A scheduling message normally carries one series. Mixed calendar
        // exports must not store every other appointment with each master.
        let mixed = masters
            .iter()
            .next()
            .is_some_and(|uid| events.iter().any(|e| e.uid != *uid));
        let mut parts = if mixed {
            split_mail_series(text, &masters)
        } else {
            HashMap::new()
        };
        events.retain(|e| e.recurrence_id_ms.is_none() || !masters.contains(&e.uid));
        for ev in &mut events {
            if ev.rrule.is_some() {
                ev.ical_raw = if mixed {
                    parts.remove(&ev.uid).map(Into::into)
                } else {
                    Some(std::sync::Arc::from(text))
                };
            }
        }
        events
    })
    .unwrap_or_else(|_| {
        tracing::warn!("calendar part skipped: invite parser panicked");
        Vec::new()
    })
}

/// Keep complete VEVENTs by UID. Only custom time zones referenced by that
/// series need to travel with it; standard names resolve from the IANA table.
fn split_mail_series(
    text: &str,
    masters: &std::collections::HashSet<String>,
) -> HashMap<String, String> {
    let lines = unfold(text);
    let mut bodies = HashMap::<String, String>::new();
    let mut zones = HashMap::new();
    let mut references = HashMap::<String, std::collections::HashSet<String>>::new();
    let mut referenced = std::collections::HashSet::new();
    let mut depth = 0usize;
    let mut start = 0;
    let mut name: Option<String> = None;
    let mut method = String::new();
    for (index, line) in lines.iter().enumerate() {
        let Some((key, params, value)) = split_prop(line) else {
            continue;
        };
        if key == "BEGIN" {
            if depth == 1 {
                start = index;
                name = None;
                referenced.clear();
            }
            depth += 1;
        } else if key == "END" {
            depth = depth.saturating_sub(1);
            if depth == 1
                && let Some(id) = name.take()
            {
                if value.eq_ignore_ascii_case("VEVENT") && masters.contains(&id) {
                    let body = bodies.entry(id.clone()).or_default();
                    for part in &lines[start..=index] {
                        body.push_str(part);
                        body.push_str("\r\n");
                    }
                    references.entry(id).or_default().extend(referenced.drain());
                } else if value.eq_ignore_ascii_case("VTIMEZONE") {
                    zones.insert(id, start..=index);
                }
            }
        } else if depth == 1 && key == "METHOD" {
            method = format!("METHOD:{value}\r\n");
        } else if depth == 2 {
            if key == "UID" || key == "TZID" {
                name = Some(value.trim().to_owned());
            }
            if let Some(tz) = param(&params, "TZID")
                && tz.parse::<chrono_tz::Tz>().is_err()
            {
                referenced.insert(tz.to_owned());
            }
        }
    }
    for (uid, body) in &mut bodies {
        let mut calendar = format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{method}");
        for tz in references.remove(uid).unwrap_or_default() {
            if let Some(range) = zones.get(&tz) {
                for line in &lines[range.clone()] {
                    calendar.push_str(line);
                    calendar.push_str("\r\n");
                }
            }
        }
        calendar.push_str(body);
        calendar.push_str("END:VCALENDAR\r\n");
        *body = calendar;
    }
    bodies
}

/// Return nominal calendar days and exact milliseconds (RFC 5545 §3.3.6).
fn event_duration(value: &str) -> Option<(u64, i64)> {
    let value = value.strip_prefix('+').unwrap_or(value).strip_prefix('P')?;
    if let Some(weeks) = value.strip_suffix('W') {
        return Some((weeks.parse::<u64>().ok()?.checked_mul(7)?, 0));
    }
    let (date, time) = value
        .split_once('T')
        .map_or((value, None), |(d, t)| (d, Some(t)));
    let days = if date.is_empty() {
        0
    } else {
        date.strip_suffix('D')?.parse().ok()?
    };
    let mut millis: i64 = 0;
    if let Some(mut time) = time {
        if time.is_empty() {
            return None;
        }
        for (unit, factor) in [('H', 3_600_000), ('M', 60_000), ('S', 1_000)] {
            if let Some((n, rest)) = time.split_once(unit) {
                let n = n.parse::<u64>().ok()?;
                millis = millis.checked_add(i64::try_from(n).ok()?.checked_mul(factor)?)?;
                time = rest;
            }
        }
        if !time.is_empty() {
            return None;
        }
    }
    (days > 0 || millis > 0).then_some((days, millis))
}

pub fn parse_ics(text: &str) -> Vec<IcsEvent> {
    let lines = unfold(text);
    parse_events(&lines, &parse_vtimezones(&lines))
}

pub(crate) fn parse_events(
    lines: &[String],
    tztable: &HashMap<String, Vec<TzObservance>>,
) -> Vec<IcsEvent> {
    let mut method: Option<String> = None;
    let mut events = Vec::new();
    let mut current: Option<IcsEvent> = None;
    let mut nested = 0usize;
    let mut has_start = false;
    let mut invalid_recurrence_id = false;
    let mut duration = None;

    for line in lines {
        let Some((key, params, value)) = split_prop(line) else {
            continue;
        };
        // An alarm can have its own SUMMARY, DESCRIPTION and ATTENDEE.
        // Only direct properties of the VEVENT describe the meeting.
        if current.is_some() {
            if key == "BEGIN" {
                nested += 1;
                continue;
            }
            if nested > 0 {
                if key == "END" {
                    nested -= 1;
                }
                continue;
            }
        }
        match key.as_str() {
            "BEGIN" if value.eq_ignore_ascii_case("VEVENT") => {
                current = Some(IcsEvent::default());
                has_start = false;
                invalid_recurrence_id = false;
                duration = None;
            }
            "END" if value.eq_ignore_ascii_case("VEVENT") => {
                if let Some(mut ev) = current.take() {
                    if invalid_recurrence_id {
                        continue;
                    }
                    ev.method = method.clone();
                    if !has_start
                        && (ev.method.as_deref() == Some("CANCEL")
                            || ev.status.as_deref() == Some("CANCELLED"))
                        && let Some(original) = ev.recurrence_id_ms
                    {
                        ev.starts_at_ms = original;
                        has_start = true;
                    }
                    if ev.ends_at_ms.is_none()
                        && let Some((days, millis)) = duration
                    {
                        let end_of_days = if days == 0 {
                            Some(ev.starts_at_ms)
                        } else {
                            EventZone::find(ev.tzid.as_deref(), tztable).and_then(|zone| {
                                zone.wall(ev.starts_at_ms)
                                    .and_then(|start| {
                                        start.checked_add_days(chrono::Days::new(days))
                                    })
                                    .and_then(|wall| zone.to_ms(wall))
                            })
                        };
                        ev.ends_at_ms = end_of_days.and_then(|ms| ms.checked_add(millis));
                    }
                    if ev.join_url.is_none() {
                        ev.join_url = ev
                            .location
                            .as_deref()
                            .and_then(find_join_url)
                            .or_else(|| ev.description.as_deref().and_then(find_join_url));
                    }
                    if !ev.uid.is_empty() && has_start {
                        events.push(ev);
                    }
                }
            }
            "METHOD" if current.is_none() => method = Some(value.to_ascii_uppercase()),
            _ => {
                let Some(ev) = current.as_mut() else { continue };
                match key.as_str() {
                    "UID" => ev.uid = value.trim().to_string(),
                    "SUMMARY" => ev.summary = Some(unescape(value.trim())),
                    "LOCATION" => ev.location = Some(unescape(value.trim())),
                    "DESCRIPTION" => ev.description = Some(unescape(value.trim())),
                    "STATUS" => ev.status = Some(value.trim().to_ascii_uppercase()),
                    "DURATION" => duration = event_duration(&value),
                    "SEQUENCE" => ev.sequence = value.trim().parse().unwrap_or(0),
                    "RRULE" => ev.rrule = Some(value.trim().to_string()),
                    "RECURRENCE-ID" => {
                        ev.recurrence_id_ms =
                            resolve_dt(&value, param(&params, "TZID"), tztable).map(|(ms, _)| ms);
                        invalid_recurrence_id |= ev.recurrence_id_ms.is_none();
                    }
                    "EXDATE" => {
                        ev.exdates.extend(value.split(',').filter_map(|v| {
                            resolve_dt(v, param(&params, "TZID"), tztable).map(|dt| dt.0)
                        }));
                    }
                    "URL" | "X-GOOGLE-CONFERENCE" => {
                        if ev.join_url.is_none() {
                            let v = value.trim();
                            if v.starts_with("http") {
                                ev.join_url = Some(v.to_string());
                            }
                        }
                    }
                    "ORGANIZER" => {
                        ev.organizer = Some(calendar_address(&value).to_string());
                    }
                    "ATTENDEE" => {
                        let email = calendar_address(&value).to_string();
                        if !email.is_empty() {
                            ev.attendees.push(IcsAttendee {
                                email,
                                name: param(&params, "CN").map(str::to_string),
                                partstat: param(&params, "PARTSTAT")
                                    .map(|s| s.to_ascii_uppercase()),
                            });
                        }
                    }
                    "DTSTART" => {
                        let tzid = param(&params, "TZID");
                        if let Some((ms, all_day)) = resolve_dt(&value, tzid, tztable) {
                            has_start = true;
                            ev.starts_at_ms = ms;
                            ev.all_day = all_day;
                        }
                        ev.tzid = if value.trim().ends_with('Z') {
                            Some("UTC".to_string())
                        } else {
                            tzid.map(str::to_owned)
                        };
                    }
                    "DTEND" => {
                        let tzid = param(&params, "TZID");
                        if let Some((ms, _)) = resolve_dt(&value, tzid, tztable) {
                            ev.ends_at_ms = Some(ms);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    events
}

// ---------- generation ----------

pub(crate) fn escape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for c in v.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ',' => out.push_str("\\,"),
            ';' => out.push_str("\\;"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            _ => out.push(c),
        }
    }
    out
}

pub(crate) fn fmt_local_date(ms: i64) -> String {
    chrono::Local
        .timestamp_millis_opt(ms)
        .earliest()
        .map(|dt| dt.format("%Y%m%d").to_string())
        .unwrap_or_default()
}

/// DATE values use an exclusive local end date. With no DTEND, an all-day event lasts one day.
pub(crate) fn push_event_dates(out: &mut String, start: i64, end: Option<i64>, all_day: bool) {
    if all_day {
        push_prop(out, "DTSTART;VALUE=DATE", &fmt_local_date(start));
        if let Some(end) = end {
            push_prop(out, "DTEND;VALUE=DATE", &fmt_local_date(end));
        }
    } else {
        push_prop(out, "DTSTART", &fmt_utc(start));
        if let Some(end) = end {
            push_prop(out, "DTEND", &fmt_utc(end));
        }
    }
}

pub(crate) fn fmt_utc(ms: i64) -> String {
    Utc.timestamp_millis_opt(ms)
        .earliest()
        .unwrap_or_else(Utc::now)
        .format("%Y%m%dT%H%M%SZ")
        .to_string()
}

/// Fold a content line at 74 octets per RFC 5545 §3.1 (continuations get a
/// leading space). Splits on char boundaries, so multi-byte text stays valid.
pub(crate) fn fold(line: &str, out: &mut String) {
    const LIMIT: usize = 74;
    let mut budget = LIMIT;
    let mut used = 0;
    for c in line.chars() {
        let w = c.len_utf8();
        if used + w > budget {
            out.push_str("\r\n ");
            budget = LIMIT - 1;
            used = 0;
        }
        out.push(c);
        used += w;
    }
    out.push_str("\r\n");
}

pub(crate) fn push_prop(out: &mut String, key: &str, value: &str) {
    fold(&format!("{key}:{value}"), out);
}

/// Details for an outbound invite (METHOD:REQUEST).
pub struct InviteSpec<'a> {
    pub uid: &'a str,
    pub sequence: i64,
    pub summary: &'a str,
    pub description: Option<&'a str>,
    pub location: Option<&'a str>,
    pub join_url: Option<&'a str>,
    pub organizer: &'a Address,
    pub attendees: &'a [Address],
    pub starts_at_ms: i64,
    pub ends_at_ms: Option<i64>,
    pub all_day: bool,
    pub dtstamp_ms: i64,
}

fn calendar_shell(method: &str, body: impl FnOnce(&mut String)) -> String {
    let mut out = String::new();
    push_prop(&mut out, "BEGIN", "VCALENDAR");
    push_prop(&mut out, "PRODID", "-//Comail//Comail Calendar//EN");
    push_prop(&mut out, "VERSION", "2.0");
    push_prop(&mut out, "METHOD", method);
    push_prop(&mut out, "BEGIN", "VEVENT");
    body(&mut out);
    push_prop(&mut out, "END", "VEVENT");
    push_prop(&mut out, "END", "VCALENDAR");
    out
}

/// Encode a parameter value per RFC 5545 §3.2: quote when it contains
/// characters that would break the property line (quotes themselves are
/// disallowed in param values, so they are dropped).
fn param_value(v: &str) -> String {
    let clean: String = v.chars().filter(|c| *c != '"').collect();
    if clean.contains([',', ';', ':']) {
        format!("\"{clean}\"")
    } else {
        clean
    }
}

fn organizer_prop(out: &mut String, addr: &Address) {
    match &addr.name {
        Some(n) if !n.is_empty() => fold(
            &format!("ORGANIZER;CN={}:mailto:{}", param_value(n), addr.email),
            out,
        ),
        _ => fold(&format!("ORGANIZER:mailto:{}", addr.email), out),
    }
}

/// Build a METHOD:REQUEST calendar for a new meeting invite.
pub fn build_request_ics(spec: &InviteSpec) -> String {
    request_ics(spec, &[])
}

fn request_ics(spec: &InviteSpec, attendees: &[crate::models::EventAttendee]) -> String {
    calendar_shell("REQUEST", |out| {
        push_prop(out, "UID", spec.uid);
        push_prop(out, "DTSTAMP", &fmt_utc(spec.dtstamp_ms));
        push_prop(out, "SEQUENCE", &spec.sequence.to_string());
        push_event_dates(out, spec.starts_at_ms, spec.ends_at_ms, spec.all_day);
        push_prop(out, "SUMMARY", &escape(spec.summary));
        if let Some(loc) = spec.location {
            push_prop(out, "LOCATION", &escape(loc));
        }
        let desc = match (spec.description, spec.join_url) {
            (Some(d), Some(u)) => Some(format!("{d}\n\n{u}")),
            (Some(d), None) => Some(d.to_string()),
            (None, Some(u)) => Some(u.to_string()),
            (None, None) => None,
        };
        if let Some(d) = &desc {
            push_prop(out, "DESCRIPTION", &escape(d));
        }
        if let Some(u) = spec.join_url {
            push_prop(out, "URL", u);
        }
        push_prop(out, "STATUS", "CONFIRMED");
        organizer_prop(out, spec.organizer);
        for a in spec.attendees {
            let partstat = attendees
                .iter()
                .find(|guest| guest.email.eq_ignore_ascii_case(&a.email))
                .and_then(|guest| guest.partstat.as_deref())
                .filter(|value| {
                    matches!(*value, "ACCEPTED" | "TENTATIVE" | "DECLINED" | "DELEGATED")
                })
                .unwrap_or("NEEDS-ACTION");
            let rsvp = if partstat == "NEEDS-ACTION" {
                "TRUE"
            } else {
                "FALSE"
            };
            let cn = a
                .name
                .as_deref()
                .filter(|n| !n.is_empty())
                .map(|n| format!("CN={};", param_value(n)))
                .unwrap_or_default();
            fold(
                &format!(
                    "ATTENDEE;{cn}ROLE=REQ-PARTICIPANT;PARTSTAT={partstat};RSVP={rsvp}:mailto:{}",
                    a.email
                ),
                out,
            );
        }
    })
}

/// Build a METHOD:CANCEL calendar revoking a meeting we organize. SEQUENCE
/// must be higher than the last one sent so clients accept the cancellation.
pub fn build_cancel_ics(spec: &InviteSpec) -> String {
    cancellation_ics(spec, true)
}

pub(crate) fn cancellation_ics(spec: &InviteSpec, entire_meeting: bool) -> String {
    calendar_shell("CANCEL", |out| {
        push_prop(out, "UID", spec.uid);
        push_prop(out, "DTSTAMP", &fmt_utc(spec.dtstamp_ms));
        push_prop(out, "SEQUENCE", &spec.sequence.to_string());
        push_event_dates(out, spec.starts_at_ms, spec.ends_at_ms, spec.all_day);
        push_prop(out, "SUMMARY", &escape(spec.summary));
        if entire_meeting {
            push_prop(out, "STATUS", "CANCELLED");
        }
        organizer_prop(out, spec.organizer);
        for a in spec.attendees {
            fold(&format!("ATTENDEE:mailto:{}", a.email), out);
        }
    })
}

/// Details for an RSVP reply (METHOD:REPLY).
pub struct ReplySpec<'a> {
    pub uid: &'a str,
    pub sequence: i64,
    pub summary: Option<&'a str>,
    /// ACCEPTED | TENTATIVE | DECLINED
    pub partstat: &'a str,
    pub organizer_email: &'a str,
    pub attendee: &'a Address,
    pub starts_at_ms: i64,
    pub ends_at_ms: Option<i64>,
    pub all_day: bool,
    pub dtstamp_ms: i64,
}

/// Build a METHOD:REPLY calendar answering an invite.
pub fn build_reply_ics(spec: &ReplySpec) -> String {
    calendar_shell("REPLY", |out| {
        push_prop(out, "UID", spec.uid);
        push_prop(out, "DTSTAMP", &fmt_utc(spec.dtstamp_ms));
        push_prop(out, "SEQUENCE", &spec.sequence.to_string());
        push_event_dates(out, spec.starts_at_ms, spec.ends_at_ms, spec.all_day);
        if let Some(s) = spec.summary {
            push_prop(out, "SUMMARY", &escape(s));
        }
        fold(&format!("ORGANIZER:mailto:{}", spec.organizer_email), out);
        let cn = spec
            .attendee
            .name
            .as_deref()
            .filter(|n| !n.is_empty())
            .map(|n| format!("CN={};", param_value(n)))
            .unwrap_or_default();
        fold(
            &format!(
                "ATTENDEE;{cn}PARTSTAT={}:mailto:{}",
                spec.partstat, spec.attendee.email
            ),
            out,
        );
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_dt_accepts_only_rfc5545_shapes() {
        assert!(parse_dt("20260711").is_some_and(|(_, all_day)| all_day));
        assert!(parse_dt(" 20260711T130000 ").is_some());
        assert_eq!(
            parse_dt("20260711T130000Z"),
            Some((
                Utc.with_ymd_and_hms(2026, 7, 11, 13, 0, 0)
                    .unwrap()
                    .timestamp_millis(),
                false
            ))
        );
        // chrono's lenient %Y would take these to the edge of its range.
        assert!(NaiveDateTime::parse_from_str("+262142 1231T235959", "%Y%m%dT%H%M%S").is_ok());
        for v in [
            "-262143 0101T000000Z",
            "+262142 1231T235959Z",
            "+262142 1231",
            "-0001 0101",
            "2026 711",
            "20260711T1300Z",
            "20260711t130000z",
            "２０２６0711",
            "",
        ] {
            assert_eq!(parse_dt(v), None, "{v:?}");
            assert_eq!(resolve_dt(v, Some("X"), &HashMap::new()), None, "{v:?}");
        }
    }

    const SAMPLE: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:evt-1@cal.example.com\r\nSUMMARY:Design review\\, part 2\r\nLOCATION:Room 4\r\nORGANIZER;CN=Alice:mailto:alice@example.com\r\nDTSTART:20260715T140000Z\r\nDTEND:20260715T150000Z\r\nSTATUS:CONFIRMED\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    #[test]
    fn parses_invite() {
        let events = parse_ics(SAMPLE);
        assert_eq!(events.len(), 1);
        let ev = &events[0];
        assert_eq!(ev.uid, "evt-1@cal.example.com");
        assert_eq!(ev.summary.as_deref(), Some("Design review, part 2"));
        assert_eq!(ev.method.as_deref(), Some("REQUEST"));
        assert_eq!(ev.organizer.as_deref(), Some("alice@example.com"));
        assert!(!ev.all_day);
        assert_eq!(ev.ends_at_ms.unwrap() - ev.starts_at_ms, 3_600_000);
    }

    #[test]
    fn mixed_mail_calendar_keeps_only_each_series_and_its_custom_zone() {
        let raw = "BEGIN:VCALENDAR
METHOD:REQUEST
BEGIN:VTIMEZONE
TZID:Test/Plus07
BEGIN:STANDARD
TZOFFSETTO:+0700
END:STANDARD
END:VTIMEZONE
BEGIN:VEVENT
UID:first
DTSTART;TZID=Test/Plus07:20260401T090000
RRULE:FREQ=DAILY
END:VEVENT
BEGIN:VEVENT
UID:first
RECURRENCE-ID;TZID=Test/Plus07:20260402T090000
DTSTART;TZID=Test/Plus07:20260402T100000
END:VEVENT
BEGIN:VEVENT
UID:second
DTSTART:20260401T090000Z
RRULE:FREQ=WEEKLY
END:VEVENT
END:VCALENDAR";
        let events = parse_ics_guarded(raw);
        assert_eq!(events.len(), 2);
        let first = events[0].ical_raw.as_deref().unwrap();
        assert!(first.contains("BEGIN:VTIMEZONE"));
        assert!(!first.contains("UID:second"));
        let parts = parse_ics(first);
        assert_eq!(parts.len(), 2);
        assert_eq!(
            parts[1].starts_at_ms,
            parse_dt("20260402T030000Z").unwrap().0
        );
        let second = events[1].ical_raw.as_deref().unwrap();
        assert!(!second.contains("UID:first"));
        assert!(!second.contains("BEGIN:VTIMEZONE"));
        assert_eq!(parse_ics(second).len(), 1);
    }

    #[test]
    fn detached_cancellation_can_omit_start_but_must_have_a_valid_original_time() {
        let calendar = "BEGIN:VCALENDAR
METHOD:CANCEL
BEGIN:VEVENT
UID:team
RECURRENCE-ID;TZID=Europe/Berlin:20260323T090000
END:VEVENT
END:VCALENDAR";
        let parsed = parse_ics_guarded(calendar);
        assert_eq!(parsed.len(), 1);
        let original = parse_dt("20260323T080000Z").unwrap().0;
        assert_eq!(parsed[0].recurrence_id_ms, Some(original));
        assert_eq!(parsed[0].starts_at_ms, original);
        let invalid = calendar.replace(
            "20260323T090000",
            "bad-date
DTSTART:20260323T080000Z",
        );
        assert!(parse_ics_guarded(&invalid).is_empty());
    }

    #[test]
    fn tzid_no_dst_zone_uses_embedded_offset() {
        // Exchange invite: SE Asia (+07, no DST). The floating DTSTART must be
        // read in +07 regardless of the machine's own timezone.
        let ics = "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VTIMEZONE\r\nTZID:SE Asia Standard Time\r\nBEGIN:STANDARD\r\nDTSTART:16010101T000000\r\nTZOFFSETFROM:+0700\r\nTZOFFSETTO:+0700\r\nEND:STANDARD\r\nBEGIN:DAYLIGHT\r\nDTSTART:16010101T000000\r\nTZOFFSETFROM:+0700\r\nTZOFFSETTO:+0700\r\nEND:DAYLIGHT\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:tz-1\r\nSUMMARY:Standup\r\nDTSTART;TZID=SE Asia Standard Time:20260714T080000\r\nDTEND;TZID=SE Asia Standard Time:20260714T083000\r\nEND:VEVENT\r\nEND:VCALENDAR";
        let ev = &parse_ics(ics)[0];
        // 08:00 +07 == 01:00 UTC.
        let expect = Utc
            .with_ymd_and_hms(2026, 7, 14, 1, 0, 0)
            .unwrap()
            .timestamp_millis();
        assert_eq!(ev.starts_at_ms, expect);
        assert_eq!(ev.ends_at_ms.unwrap() - ev.starts_at_ms, 30 * 60_000);
        assert_eq!(ev.tzid.as_deref(), Some("SE Asia Standard Time"));
    }

    #[test]
    fn tzid_dst_zone_picks_correct_side_of_transition() {
        // US Eastern: EDT (-04) Mar..Nov, EST (-05) otherwise. A July meeting is
        // in EDT; a January one is in EST.
        let vtz = "BEGIN:VTIMEZONE\r\nTZID:Eastern Standard Time\r\nBEGIN:STANDARD\r\nDTSTART:16010101T020000\r\nTZOFFSETFROM:-0400\r\nTZOFFSETTO:-0500\r\nRRULE:FREQ=YEARLY;BYDAY=1SU;BYMONTH=11\r\nEND:STANDARD\r\nBEGIN:DAYLIGHT\r\nDTSTART:16010101T020000\r\nTZOFFSETFROM:-0500\r\nTZOFFSETTO:-0400\r\nRRULE:FREQ=YEARLY;BYDAY=2SU;BYMONTH=3\r\nEND:DAYLIGHT\r\nEND:VTIMEZONE\r\n";
        let july = format!(
            "BEGIN:VCALENDAR\r\n{vtz}BEGIN:VEVENT\r\nUID:e\r\nDTSTART;TZID=Eastern Standard Time:20260715T090000\r\nEND:VEVENT\r\nEND:VCALENDAR"
        );
        // 09:00 EDT (-04) == 13:00 UTC.
        let ev = &parse_ics(&july)[0];
        assert_eq!(
            ev.starts_at_ms,
            Utc.with_ymd_and_hms(2026, 7, 15, 13, 0, 0)
                .unwrap()
                .timestamp_millis()
        );
        let jan = format!(
            "BEGIN:VCALENDAR\r\n{vtz}BEGIN:VEVENT\r\nUID:e\r\nDTSTART;TZID=Eastern Standard Time:20260115T090000\r\nEND:VEVENT\r\nEND:VCALENDAR"
        );
        // 09:00 EST (-05) == 14:00 UTC.
        let ev = &parse_ics(&jan)[0];
        assert_eq!(
            ev.starts_at_ms,
            Utc.with_ymd_and_hms(2026, 1, 15, 14, 0, 0)
                .unwrap()
                .timestamp_millis()
        );
    }

    #[test]
    fn utc_and_unknown_tzid_still_parse() {
        // A `Z` value ignores any TZID; an unknown TZID falls back gracefully.
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:e\r\nDTSTART;TZID=Nonexistent/Zone:20260715T140000Z\r\nEND:VEVENT\r\nEND:VCALENDAR";
        let ev = &parse_ics(ics)[0];
        assert_eq!(
            ev.starts_at_ms,
            Utc.with_ymd_and_hms(2026, 7, 15, 14, 0, 0)
                .unwrap()
                .timestamp_millis()
        );
    }

    #[test]
    fn non_ascii_vtimezone_values_are_rejected_without_panic() {
        // Hostile invites put multi-byte characters where the parser expects
        // fixed-width ASCII; byte slicing at those offsets used to panic.
        assert_eq!(parse_offset("+0é00"), None);
        assert_eq!(parse_offset("é"), None);
        assert_eq!(parse_offset("+07"), None);
        assert_eq!(parse_offset("-0430"), Some(-(4 * 3600 + 30 * 60)));
        assert_eq!(parse_byday("éa"), None);
        assert_eq!(parse_byday("1é"), None);
        assert_eq!(parse_byday("é"), None);
        assert_eq!(parse_byday("2147483647SU"), None);
        assert_eq!(parse_byday("-1SU"), Some((-1, Weekday::Sun)));
        assert_eq!(two_digits("1é0000", 0), None);
        assert_eq!(two_digits("12", 1), None);
        assert_eq!(two_digits("12", usize::MAX), None);

        for (tzoffset, dtstart, rrule) in [
            (
                "+0é00",
                "16010101T020000",
                "FREQ=YEARLY;BYDAY=1SU;BYMONTH=11",
            ),
            (
                "-0500",
                "19700101Té0000",
                "FREQ=YEARLY;BYDAY=1SU;BYMONTH=11",
            ),
            (
                "-0500",
                "16010101T020000",
                "FREQ=YEARLY;BYDAY=éa;BYMONTH=11",
            ),
            (
                "-0500",
                "16010101T020000",
                "FREQ=YEARLY;BYDAY=-1SU;BYMONTH=4294967295",
            ),
        ] {
            let ics = format!(
                "BEGIN:VCALENDAR\r\nBEGIN:VTIMEZONE\r\nTZID:X\r\nBEGIN:STANDARD\r\nDTSTART:{dtstart}\r\nTZOFFSETTO:{tzoffset}\r\nRRULE:{rrule}\r\nEND:STANDARD\r\nBEGIN:DAYLIGHT\r\nDTSTART:{dtstart}\r\nTZOFFSETTO:{tzoffset}\r\nRRULE:{rrule}\r\nEND:DAYLIGHT\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:e\r\nDTSTART;TZID=X:20260715T090000\r\nEND:VEVENT\r\nEND:VCALENDAR"
            );
            // The malformed value is skipped; the event itself still parses.
            let events = parse_ics(&ics);
            assert_eq!(events.len(), 1, "{ics}");
            assert_ne!(events[0].starts_at_ms, 0);
        }
    }

    #[test]
    fn parses_all_day_and_folding() {
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:evt-2\r\nSUMMARY:Offsite\r\n day one\r\nDTSTART:20260801\r\nEND:VEVENT\r\nEND:VCALENDAR";
        let events = parse_ics(ics);
        assert_eq!(events.len(), 1);
        assert!(events[0].all_day);
        assert_eq!(events[0].summary.as_deref(), Some("Offsiteday one"));
    }

    #[test]
    fn parses_attendees_description_and_meet_link() {
        let ics = "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:evt-3\r\nSUMMARY:Sync\r\nDESCRIPTION:Agenda\\nJoin: https://meet.google.com/abc-defg-hij\r\nATTENDEE;CN=\"Bob B\";PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:bob@example.com\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:carol@example.com\r\nSEQUENCE:2\r\nDTSTART:20260720T090000Z\r\nEND:VEVENT\r\nEND:VCALENDAR";
        let ev = &parse_ics(ics)[0];
        assert_eq!(
            ev.description.as_deref(),
            Some("Agenda\nJoin: https://meet.google.com/abc-defg-hij")
        );
        assert_eq!(ev.sequence, 2);
        assert_eq!(ev.attendees.len(), 2);
        assert_eq!(ev.attendees[0].email, "bob@example.com");
        assert_eq!(ev.attendees[0].name.as_deref(), Some("Bob B"));
        assert_eq!(ev.attendees[1].partstat.as_deref(), Some("ACCEPTED"));
        assert_eq!(
            ev.join_url.as_deref(),
            Some("https://meet.google.com/abc-defg-hij")
        );
    }

    #[test]
    fn finds_zoom_url_in_location() {
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:evt-4\r\nLOCATION:https://acme.zoom.us/j/123456?pwd=x\r\nDTSTART:20260720T090000Z\r\nEND:VEVENT\r\nEND:VCALENDAR";
        assert_eq!(
            parse_ics(ics)[0].join_url.as_deref(),
            Some("https://acme.zoom.us/j/123456?pwd=x")
        );
        assert_eq!(find_join_url("call me at https://example.com/x"), None);
    }

    #[test]
    fn request_roundtrips_through_parser() {
        let organizer = Address {
            name: Some("Dean".into()),
            email: "bd@northbeam.com".into(),
        };
        let attendees = vec![
            Address {
                name: Some("Bob, Jr.".into()),
                email: "bob@example.com".into(),
            },
            Address {
                name: None,
                email: "carol@example.com".into(),
            },
        ];
        let ics = build_request_ics(&InviteSpec {
            uid: "abc-123@comail",
            sequence: 0,
            summary: "Planning; H2, kickoff",
            description: Some("Line one\nline two"),
            location: Some("Room 9"),
            join_url: Some("https://meet.google.com/xyz"),
            organizer: &organizer,
            attendees: &attendees,
            starts_at_ms: 1_784_124_000_000,
            ends_at_ms: Some(1_784_127_600_000),
            all_day: false,
            dtstamp_ms: 1_784_000_000_000,
        });
        let evs = parse_ics(&ics);
        assert_eq!(evs.len(), 1);
        let ev = &evs[0];
        assert_eq!(ev.method.as_deref(), Some("REQUEST"));
        assert_eq!(ev.uid, "abc-123@comail");
        assert_eq!(ev.summary.as_deref(), Some("Planning; H2, kickoff"));
        assert_eq!(ev.location.as_deref(), Some("Room 9"));
        assert_eq!(ev.organizer.as_deref(), Some("bd@northbeam.com"));
        assert_eq!(ev.starts_at_ms, 1_784_124_000_000);
        assert_eq!(ev.ends_at_ms, Some(1_784_127_600_000));
        assert_eq!(ev.join_url.as_deref(), Some("https://meet.google.com/xyz"));
        assert_eq!(ev.attendees.len(), 2);
        assert_eq!(ev.attendees[0].name.as_deref(), Some("Bob, Jr."));
        assert_eq!(ev.attendees[0].partstat.as_deref(), Some("NEEDS-ACTION"));
        // every line respects the 75-octet cap
        for line in ics.lines() {
            assert!(line.len() <= 75, "line too long: {line}");
        }
    }

    #[test]
    fn all_day_invitations_keep_their_exclusive_end_across_a_clock_change() {
        let start = parse_dt("20260307").unwrap().0;
        let end = parse_dt("20260310").unwrap().0;
        let organizer = Address {
            name: None,
            email: "calendar@example.test".into(),
        };
        let invite = InviteSpec {
            uid: "three-days",
            sequence: 2,
            summary: "Conference",
            description: None,
            location: None,
            join_url: None,
            organizer: &organizer,
            attendees: &[],
            starts_at_ms: start,
            ends_at_ms: Some(end),
            all_day: true,
            dtstamp_ms: start,
        };
        let reply = ReplySpec {
            uid: invite.uid,
            sequence: invite.sequence,
            summary: None,
            partstat: "ACCEPTED",
            organizer_email: &organizer.email,
            attendee: &organizer,
            starts_at_ms: start,
            ends_at_ms: Some(end),
            all_day: true,
            dtstamp_ms: start,
        };
        for document in [
            build_request_ics(&invite),
            build_cancel_ics(&invite),
            build_reply_ics(&reply),
        ] {
            assert!(document.contains("DTSTART;VALUE=DATE:20260307\r\n"));
            assert!(document.contains("DTEND;VALUE=DATE:20260310\r\n"));
            let event = &parse_ics(&document)[0];
            assert!(event.all_day);
            assert_eq!((event.starts_at_ms, event.ends_at_ms), (start, Some(end)));
        }
    }

    #[test]
    fn reply_roundtrips_through_parser() {
        let me = Address {
            name: None,
            email: "bd@northbeam.com".into(),
        };
        let ics = build_reply_ics(&ReplySpec {
            uid: "evt-1@cal.example.com",
            sequence: 1,
            summary: Some("Design review"),
            partstat: "ACCEPTED",
            organizer_email: "alice@example.com",
            attendee: &me,
            starts_at_ms: 1_784_124_000_000,
            ends_at_ms: None,
            all_day: false,
            dtstamp_ms: 1_784_000_000_000,
        });
        let ev = &parse_ics(&ics)[0];
        assert_eq!(ev.method.as_deref(), Some("REPLY"));
        assert_eq!(ev.attendees[0].partstat.as_deref(), Some("ACCEPTED"));
        assert_eq!(ev.attendees[0].email, "bd@northbeam.com");
    }

    #[test]
    fn guarded_parse_survives_a_parser_panic() {
        // Panicked on byte slicing before the VTIMEZONE fix; whatever the
        // parser does with it, the guarded entry point must return.
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VTIMEZONE\r\nTZID:X\r\nBEGIN:STANDARD\r\n\
                   DTSTART:16010101T020000\r\nTZOFFSETTO:+0\u{e9}00\r\n\
                   RRULE:FREQ=YEARLY;BYDAY=1SU;BYMONTH=11\r\nEND:STANDARD\r\n\
                   BEGIN:DAYLIGHT\r\nDTSTART:16010101T020000\r\nTZOFFSETTO:+0\u{e9}00\r\n\
                   RRULE:FREQ=YEARLY;BYDAY=1SU;BYMONTH=11\r\nEND:DAYLIGHT\r\n\
                   END:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:e\r\n\
                   DTSTART;TZID=X:20260715T090000\r\nEND:VEVENT\r\nEND:VCALENDAR";
        let _ = parse_ics_guarded(ics);
        assert_eq!(parse_ics_guarded(SAMPLE).len(), 1);
    }
}
