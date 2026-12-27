//! Changes to Zoom meetings that exist: written down together with the event's
//! own change, and repeated until Zoom answers. Repeating is harmless: an
//! update carries everything that is wanted, and a meeting that is already gone
//! counts as deleted. Creating isn't, see `Core::make_zoom_meeting`.

use crate::calendar::stuck::{self, StuckChange, TELL_AFTER};
use crate::error::{CoreError, Result};
use crate::events::CoreEvent;
use crate::models::now_ms;
use crate::zoom::MeetingDetails;
use crate::{Core, SyncRole};
use rusqlite::{Connection, params};
use std::time::Duration;

const FIRST_WAIT: i64 = 30_000;
const LONGEST_WAIT: i64 = 3_600_000;

struct Waiting {
    meeting: String,
    topic: Option<String>,
    agenda: Option<String>,
    start_ms: i64,
    end_ms: i64,
    deleted: bool,
    version: i64,
    tries: i64,
    fenced: bool,
}

/// Note what the meeting has to become; `None` when it has to go. It replaces
/// an earlier note, so an old state never follows a newer one.
pub(crate) fn note(
    conn: &Connection,
    meeting: &str,
    title: Option<&str>,
    details: Option<&MeetingDetails<'_>>,
) -> Result<()> {
    conn.execute(
        "INSERT INTO zoom_changes (meeting, topic, agenda, start_ms, end_ms, deleted)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (meeting) DO UPDATE SET topic = excluded.topic, agenda = excluded.agenda,
             start_ms = excluded.start_ms, end_ms = excluded.end_ms, deleted = excluded.deleted,
             version = version + 1, tries = 0, next_at = 0, fenced = 0",
        params![
            meeting,
            details.map(|d| d.topic).or(title),
            details.and_then(|d| d.agenda),
            details.map_or(0, |d| d.start_ms),
            details.map_or(0, |d| d.end_ms),
            details.is_none(),
        ],
    )?;
    Ok(())
}

/// Try all of them again now, for example after signing in to Zoom.
pub(crate) fn hurry(conn: &Connection) -> Result<()> {
    conn.execute("UPDATE zoom_changes SET next_at = 0", [])?;
    Ok(())
}

fn due(conn: &Connection, now: i64) -> Result<Vec<Waiting>> {
    let mut stmt = conn.prepare(
        "SELECT meeting, topic, agenda, start_ms, end_ms, deleted, version, tries, fenced
         FROM zoom_changes WHERE next_at <= ?1 ORDER BY meeting",
    )?;
    let rows = stmt.query_map([now], |r| {
        Ok(Waiting {
            meeting: r.get(0)?,
            topic: r.get(1)?,
            agenda: r.get(2)?,
            start_ms: r.get(3)?,
            end_ms: r.get(4)?,
            deleted: r.get(5)?,
            version: r.get(6)?,
            tries: r.get(7)?,
            fenced: r.get(8)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

impl Core {
    /// Bring what is due to Zoom. Returns why `meeting` isn't done, if it
    /// isn't.
    pub(crate) async fn push_zoom_changes(&self, meeting: Option<&str>) -> Result<Option<String>> {
        if self.role == SyncRole::Replica {
            return Ok(None);
        }
        // One at a time, or an older state could arrive last.
        let _turn = self.zoom.changing.lock().await;
        let mut why = None;
        let waiting = self.db.read(|c| due(c, now_ms())).await?;
        for w in waiting {
            let Err(e) = self.push_zoom_change(&w).await else {
                let (id, version) = (w.meeting, w.version);
                let cleared = self
                    .db
                    .write(move |c| {
                        c.execute(
                            "DELETE FROM zoom_changes WHERE meeting = ?1 AND version = ?2",
                            params![id, version],
                        )?;
                        stuck::clear(c, &format!("zoom:{id}"))
                    })
                    .await?;
                if cleared {
                    self.bus.emit(CoreEvent::ChangeStuck(None));
                }
                continue;
            };
            tracing::warn!("zoom: a meeting's change has to wait: {e}");
            if meeting == Some(w.meeting.as_str()) {
                why = Some(e.to_string());
            }
            let news = self.zoom_change_failed(w, &e).await?;
            if let Some(change) = news {
                self.bus.emit(CoreEvent::ChangeStuck(Some(change)));
            }
        }
        Ok(why)
    }

    async fn push_zoom_change(&self, w: &Waiting) -> Result<()> {
        if let Some(fence) = self.send_fence.as_ref().filter(|_| !w.fenced) {
            // A server that was replaced must not undo what its successor did.
            fence.before_outside_change().await?;
            let (id, version) = (w.meeting.clone(), w.version);
            self.db
                .write(move |c| {
                    c.execute(
                        "UPDATE zoom_changes SET fenced = 1 WHERE meeting = ?1 AND version = ?2",
                        params![id, version],
                    )?;
                    Ok(())
                })
                .await?;
        }
        if w.deleted {
            return self.zoom.delete_meeting(&w.meeting).await;
        }
        let details = MeetingDetails {
            topic: w.topic.as_deref().unwrap_or_default(),
            agenda: w.agenda.as_deref(),
            start_ms: w.start_ms,
            end_ms: w.end_ms,
        };
        self.zoom.update_meeting(&w.meeting, &details).await
    }

    async fn zoom_change_failed(&self, w: Waiting, e: &CoreError) -> Result<Option<StuckChange>> {
        // Being offline says nothing about the change.
        let tries = w.tries + i64::from(!matches!(e, CoreError::Offline));
        let wait = (FIRST_WAIT << tries.clamp(1, 10).saturating_sub(1)).min(LONGEST_WAIT);
        let change = StuckChange {
            id: format!("zoom:{}", w.meeting),
            service: "zoom".into(),
            change: if w.deleted { "delete" } else { "update" }.into(),
            title: w.topic,
            error: e.to_string(),
            since: now_ms(),
        };
        self.db
            .write(move |c| {
                c.execute(
                    "UPDATE zoom_changes SET tries = ?3, next_at = ?4
                     WHERE meeting = ?1 AND version = ?2",
                    params![w.meeting, w.version, tries, now_ms() + wait],
                )?;
                Ok((tries >= TELL_AFTER && stuck::tell(c, &change)?).then_some(change))
            })
            .await
    }

    /// Repeats what didn't get through, also from before a restart.
    pub(crate) async fn zoom_change_loop(&self) {
        loop {
            if let Err(e) = self.push_zoom_changes(None).await {
                tracing::warn!("zoom: meeting changes: {e}");
            }
            let next: Option<i64> = self
                .db
                .read(|c| {
                    Ok(c.query_row("SELECT MIN(next_at) FROM zoom_changes", [], |r| r.get(0))?)
                })
                .await
                .unwrap_or(None);
            let wait = next.map_or(LONGEST_WAIT, |at| {
                (at - now_ms()).clamp(1_000, LONGEST_WAIT)
            });
            tokio::select! {
                () = self.zoom.wake.notified() => {}
                () = tokio::time::sleep(Duration::from_millis(wait as u64)) => {}
            }
        }
    }

    /// After the event's change is saved: do it now, or leave it to the loop
    /// when a device waits for its answer.
    pub(crate) async fn zoom_change_noted(&self, meeting: &str) -> Option<String> {
        let why = match self.device_op() {
            Some(_) => None,
            None => self
                .push_zoom_changes(Some(meeting))
                .await
                .unwrap_or_else(|e| Some(e.to_string())),
        };
        self.zoom.wake.notify_one();
        why
    }
}
