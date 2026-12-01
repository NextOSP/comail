//! Recurrence expansion for the RRULE subset that covers real-world calendar
//! data: FREQ=DAILY/WEEKLY/MONTHLY/YEARLY with INTERVAL, COUNT, UNTIL and
//! BYDAY (weekly day lists; monthly ordinals like 2TU / -1FR), plus EXDATE
//! and RECURRENCE-ID overrides read from the raw VCALENDAR. Anything fancier
//! falls back to the master occurrence only.
//!
//! Each window is expanded in the master event’s wall-clock time.

use chrono::{Datelike, Days, NaiveDate, Weekday};
use std::collections::{HashMap, HashSet};

use crate::calendar::{EventZone, parse_dt, parse_events, parse_vtimezones, unfold};
use crate::db::repo::calendar::{InviteException, SyncRow};

/// Bound a single request, irrespective of the age of the series.
const MAX_HORIZON_MS: i64 = 548 * 86_400_000; // ~18 months
// A daily event can occupy every day of the window.
const MAX_OCCURRENCES: usize = 550;
/// Longer intervals exceed the distance between any two representable dates.
const MAX_INTERVAL: i64 = i32::MAX as i64;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Occurrence {
    pub start: i64,
    pub end: i64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Debug, Clone)]
struct Rule {
    freq: Freq,
    interval: i64,
    count: Option<usize>,
    until_ms: Option<i64>,
    /// weekly: plain weekdays; monthly: (ordinal, weekday) when ordinal != 0
    bydays: Vec<(i32, Weekday)>,
    /// true when the rule has parts we don't support (BYSETPOS, BYMONTHDAY…)
    unsupported: bool,
}

fn weekday_of(s: &str) -> Option<Weekday> {
    match s {
        "MO" => Some(Weekday::Mon),
        "TU" => Some(Weekday::Tue),
        "WE" => Some(Weekday::Wed),
        "TH" => Some(Weekday::Thu),
        "FR" => Some(Weekday::Fri),
        "SA" => Some(Weekday::Sat),
        "SU" => Some(Weekday::Sun),
        _ => None,
    }
}

fn parse_rule(rrule: &str) -> Option<Rule> {
    let mut rule = Rule {
        freq: Freq::Weekly,
        interval: 1,
        count: None,
        until_ms: None,
        bydays: Vec::new(),
        unsupported: false,
    };
    let mut saw_freq = false;
    for part in rrule.split(';') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        match k.trim().to_ascii_uppercase().as_str() {
            "FREQ" => {
                saw_freq = true;
                rule.freq = match v.to_ascii_uppercase().as_str() {
                    "DAILY" => Freq::Daily,
                    "WEEKLY" => Freq::Weekly,
                    "MONTHLY" => Freq::Monthly,
                    "YEARLY" => Freq::Yearly,
                    _ => {
                        rule.unsupported = true;
                        Freq::Weekly
                    }
                };
            }
            "INTERVAL" => {
                rule.interval = match v.trim().parse::<u64>() {
                    Ok(n) => n.clamp(1, MAX_INTERVAL as u64) as i64,
                    Err(e) if *e.kind() == std::num::IntErrorKind::PosOverflow => MAX_INTERVAL,
                    Err(_) => 1,
                }
            }
            "COUNT" => rule.count = v.parse().ok(),
            "UNTIL" => rule.until_ms = parse_dt(v).map(|(ms, _)| ms),
            "BYDAY" => {
                for tok in v.split(',') {
                    let tok = tok.trim().to_ascii_uppercase();
                    let Some((ord_str, day_str)) = tok
                        .len()
                        .checked_sub(2)
                        .and_then(|split| tok.split_at_checked(split))
                    else {
                        rule.unsupported = true;
                        continue;
                    };
                    let Some(day) = weekday_of(day_str) else {
                        rule.unsupported = true;
                        continue;
                    };
                    let ord: i32 = if ord_str.is_empty() {
                        0
                    } else {
                        ord_str.parse().unwrap_or(0)
                    };
                    // RFC 5545 ordinals stay within ±53; anything larger is
                    // malformed and would overflow the day arithmetic.
                    if ord.unsigned_abs() > 53 {
                        rule.unsupported = true;
                        continue;
                    }
                    rule.bydays.push((ord, day));
                }
            }
            "WKST" | "BYHOUR" | "BYMINUTE" | "BYSECOND" => {}
            _ => rule.unsupported = true, // BYSETPOS, BYMONTHDAY, BYMONTH, …
        }
    }
    saw_freq.then_some(rule)
}

/// Nth weekday of the month (ord > 0) or from the end (ord < 0).
fn nth_weekday(year: i32, month: u32, ord: i32, day: Weekday) -> Option<chrono::NaiveDate> {
    let first = chrono::NaiveDate::from_ymd_opt(year, month, 1)?;
    let days_in_month = {
        let next = if month == 12 {
            chrono::NaiveDate::from_ymd_opt(year + 1, 1, 1)?
        } else {
            chrono::NaiveDate::from_ymd_opt(year, month + 1, 1)?
        };
        next.signed_duration_since(first).num_days() as u32
    };
    if ord > 0 {
        let offset = (7 + day.num_days_from_monday() as i64
            - first.weekday().num_days_from_monday() as i64)
            % 7;
        let dom = 1 + offset as u32 + (ord as u32 - 1) * 7;
        (dom <= days_in_month)
            .then(|| first.with_day(dom))
            .flatten()
    } else {
        let last = first.with_day(days_in_month)?;
        let offset = (7 + last.weekday().num_days_from_monday() as i64
            - day.num_days_from_monday() as i64)
            % 7;
        let dom = days_in_month as i64 - offset - 7 * (ord.unsigned_abs() as i64 - 1);
        (dom >= 1).then(|| first.with_day(dom as u32)).flatten()
    }
}

/// Number of full recurrence periods between two dates, before weekday or
/// day-of-month filtering. This lets an old series seek directly to the view.
fn period_of(rule: &Rule, first: NaiveDate, target: NaiveDate) -> i64 {
    let days = (target - first).num_days();
    let months = 12 * i64::from(target.year() - first.year()) + i64::from(target.month())
        - i64::from(first.month());
    let distance = match rule.freq {
        Freq::Daily => days,
        Freq::Weekly => (days + i64::from(first.weekday().num_days_from_monday())).div_euclid(7),
        Freq::Monthly => months,
        Freq::Yearly => i64::from(target.year() - first.year()),
    };
    distance.max(0) / rule.interval
}

fn dates_in_period(rule: &Rule, first: NaiveDate, period: i64) -> Vec<NaiveDate> {
    let step = period * rule.interval;
    match rule.freq {
        Freq::Daily => first
            .checked_add_days(Days::new(step as u64))
            .into_iter()
            .collect(),
        Freq::Weekly => {
            let anchor = i64::from(first.weekday().num_days_from_monday());
            (0..7)
                .filter_map(|day| {
                    let delta = step * 7 + day - anchor;
                    if delta < 0 {
                        return None;
                    }
                    let date = first.checked_add_days(Days::new(delta as u64))?;
                    let matches = if rule.bydays.is_empty() {
                        first.weekday() == date.weekday()
                    } else {
                        rule.bydays.iter().any(|(_, d)| *d == date.weekday())
                    };
                    matches.then_some(date)
                })
                .collect()
        }
        Freq::Monthly => {
            let month = i64::from(first.year()) * 12 + i64::from(first.month0()) + step;
            let (year, month) = (month.div_euclid(12) as i32, month.rem_euclid(12) as u32 + 1);
            let date = match rule.bydays.first() {
                Some(&(ordinal, weekday)) => nth_weekday(year, month, ordinal, weekday),
                None => NaiveDate::from_ymd_opt(year, month, first.day()),
            };
            date.filter(|d| *d >= first).into_iter().collect()
        }
        Freq::Yearly => NaiveDate::from_ymd_opt(
            (i64::from(first.year()) + step) as i32,
            first.month(),
            first.day(),
        )
        .into_iter()
        .collect(),
    }
}

/// Count nominal dates preceding the first requested period. Missing days
/// (February 29, or the 31st of a month) do not consume COUNT. Gregorian
/// dates repeat after 400 years, bounding work even for large COUNT values.
fn preceding_count(rule: &Rule, first: NaiveDate, periods: i64, count: usize) -> usize {
    if periods == 0 {
        return 0;
    }
    match rule.freq {
        Freq::Daily => periods as usize,
        Freq::Weekly => {
            dates_in_period(rule, first, 0).len()
                + (periods as usize - 1) * dates_in_period(rule, first, 1).len()
        }
        Freq::Monthly | Freq::Yearly => {
            let cycle = if rule.freq == Freq::Monthly {
                4800
            } else {
                400
            };
            // Count period 0 separately: its ordinal weekday can precede DTSTART.
            let rest = periods - 1;
            let mut n = dates_in_period(rule, first, 0).len();
            let mut cycle_count = 0;
            for p in 1..=rest.min(cycle) {
                let size = dates_in_period(rule, first, p).len();
                cycle_count += size;
                if rest < cycle || p <= rest % cycle {
                    n += size;
                }
                if n >= count || cycle_count >= count {
                    return count;
                }
            }
            n + (rest / cycle) as usize * cycle_count
        }
    }
}

struct Series<'a> {
    rrule: &'a str,
    start: i64,
    duration: i64,
    uid: Option<&'a str>,
    tzid: Option<&'a str>,
    raw: Option<&'a str>,
    sequence: i64,
    invite_exceptions: &'a [InviteException],
    synced: bool,
    all_day: bool,
}

/// Calendar views and reminders use the same series, dates and exceptions.
/// Unsupported rules retain their master-only fallback.
pub fn expand(row: &SyncRow, window_start: i64, window_end: i64) -> Option<Vec<Occurrence>> {
    let series = Series {
        rrule: row.event.rrule.as_deref()?,
        start: row.event.starts_at,
        duration: row
            .event
            .ends_at
            .map(|e| e.saturating_sub(row.event.starts_at))
            .unwrap_or(1_800_000),
        uid: Some(&row.ical_uid),
        tzid: row.tzid.as_deref(),
        raw: row.ical_raw.as_deref(),
        sequence: row.sequence,
        invite_exceptions: &row.invite_exceptions,
        synced: !row.dirty,
        all_day: row.event.all_day,
    };
    std::panic::catch_unwind(|| expand_window(series, window_start, window_end)).unwrap_or_else(
        |_| {
            tracing::warn!("recurrence skipped: expansion panicked");
            None
        },
    )
}

fn expand_window(
    series: Series<'_>,
    window_start: i64,
    window_end: i64,
) -> Option<Vec<Occurrence>> {
    let rule = parse_rule(series.rrule)?;
    if rule.unsupported
        || (rule.freq == Freq::Monthly && rule.bydays.iter().any(|(ord, _)| *ord == 0))
    {
        return None;
    }
    if window_end <= window_start {
        return Some(Vec::new());
    }
    let raw = series.raw.unwrap_or("");
    let lines = unfold(raw);
    let zones = parse_vtimezones(&lines);
    let events = parse_events(&lines, &zones);
    let master = events
        .iter()
        .find(|ev| ev.recurrence_id_ms.is_none() && series.uid.is_none_or(|uid| ev.uid == uid));
    let zone_id = master.and_then(|e| e.tzid.as_deref()).or(series.tzid);
    let zone = EventZone::find(zone_id, &zones)?;
    // An old database may have interpreted a named zone as machine-local.
    // A synced resource has an authoritative DTSTART; unsynced edits already
    // carry the new instant and must not be rolled back by its saved raw copy.
    let remote = master.filter(|_| series.synced);
    let start_ms = remote.map_or(series.start, |ev| ev.starts_at_ms);
    let duration = remote
        .and_then(|ev| ev.ends_at_ms.map(|end| end.saturating_sub(ev.starts_at_ms)))
        .unwrap_or(series.duration);
    let dtstart = zone.wall(start_ms)?;
    let calendar_days = series
        .all_day
        .then(|| {
            let end = zone.wall(start_ms.saturating_add(duration))?;
            Some(Days::new(
                (end.date() - dtstart.date()).num_days().max(1) as u64
            ))
        })
        .flatten();
    let view_end = window_end.min(window_start.max(start_ms).saturating_add(MAX_HORIZON_MS));
    let visible = |start: i64, end: i64| start < view_end && end > window_start;
    let uid = series.uid.or_else(|| master.map(|ev| ev.uid.as_str()));
    let mut excluded: HashSet<i64> = master
        .into_iter()
        .flat_map(|ev| ev.exdates.iter().copied())
        .collect();
    let mut occurrences = Vec::new();
    let bundled = events
        .iter()
        .filter(|e| uid == Some(e.uid.as_str()))
        .filter_map(|e| {
            Some(InviteException {
                original: e.recurrence_id_ms?,
                start: e.starts_at_ms,
                end: e.ends_at_ms,
                sequence: e.sequence,
                cancelled: e.status.as_deref() == Some("CANCELLED")
                    || e.method.as_deref() == Some("CANCEL"),
            })
        });
    let mut overrides: HashMap<i64, InviteException> = HashMap::new();
    for change in bundled.chain(
        series
            .invite_exceptions
            .iter()
            .filter(|item| item.sequence >= series.sequence)
            .cloned(),
    ) {
        if overrides.get(&change.original).is_some_and(|previous| {
            (previous.sequence, previous.cancelled) > (change.sequence, change.cancelled)
        }) {
            continue;
        }
        overrides.insert(change.original, change);
    }
    for change in overrides.into_values() {
        excluded.insert(change.original);
        let end = change.end.unwrap_or(change.start.saturating_add(duration));
        if !change.cancelled && visible(change.start, end) {
            occurrences.push(Occurrence {
                start: change.start,
                end,
            });
        }
    }
    let lookback = if calendar_days.is_some() {
        duration.saturating_add(86_400_000)
    } else {
        duration
    };
    let earliest_ms = window_start.saturating_sub(lookback.max(0)).max(start_ms);
    let last_ms = view_end.min(rule.until_ms.unwrap_or(i64::MAX));
    if earliest_ms <= last_ms {
        let first_date = dtstart.date();
        let first_period = period_of(&rule, first_date, zone.wall(earliest_ms)?.date());
        let last_period = period_of(&rule, first_date, zone.wall(last_ms)?.date());
        let mut seen = rule.count.map_or(0, |count| {
            let nominal = preceding_count(&rule, first_date, first_period, count);
            // Most windows are nowhere near COUNT. Only when a gap could move
            // its cutoff into this window do we need to check historical wall
            // times. Stop as soon as COUNT real occurrences have been seen.
            if first_period == 0
                || count <= 1
                || matches!(zone, EventZone::Named(chrono_tz::UTC))
                || preceding_count(&rule, first_date, last_period + 1, count) < count
            {
                return nominal;
            }
            (0..first_period)
                .flat_map(|period| dates_in_period(&rule, first_date, period))
                .filter(|day| zone.to_ms(day.and_time(dtstart.time())).is_some())
                .take(count)
                .count()
        });
        'series: for period in first_period..=last_period {
            for day in dates_in_period(&rule, first_date, period) {
                if rule.count.is_some_and(|c| seen >= c) {
                    break 'series;
                }
                let Some(start) = zone.to_ms(day.and_time(dtstart.time())) else {
                    continue;
                };
                seen += 1;
                if rule.until_ms.is_some_and(|until| start > until) {
                    break 'series;
                }
                let end = match calendar_days {
                    Some(days) => day
                        .checked_add_days(days)
                        .and_then(|d| zone.to_ms(d.and_time(dtstart.time())))
                        .unwrap_or_else(|| start.saturating_add(duration)),
                    None => start.saturating_add(duration),
                };
                if !excluded.contains(&start) && visible(start, end) {
                    occurrences.push(Occurrence { start, end });
                    if occurrences.len() >= MAX_OCCURRENCES {
                        break 'series;
                    }
                }
            }
        }
    }
    occurrences.sort_unstable_by_key(|occ| occ.start);
    occurrences.truncate(MAX_OCCURRENCES);
    Some(occurrences)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveDateTime, TimeZone};

    fn expand(
        rrule: &str,
        start: i64,
        duration: i64,
        raw: Option<&str>,
        from: i64,
        to: i64,
    ) -> Option<Vec<Occurrence>> {
        expand_window(
            Series {
                rrule,
                start,
                duration,
                raw,
                uid: None,
                tzid: None,
                sequence: 0,
                invite_exceptions: &[],
                synced: false,
                all_day: false,
            },
            from,
            to,
        )
    }
    fn to_local_naive(ms: i64) -> Option<NaiveDateTime> {
        EventZone::Floating.wall(ms)
    }
    use chrono::NaiveDate;

    fn local_ms(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> i64 {
        chrono::Local
            .from_local_datetime(
                &NaiveDate::from_ymd_opt(y, mo, d)
                    .unwrap()
                    .and_hms_opt(h, mi, 0)
                    .unwrap(),
            )
            .earliest()
            .unwrap()
            .timestamp_millis()
    }

    const HOUR: i64 = 3_600_000;
    const DAY: i64 = 86_400_000;

    #[test]
    fn daily_count() {
        let start = local_ms(2026, 7, 1, 9, 0);
        let occ = expand("FREQ=DAILY;COUNT=3", start, HOUR, None, 0, start + 30 * DAY).unwrap();
        assert_eq!(occ.len(), 3);
        assert_eq!(occ[0].start, start);
        assert_eq!(occ[2].start, local_ms(2026, 7, 3, 9, 0));
        assert_eq!(occ[0].end - occ[0].start, HOUR);
    }

    #[test]
    fn weekly_byday_interval() {
        // Wed Jul 1 2026; every 2 weeks on Mon+Fri.
        let start = local_ms(2026, 7, 1, 10, 0);
        let occ = expand(
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,FR",
            start,
            HOUR,
            None,
            0,
            local_ms(2026, 8, 1, 0, 0),
        )
        .unwrap();
        // Week of Jun 29: Fri Jul 3 (Mon Jun 29 predates dtstart). Then week
        // of Jul 13: Mon 13, Fri 17. Then week of Jul 27: Mon 27, Fri 31.
        let starts: Vec<i64> = occ.iter().map(|o| o.start).collect();
        assert_eq!(
            starts,
            vec![
                local_ms(2026, 7, 3, 10, 0),
                local_ms(2026, 7, 13, 10, 0),
                local_ms(2026, 7, 17, 10, 0),
                local_ms(2026, 7, 27, 10, 0),
                local_ms(2026, 7, 31, 10, 0),
            ]
        );
    }

    #[test]
    fn weekly_keeps_wall_clock_across_dst() {
        // Weekly on the dtstart weekday from late October (DST ends Oct 25
        // 2026 in Europe; if the host TZ has no DST this still passes since
        // wall-clock arithmetic is used throughout).
        let start = local_ms(2026, 10, 20, 9, 0);
        let occ = expand(
            "FREQ=WEEKLY;COUNT=3",
            start,
            HOUR,
            None,
            0,
            start + 40 * DAY,
        )
        .unwrap();
        assert_eq!(occ.len(), 3);
        for (i, o) in occ.iter().enumerate() {
            let dt = to_local_naive(o.start).unwrap();
            assert_eq!(
                dt.time(),
                chrono::NaiveTime::from_hms_opt(9, 0, 0).unwrap(),
                "occ {i}"
            );
        }
    }

    #[test]
    fn monthly_ordinal_and_last() {
        // 2nd Tuesday monthly from Jul 2026.
        let start = local_ms(2026, 7, 14, 15, 0);
        let occ = expand(
            "FREQ=MONTHLY;BYDAY=2TU;COUNT=3",
            start,
            HOUR,
            None,
            0,
            start + 200 * DAY,
        )
        .unwrap();
        let starts: Vec<i64> = occ.iter().map(|o| o.start).collect();
        assert_eq!(
            starts,
            vec![
                local_ms(2026, 7, 14, 15, 0),
                local_ms(2026, 8, 11, 15, 0),
                local_ms(2026, 9, 8, 15, 0),
            ]
        );
        // Last Friday.
        let start = local_ms(2026, 7, 31, 8, 0);
        let occ = expand(
            "FREQ=MONTHLY;BYDAY=-1FR;COUNT=2",
            start,
            HOUR,
            None,
            0,
            start + 100 * DAY,
        )
        .unwrap();
        assert_eq!(occ[1].start, local_ms(2026, 8, 28, 8, 0));
    }

    #[test]
    fn monthly_day_31_skips_short_months() {
        let start = local_ms(2026, 1, 31, 12, 0);
        let occ = expand(
            "FREQ=MONTHLY;COUNT=4",
            start,
            HOUR,
            None,
            0,
            start + 200 * DAY,
        )
        .unwrap();
        let starts: Vec<i64> = occ.iter().map(|o| o.start).collect();
        // Feb/Apr have no 31st; COUNT applies to emitted candidates.
        assert_eq!(
            starts,
            vec![
                local_ms(2026, 1, 31, 12, 0),
                local_ms(2026, 3, 31, 12, 0),
                local_ms(2026, 5, 31, 12, 0),
                local_ms(2026, 7, 31, 12, 0),
            ]
        );
    }

    #[test]
    fn until_bound_is_inclusive() {
        let start = local_ms(2026, 7, 1, 9, 0);
        let until = chrono::Local
            .timestamp_millis_opt(local_ms(2026, 7, 3, 9, 0))
            .earliest()
            .unwrap()
            .with_timezone(&chrono::Utc)
            .format("%Y%m%dT%H%M%SZ")
            .to_string();
        let occ = expand(
            &format!("FREQ=DAILY;UNTIL={until}"),
            start,
            HOUR,
            None,
            0,
            start + 30 * DAY,
        )
        .unwrap();
        assert_eq!(occ.len(), 3);
    }

    #[test]
    fn exdate_and_override() {
        let start = local_ms(2026, 7, 6, 9, 0); // Monday
        let ex = chrono::Local
            .timestamp_millis_opt(local_ms(2026, 7, 13, 9, 0))
            .earliest()
            .unwrap()
            .with_timezone(&chrono::Utc)
            .format("%Y%m%dT%H%M%SZ")
            .to_string();
        let ovr_orig = chrono::Local
            .timestamp_millis_opt(local_ms(2026, 7, 20, 9, 0))
            .earliest()
            .unwrap()
            .with_timezone(&chrono::Utc)
            .format("%Y%m%dT%H%M%SZ")
            .to_string();
        let raw = format!(
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:m1\r\nDTSTART:20260706T090000\r\nRRULE:FREQ=WEEKLY\r\nEXDATE:{ex}\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:m1\r\nRECURRENCE-ID:{ovr_orig}\r\nDTSTART:20260721T140000\r\nDTEND:20260721T150000\r\nSUMMARY:moved\r\nEND:VEVENT\r\nEND:VCALENDAR"
        );
        let occ = expand(
            "FREQ=WEEKLY",
            start,
            HOUR,
            Some(&raw),
            0,
            local_ms(2026, 7, 28, 0, 0),
        )
        .unwrap();
        let starts: Vec<i64> = occ.iter().map(|o| o.start).collect();
        assert!(starts.contains(&local_ms(2026, 7, 6, 9, 0)));
        assert!(
            !starts.contains(&local_ms(2026, 7, 13, 9, 0)),
            "EXDATE skipped"
        );
        assert!(
            !starts.contains(&local_ms(2026, 7, 20, 9, 0)),
            "overridden slot moved"
        );
        assert!(
            starts.contains(&local_ms(2026, 7, 21, 14, 0)),
            "override present"
        );
    }

    #[test]
    fn unsupported_rules_bail_to_master() {
        let start = local_ms(2026, 7, 1, 9, 0);
        assert!(expand("FREQ=WEEKLY;BYSETPOS=2", start, HOUR, None, 0, i64::MAX / 2).is_none());
        assert!(expand("FREQ=HOURLY", start, HOUR, None, 0, i64::MAX / 2).is_none());
        assert!(expand("COUNT=3", start, HOUR, None, 0, i64::MAX / 2).is_none());
        // no FREQ
    }

    #[test]
    fn horizon_and_occurrence_caps() {
        let start = local_ms(2026, 1, 1, 9, 0);
        let occ = expand("FREQ=DAILY", start, HOUR, None, 0, start + 10_000 * DAY).unwrap();
        assert!(occ.len() <= MAX_OCCURRENCES);
        let last = occ.last().unwrap().start;
        assert!(last <= start + MAX_HORIZON_MS);
    }

    #[test]
    fn window_filtering() {
        let start = local_ms(2026, 7, 1, 9, 0);
        let occ = expand(
            "FREQ=DAILY",
            start,
            HOUR,
            None,
            local_ms(2026, 7, 10, 0, 0),
            local_ms(2026, 7, 12, 0, 0),
        )
        .unwrap();
        assert_eq!(occ.len(), 2); // Jul 10 + Jul 11
    }

    #[test]
    fn late_windows_seek_to_the_series_and_keep_its_count() {
        let start = local_ms(1990, 1, 1, 9, 0);
        let from = local_ms(2026, 3, 1, 0, 0);
        let to = local_ms(2026, 4, 1, 0, 0);
        for (rule, expected) in [
            ("FREQ=DAILY", 31),
            ("FREQ=WEEKLY;BYDAY=MO,TH", 9),
            ("FREQ=MONTHLY;BYDAY=2TU", 1),
            ("FREQ=DAILY;COUNT=500", 0),
            ("FREQ=WEEKLY;COUNT=400", 0),
            ("FREQ=MONTHLY;COUNT=400", 0),
        ] {
            let rows = expand(rule, start, HOUR, None, from, to).unwrap();
            assert_eq!(rows.len(), expected, "{rule}");
        }
        let once = expand(
            "FREQ=YEARLY;COUNT=100",
            start,
            HOUR,
            None,
            local_ms(2089, 1, 1, 0, 0),
            local_ms(2091, 1, 1, 0, 0),
        )
        .unwrap();
        assert_eq!(once.len(), 1);
        assert_eq!(once[0].start, local_ms(2089, 1, 1, 9, 0));
        // Only valid leap-day instances count, across the 400-year seek cycle.
        let leap = expand(
            "FREQ=YEARLY;COUNT=98",
            local_ms(1600, 2, 29, 9, 0),
            HOUR,
            None,
            local_ms(2000, 1, 1, 0, 0),
            local_ms(2005, 1, 1, 0, 0),
        )
        .unwrap();
        assert_eq!(
            leap.iter().map(|o| o.start).collect::<Vec<_>>(),
            vec![local_ms(2000, 2, 29, 9, 0)]
        );
    }

    #[test]
    fn named_zone_remains_on_its_own_clock_and_exceptions_use_their_zones() {
        let raw = "BEGIN:VCALENDAR
BEGIN:VEVENT
UID:team
DTSTART;TZID=Europe/Berlin:20180305T090000
DTEND;TZID=Europe/Berlin:20180305T100000
RRULE:FREQ=WEEKLY
EXDATE;TZID=Europe/Berlin:20260316T090000
END:VEVENT
BEGIN:VEVENT
UID:team
RECURRENCE-ID;TZID=Europe/Berlin:20260323T090000
DTSTART;TZID=America/New_York:20260324T100000
DTEND;TZID=America/New_York:20260324T110000
END:VEVENT
END:VCALENDAR";
        let utc = |s| parse_dt(s).unwrap().0;
        let events = crate::calendar::parse_ics_guarded(raw);
        assert_eq!(
            events.len(),
            1,
            "a mailed exception must not overwrite its master"
        );
        assert_eq!(events[0].ical_raw.as_deref(), Some(raw));
        assert_eq!(events[0].starts_at_ms, utc("20180305T080000Z"));
        let from = utc("20260309T000000Z");
        let to = utc("20260331T000000Z");
        let occ = expand_window(
            Series {
                rrule: "FREQ=WEEKLY",
                start: utc("20180305T140000Z"),
                duration: HOUR,
                raw: Some(raw),
                uid: Some("team"),
                tzid: Some("Europe/Berlin"),
                sequence: 0,
                invite_exceptions: &[],
                synced: true,
                all_day: false,
            },
            from,
            to,
        )
        .unwrap();
        let starts: Vec<_> = occ.iter().map(|o| o.start).collect();
        assert_eq!(
            starts,
            [
                utc("20260309T080000Z"), // America has switched, Berlin has not
                utc("20260324T140000Z"), // exception moved to New York time
                utc("20260330T070000Z"), // Berlin has also switched
            ]
        );
        assert!(occ.iter().all(|o| o.end - o.start == HOUR));
    }

    #[test]
    fn a_missing_spring_clock_hour_does_not_use_up_count() {
        let utc = |s| parse_dt(s).unwrap().0;
        let start = utc("20260307T073000Z"); // 02:30 New York, no 02:30 on March 8
        let series = Series {
            rrule: "FREQ=DAILY;COUNT=3",
            start,
            duration: HOUR,
            raw: None,
            uid: None,
            tzid: Some("America/New_York"),
            sequence: 0,
            invite_exceptions: &[],
            synced: true,
            all_day: false,
        };
        let last = utc("20260310T063000Z");
        assert_eq!(
            expand_window(series, last, last + HOUR).unwrap(),
            [Occurrence {
                start: last,
                end: last + HOUR
            }]
        );
    }

    #[test]
    fn moved_occurrence_appears_in_its_new_window_even_if_the_series_has_ended() {
        let raw = "BEGIN:VCALENDAR
BEGIN:VEVENT
UID:test
DTSTART:20000103T080000Z
RRULE:FREQ=WEEKLY;COUNT=2
END:VEVENT
BEGIN:VEVENT
UID:test
RECURRENCE-ID:20000110T080000Z
DTSTART:20260312T090000Z
END:VEVENT
END:VCALENDAR";
        let utc = |s| parse_dt(s).unwrap().0;
        let occ = expand(
            "FREQ=WEEKLY;COUNT=2",
            utc("20000103T080000Z"),
            HOUR,
            Some(raw),
            utc("20260312T000000Z"),
            utc("20260313T000000Z"),
        )
        .unwrap();
        assert_eq!(
            occ,
            [Occurrence {
                start: utc("20260312T090000Z"),
                end: utc("20260312T100000Z")
            }]
        );
    }

    #[test]
    fn expired_masters_do_not_crowd_an_active_series_out_of_calendar_or_reminder_queries() {
        use crate::db::{repo::calendar, testutil};
        let c = testutil::conn();
        testutil::seed_account(&c);
        let first = parse_dt("20200101T080000Z").unwrap().0;
        c.execute(
            "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<501)
            INSERT INTO calendar_events (account_id,ical_uid,starts_at,ends_at,rrule,tzid)
            SELECT 1,'old-'||i,?1,?2,'FREQ=DAILY;COUNT=1','UTC' FROM n",
            [first, first + HOUR],
        )
        .unwrap();
        c.execute(
            "INSERT INTO calendar_events (account_id,ical_uid,starts_at,ends_at,rrule,tzid)
            VALUES (1,'active',?1,?2,'FREQ=DAILY','UTC')",
            [first, first + HOUR],
        )
        .unwrap();
        let expected = parse_dt("20260312T080000Z").unwrap().0;
        let now = expected - 10 * 60_000;
        let masters = calendar::recurring_masters(&c, expected + 1).unwrap();
        let due: Vec<_> = masters
            .iter()
            .flat_map(|m| super::expand(m, now, expected + 1).unwrap())
            .collect();
        assert_eq!(
            due,
            [Occurrence {
                start: expected,
                end: expected + HOUR
            }]
        );
        assert!(
            calendar::upcoming_for_notify(&c, first - 1, 10_000)
                .unwrap()
                .is_empty(),
            "recurring masters only notify through their expanded dates"
        );
    }

    #[test]
    fn huge_interval_yields_only_the_first_occurrence() {
        let start = local_ms(2026, 7, 1, 9, 0);
        for freq in ["DAILY", "WEEKLY", "MONTHLY", "YEARLY"] {
            for interval in ["4294967295", "1000000000", "99999999999999999999999"] {
                let rule = format!("FREQ={freq};INTERVAL={interval}");
                let occ = expand(&rule, start, HOUR, None, i64::MIN, i64::MAX).unwrap();
                assert_eq!(occ.len(), 1, "{rule}");
                assert_eq!(occ[0].start, start, "{rule}");
            }
        }
        assert_eq!(parse_rule("FREQ=DAILY;INTERVAL=0").unwrap().interval, 1);
        assert_eq!(parse_rule("FREQ=DAILY;INTERVAL=-5").unwrap().interval, 1);
        assert_eq!(
            parse_rule("FREQ=DAILY;INTERVAL=4294967295")
                .unwrap()
                .interval,
            MAX_INTERVAL
        );
    }

    #[test]
    fn far_future_and_malformed_rules_expand_without_panic() {
        // Series starting at the edges of chrono's range, where any date
        // step overflows; malformed BYDAY tokens must not panic either.
        let max_ms = chrono::NaiveDate::MAX
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_millis();
        let min_ms = chrono::NaiveDate::MIN
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_millis();
        // The last and first representable UTC instants: shifting them to
        // local time leaves chrono's range on any machine east (resp. west)
        // of UTC, which `naive_local()` turns into a panic.
        let max_end_ms = chrono::NaiveDate::MAX
            .and_hms_milli_opt(23, 59, 59, 999)
            .unwrap()
            .and_utc()
            .timestamp_millis();
        let starts = [
            max_ms - 400 * DAY,
            max_ms - 2 * DAY,
            max_ms,
            max_end_ms,
            min_ms,
            min_ms + 2 * DAY,
            i64::MAX,
            i64::MIN,
        ];
        let rules = [
            "FREQ=DAILY",
            "FREQ=DAILY;INTERVAL=4294967295",
            "FREQ=WEEKLY;INTERVAL=4294967295",
            "FREQ=WEEKLY;BYDAY=MO,SU",
            "FREQ=MONTHLY;INTERVAL=4294967295",
            "FREQ=MONTHLY;BYDAY=-1FR",
            "FREQ=YEARLY;INTERVAL=4294967295",
            "FREQ=YEARLY;COUNT=18446744073709551615",
            "FREQ=DAILY;UNTIL=99991231T000000Z",
        ];
        for start in starts {
            for rule in rules {
                for duration in [HOUR, i64::MAX] {
                    // An in-range window end keeps the horizon representable,
                    // so the date steps themselves hit chrono's limit.
                    for window_end in [i64::MAX, max_ms - DAY] {
                        let _ = expand(rule, start, duration, None, i64::MIN, window_end);
                    }
                }
            }
        }
        let start = local_ms(2026, 7, 1, 9, 0);
        for rule in [
            "FREQ=WEEKLY;BYDAY=éa",
            "FREQ=WEEKLY;BYDAY=é",
            "FREQ=MONTHLY;BYDAY=2147483647MO",
            "FREQ=MONTHLY;BYDAY=-2147483648MO",
        ] {
            assert!(
                expand(rule, start, HOUR, None, 0, i64::MAX).is_none(),
                "{rule}"
            );
        }
    }
}
