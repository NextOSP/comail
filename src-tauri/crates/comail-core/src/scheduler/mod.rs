//! Wakes snoozed threads and nudges account actors when timed actions
//! (send-later, undo-send windows) come due. Timers are app-local: anything
//! past due fires on the next tick or at launch.

use crate::db::Db;
use crate::db::repo;
use crate::events::{CoreEvent, EventBus};
use crate::models::now_ms;
use futures::FutureExt;
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use tokio::sync::RwLock;

use crate::caldav::task::CalTaskHandle;
use crate::sync::engine::{AccountHandle, SyncCmd};

const TICK_SECS: u64 = 5;

pub(crate) fn spawn(
    tasks: &crate::tasks::Tasks,
    db: Db,
    bus: EventBus,
    handles: Arc<RwLock<HashMap<i64, AccountHandle>>>,
    cal_handles: Arc<RwLock<HashMap<i64, CalTaskHandle>>>,
) -> tokio::task::JoinHandle<()> {
    tasks.spawn(async move {
        let mut nudged_until: i64 = 0;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(TICK_SECS)).await;
            // A panic in one tick (e.g. on hostile calendar data) must not end
            // the loop: snooze wake-ups, send-later and reminders all ride on it.
            let ticked =
                AssertUnwindSafe(tick(&db, &bus, &handles, &cal_handles, &mut nudged_until))
                    .catch_unwind()
                    .await;
            if ticked.is_err() {
                // Fixed text: the panic payload may quote message content.
                tracing::error!("scheduler tick panicked; continuing");
            }
        }
    })
}

pub(crate) async fn tick(
    db: &Db,
    bus: &EventBus,
    handles: &RwLock<HashMap<i64, AccountHandle>>,
    cal_handles: &RwLock<HashMap<i64, CalTaskHandle>>,
    nudged_until: &mut i64,
) {
    let now = now_ms();

    // 0. What a computer's move left for messages that have arrived since.
    if let Ok(thread_ids) = db
        .write(move |conn| crate::moving::server::apply_marks(conn, now))
        .await
        && !thread_ids.is_empty()
    {
        bus.emit(CoreEvent::MailUpdated { thread_ids });
    }

    // 1. Wake snoozed threads.
    let woken = db.read(move |conn| repo::snoozes::woken(conn, now)).await;
    if let Ok(woken) = woken {
        for thread_id in woken {
            let res = db
                .write(move |conn| {
                    let tx = conn.transaction()?;
                    let woke = repo::snoozes::wake(&tx, thread_id, now)?;
                    tx.commit()?;
                    Ok(woke)
                })
                .await;
            if matches!(res, Ok(true)) {
                bus.emit(CoreEvent::ThreadWoke { thread_id });
            }
        }
    }

    // 1b. Follow-up reminders (#188): a reply drops one; one still
    // unanswered at its time brings the thread back to the inbox.
    let follow_ups = db
        .write(move |conn| {
            let answered = repo::follow_ups::clear_answered(conn)?;
            let due = repo::follow_ups::fire_due(conn, now)?;
            Ok((answered, due))
        })
        .await;
    if let Ok((answered, due)) = follow_ups {
        if !answered.is_empty() {
            bus.emit(CoreEvent::MailUpdated {
                thread_ids: answered,
            });
        }
        for thread_id in due {
            bus.emit(CoreEvent::FollowUpDue { thread_id });
        }
    }

    // 2. Nudge actors when a timed pending action becomes due.
    if let Ok(Some(due_at)) = db.read(|conn| repo::actions::next_due_at(conn)).await
        && due_at <= now
        && due_at > *nudged_until - 60_000
    {
        *nudged_until = now;
        for handle in handles.read().await.values() {
            handle.send(SyncCmd::RunActions);
        }
        for handle in cal_handles.read().await.values() {
            handle.nudge();
        }
    }

    // 3. Meeting reminders: fire once per occurrence inside the lead
    // window. Recurring events are covered because list_events
    // expansion is not needed here - the notified_at gate compares
    // against each occurrence start via upcoming_for_notify + the
    // expander below for recurring masters.
    let lead_min = db
        .read(|conn| Ok(repo::settings::get(conn)?.meeting_notify_lead_minutes))
        .await
        .unwrap_or(0);
    if lead_min > 0 {
        let lead_ms = lead_min * 60_000;
        if let Ok(due) = db
            .read(move |conn| repo::calendar::upcoming_for_notify(conn, now, lead_ms))
            .await
        {
            for ev in due {
                let event_id = ev.id;
                let occurrence_start = ev.starts_at;
                let _ = db
                    .write(move |conn| {
                        repo::calendar::set_notified(conn, event_id, occurrence_start)
                    })
                    .await;
                bus.emit(CoreEvent::EventReminder {
                    event: ev,
                    occurrence_start,
                });
            }
        }
        // Recurring masters: check the next occurrence explicitly.
        if let Ok(masters) = db
            .read(move |conn| repo::calendar::recurring_masters(conn, now + lead_ms + 1))
            .await
        {
            for m in masters {
                // Same gates as upcoming_for_notify: cancelled series
                // (incl. CANCEL tombstones) and declined invites are
                // silent.
                if m.event.all_day
                    || m.event.status.as_deref() == Some("CANCELLED")
                    || m.event.rsvp_status.as_deref() == Some("DECLINED")
                {
                    continue;
                }
                let next = match crate::caldav::rrule::expand(&m, now, now + lead_ms + 1) {
                    Some(occs) => occs.into_iter().find(|occ| occ.start > now),
                    None if m.event.starts_at > now && m.event.starts_at <= now + lead_ms => {
                        Some(crate::caldav::rrule::Occurrence {
                            start: m.event.starts_at,
                            end: m
                                .event
                                .ends_at
                                .unwrap_or(m.event.starts_at.saturating_add(1_800_000)),
                        })
                    }
                    None => None,
                };
                let Some(next) = next else {
                    continue;
                };
                let already = db
                    .read({
                        let id = m.event.id;
                        move |conn| {
                            Ok(conn.query_row(
                                "SELECT COALESCE(notified_at, 0) FROM calendar_events WHERE id = ?1",
                                rusqlite::params![id],
                                |r| r.get::<_, i64>(0),
                            )?)
                        }
                    })
                    .await
                    .unwrap_or(i64::MAX);
                if already >= next.start {
                    continue;
                }
                let event_id = m.event.id;
                let _ = db
                    .write(move |conn| repo::calendar::set_notified(conn, event_id, next.start))
                    .await;
                let mut ev = m.event.clone();
                ev.starts_at = next.start;
                ev.ends_at = Some(next.end);
                bus.emit(CoreEvent::EventReminder {
                    event: ev,
                    occurrence_start: next.start,
                });
            }
        }
    }
}

/// How far ahead to look for the next occurrence of a repeating meeting.
const REMINDER_HORIZON_MS: i64 = 8 * 24 * 60 * 60 * 1000;

/// When the next meeting reminder is due, looking a week ahead for repeating
/// ones. `tick` decides again whether it really fires.
pub(crate) fn next_reminder(
    conn: &rusqlite::Connection,
    now: i64,
) -> crate::error::Result<Option<i64>> {
    let lead_ms = repo::settings::get(conn)?.meeting_notify_lead_minutes * 60_000;
    if lead_ms <= 0 {
        return Ok(None);
    }
    let single: Option<i64> = conn.query_row(
        "SELECT MIN(starts_at) FROM calendar_events
         WHERE deleted = 0 AND all_day = 0 AND rrule IS NULL AND starts_at > ?1
           AND (calendar_id IS NULL OR calendar_id IN (SELECT id FROM calendars WHERE enabled = 1))
           AND COALESCE(status,'') != 'CANCELLED' AND COALESCE(rsvp_status,'') != 'DECLINED'
           AND (notified_at IS NULL OR notified_at < starts_at)",
        [now],
        |r| r.get(0),
    )?;
    let mut starts: Vec<i64> = single.into_iter().collect();
    let until = now + REMINDER_HORIZON_MS;
    for master in repo::calendar::recurring_masters(conn, until)? {
        let event = &master.event;
        if event.all_day
            || event.status.as_deref() == Some("CANCELLED")
            || event.rsvp_status.as_deref() == Some("DECLINED")
        {
            continue;
        }
        let notified: i64 = conn.query_row(
            "SELECT COALESCE(notified_at, 0) FROM calendar_events WHERE id = ?1",
            [event.id],
            |r| r.get(0),
        )?;
        starts.extend(
            crate::caldav::rrule::expand(&master, now, until)
                .into_iter()
                .flatten()
                .map(|occurrence| occurrence.start)
                .find(|start| *start > now && *start > notified),
        );
    }
    Ok(starts.into_iter().min().map(|start| start - lead_ms))
}
