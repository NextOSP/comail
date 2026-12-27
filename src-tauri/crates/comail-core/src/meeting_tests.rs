//! Teams and Zoom meetings against a local fake of both services.

use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::http::{Method, StatusCode, Uri};
use axum::response::IntoResponse;
use serde_json::{Value, json};

use crate::config::Paths;
use crate::db::{repo, testutil};
use crate::models::{Address, CalendarEvent, CreateEventArgs, UpdateEventArgs};
use crate::{Core, CoreOptions, SendFence, SyncRole, graph, replication, zoom};

const START: i64 = 1_800_000_000_000;
const LINK: &str = "https://teams.microsoft.com/meet/123?p=abc";
const ZOOM_LINK: &str = "https://example.zoom.us/j/987654321?pwd=x";
const BLOCK: &str = r#"<div style="width:100%"><span>________________________________________________________________________________</span></div><div class="me-email-text" lang="en-US"><div><span class="me-email-text">Microsoft Teams meeting</span></div><a class="me-email-headline" href="https://teams.microsoft.com/meet/123?p=abc">Join</a></div>"#;

#[derive(Default)]
struct World {
    /// Every request, in order: "METHOD path" and its body.
    calls: Vec<(String, Value)>,
    events: Vec<Value>,
    /// Statuses to answer the next event or meeting writes with.
    failures: Vec<u16>,
    providers: Vec<&'static str>,
    /// Outlook stores the event but ignores the Teams request.
    ignore_teams: bool,
    /// Outlook turns the meeting off on the next change of notes.
    drop_meeting: bool,
    /// The next event write is carried out, but its answer gets lost.
    lose_answer: bool,
    /// Zoom has no such meeting any more.
    gone: bool,
    refreshes: u32,
}

type Shared = Arc<Mutex<World>>;

fn stored_body(notes: &str, teams: bool) -> String {
    format!(
        "<html><head><style>p{{margin:0}}</style></head><body><div class=\"wrap\">{notes}{}</div></body></html>",
        if teams { BLOCK } else { "" }
    )
}

fn merge(event: &mut Value, change: &Value) {
    for (k, v) in change.as_object().unwrap() {
        event[k] = v.clone();
    }
}

fn answer(w: &mut World, method: &Method, path: &str, body: &Value) -> (u16, Value) {
    let write = matches!(*method, Method::POST | Method::PATCH | Method::DELETE);
    if path == "/oauth/token" {
        w.refreshes += 1;
        return (
            200,
            json!({"access_token": format!("access-{}", w.refreshes),
                   "refresh_token": format!("refresh-{}", w.refreshes), "expires_in": 3600}),
        );
    }
    if write && !w.failures.is_empty() {
        let status = w.failures.remove(0);
        return (
            status,
            json!({"error": {"code": "ErrorFixture"}, "message": "fixture refusal"}),
        );
    }
    if path.starts_with("/v2/") {
        return match *method {
            Method::POST => (
                201,
                json!({"id": 987654321, "join_url": ZOOM_LINK, "start_url": "https://zoom.us/s/HOST-SECRET"}),
            ),
            _ if w.gone => (404, json!({"message": "Meeting does not exist"})),
            _ => (204, Value::Null),
        };
    }
    let path = path.trim_start_matches("/v1.0");
    if path == "/me/calendars" {
        return (
            200,
            json!({"value": [{"id": "CAL", "name": "Calendar", "isDefaultCalendar": true, "canEdit": true}]}),
        );
    }
    if path == "/me/calendars/CAL" {
        return (200, json!({"allowedOnlineMeetingProviders": w.providers}));
    }
    if path == "/me/calendars/CAL/calendarView/delta" {
        return (
            200,
            json!({"value": w.events, "@odata.deltaLink":
                format!("{}/me/calendars/CAL/calendarView/delta", graph_base())}),
        );
    }
    if path == "/me/calendars/CAL/events" && *method == Method::GET {
        return (200, json!({"value": w.events}));
    }
    if path == "/me/calendars/CAL/events" {
        let n = w.events.len() + 1;
        let teams = body["isOnlineMeeting"] == true && !w.ignore_teams;
        let mut event = json!({"id": format!("EV{n}"), "type": "singleInstance", "attendees": [],
            "iCalUId": format!("uid-{n}"), "@odata.etag": "v1"});
        merge(&mut event, body);
        event["isOnlineMeeting"] = json!(teams);
        event["onlineMeeting"] = if teams {
            json!({"joinUrl": LINK})
        } else {
            Value::Null
        };
        let notes = body["body"]["content"].as_str().unwrap_or("").to_owned();
        event["body"] = json!({"contentType": "html", "content": stored_body(&notes, teams)});
        w.events.push(event.clone());
        if std::mem::take(&mut w.lose_answer) {
            return (504, json!({}));
        }
        return (201, event);
    }
    if let Some(id) = path.strip_prefix("/me/events/") {
        let at = w.events.iter().position(|e| e["id"] == id);
        let Some(at) = at else {
            return (404, json!({}));
        };
        if *method == Method::DELETE {
            w.events.remove(at);
            return (204, Value::Null);
        }
        if *method == Method::PATCH {
            let mut change = body.clone();
            if change["isOnlineMeeting"] == true {
                change["onlineMeeting"] = json!({"joinUrl": LINK});
            } else if let Some(html) = change["body"]["content"].as_str()
                && (w.drop_meeting || !html.contains(BLOCK))
            {
                w.drop_meeting = false;
                change["isOnlineMeeting"] = json!(false);
                change["onlineMeeting"] = Value::Null;
            }
            change.as_object_mut().unwrap().retain(|_, v| !v.is_null());
            if change["isOnlineMeeting"] == false {
                w.events[at]["onlineMeeting"] = Value::Null;
            }
            merge(&mut w.events[at], &change);
            if std::mem::take(&mut w.lose_answer) {
                return (504, json!({}));
            }
        }
        return (200, w.events[at].clone());
    }
    (500, json!({"unexpected": path}))
}

fn graph_base() -> String {
    graph::TEST_BASE.with(|b| b.borrow().clone()).unwrap()
}

fn point_graph_at(base: &str) {
    let base = format!("{base}/v1.0");
    graph::TEST_BASE.with(|b| *b.borrow_mut() = Some(base));
}

async fn serve() -> (Shared, String) {
    let world: Shared = Arc::new(Mutex::new(World {
        providers: vec!["teamsForBusiness"],
        ..Default::default()
    }));
    let shared = world.clone();
    let app = axum::Router::new().fallback(move |method: Method, uri: Uri, body: Bytes| {
        let shared = shared.clone();
        async move {
            let mut w = shared.lock().unwrap();
            let json: Value = serde_json::from_slice(&body)
                .unwrap_or_else(|_| json!(String::from_utf8_lossy(&body)));
            w.calls
                .push((format!("{method} {}", uri.path()), json.clone()));
            let (status, answer) = answer(&mut w, &method, uri.path(), &json);
            let text = if answer.is_null() {
                String::new()
            } else {
                answer.to_string()
            };
            (StatusCode::from_u16(status).unwrap(), text).into_response()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    point_graph_at(&base);
    (world, base)
}

/// Core with one Microsoft account and Zoom signed in, talking to the fake.
async fn setup(connected: bool) -> (tempfile::TempDir, Core, Shared, String) {
    setup_with(connected, CoreOptions::default()).await
}

async fn setup_with(
    connected: bool,
    options: CoreOptions,
) -> (tempfile::TempDir, Core, Shared, String) {
    let (world, base) = serve().await;
    let dir = tempfile::tempdir().unwrap();
    let mut core = Core::start_with(Paths::for_tests(dir.path()), options)
        .await
        .unwrap();
    core.zoom = zoom::Zoom::for_tests(core.db.clone(), &base, Some("refresh-0"));
    core.db
        .write(|conn| {
            testutil::seed_account(conn);
            conn.execute("UPDATE accounts SET provider='microsoft' WHERE id=1", [])?;
            conn.execute(
                "INSERT INTO app_settings (key, value) VALUES ('zoom_connected', 'zoom-app')",
                [],
            )?;
            let mut settings = repo::settings::get(conn)?;
            settings.zoom_client_id = "zoom-app".into();
            repo::settings::set(conn, &settings)
        })
        .await
        .unwrap();
    core.tokens
        .grant_scope_for_tests(1, crate::oauth::providers::MS_CALENDARS_SCOPE)
        .await;
    if connected {
        core.adopt_microsoft_calendars(1, "fixture").await.unwrap();
        core.calendar_sync_now(Some(1)).await.unwrap();
    }
    world.lock().unwrap().calls.clear();
    (dir, core, world, base)
}

fn args(meeting: &str) -> CreateEventArgs {
    CreateEventArgs {
        account_id: 1,
        calendar_id: None,
        summary: "Planning".into(),
        description: Some("Bring the numbers".into()),
        location: None,
        join_url: None,
        starts_at: START,
        ends_at: START + 1_800_000,
        all_day: false,
        attendees: vec![Address {
            name: None,
            email: "guest@sample.invalid".into(),
        }],
        online_meeting: Some(meeting.into()),
    }
}

fn edit(ev: &CalendarEvent) -> UpdateEventArgs {
    UpdateEventArgs {
        event_id: ev.id,
        expected: Some(ev.into()),
        summary: ev.summary.clone().unwrap(),
        description: ev.description.clone(),
        location: ev.location.clone(),
        join_url: ev.join_url.clone(),
        starts_at: ev.starts_at,
        ends_at: ev.ends_at.unwrap(),
        all_day: ev.all_day,
        attendees: ev
            .attendees
            .iter()
            .map(|a| Address {
                name: a.name.clone(),
                email: a.email.clone(),
            })
            .collect(),
        notify: true,
        online_meeting: None,
    }
}

async fn reload(core: &Core, id: i64) -> CalendarEvent {
    core.db
        .read(move |c| repo::calendar::get(c, id))
        .await
        .unwrap()
        .unwrap()
}

async fn count(core: &Core, sql: &'static str) -> i64 {
    core.db
        .read(move |c| Ok(c.query_row(sql, [], |r| r.get(0))?))
        .await
        .unwrap()
}

const MAILS: &str = "SELECT COUNT(*) FROM pending_actions WHERE kind = 'send'";
const EVENTS: &str = "SELECT COUNT(*) FROM calendar_events";

fn bodies(w: &Shared, call: &str) -> Vec<Value> {
    let w = w.lock().unwrap();
    w.calls
        .iter()
        .filter(|(c, _)| c == call)
        .map(|(_, b)| b.clone())
        .collect()
}

const CREATE: &str = "POST /v1.0/me/calendars/CAL/events";

#[tokio::test]
async fn a_teams_meeting_is_one_outlook_event_with_its_link() {
    let (_dir, core, world, _) = setup(true).await;
    world.lock().unwrap().failures = vec![503];
    let ev = core.create_event(args("teams")).await.unwrap();
    // A passing failure: queued, and nothing to alarm anyone about.
    assert!(ev.meeting_pending && ev.sync_error.is_none(), "{ev:?}");

    core.calendar_sync_now(Some(1)).await.unwrap();
    core.calendar_sync_now(Some(1)).await.unwrap();
    let posts = bodies(&world, CREATE);
    assert_eq!(posts.len(), 2, "one refused, one accepted, no more");
    assert_eq!(posts[0], posts[1]);
    assert!(
        posts[1]["transactionId"]
            .as_str()
            .is_some_and(|t| !t.is_empty())
    );
    assert_eq!(posts[1]["isOnlineMeeting"], true);
    assert_eq!(posts[1]["onlineMeetingProvider"], "teamsForBusiness");
    assert_eq!(posts[1]["attendees"].as_array().unwrap().len(), 1);
    assert!(!posts[1].to_string().contains("Join the meeting"));

    let ev = reload(&core, ev.id).await;
    assert_eq!(ev.join_url.as_deref(), Some(LINK));
    assert_eq!(ev.meeting_provider.as_deref(), Some("teams"));
    assert!(!ev.meeting_pending);
    // The pulled copy must not show Teams' join details as notes.
    assert_eq!(ev.description.as_deref(), Some("Bring the numbers"));
    assert_eq!(count(&core, MAILS).await, 0, "Outlook invites the guests");
    assert_eq!(count(&core, EVENTS).await, 1);
}

#[tokio::test]
async fn creating_returns_the_link_and_connects_the_calendar_when_needed() {
    let (_dir, core, world, _) = setup(false).await;
    let ev = core.create_event(args("teams")).await.unwrap();
    assert_eq!(ev.join_url.as_deref(), Some(LINK));
    assert_eq!(bodies(&world, CREATE).len(), 1);
    assert_eq!(count(&core, MAILS).await, 0);
    assert_eq!(count(&core, "SELECT COUNT(*) FROM caldav_config").await, 1);
}

#[tokio::test]
async fn offline_meetings_wait_and_get_their_link_later() {
    let (_dir, core, world, base) = setup(true).await;
    point_graph_at("http://127.0.0.1:1");
    let ev = core.create_event(args("teams")).await.unwrap();
    assert!(ev.meeting_pending && ev.sync_error.is_none(), "{ev:?}");
    assert_eq!(count(&core, MAILS).await, 0);

    point_graph_at(&base);
    core.calendar_sync_now(Some(1)).await.unwrap();
    assert_eq!(reload(&core, ev.id).await.join_url.as_deref(), Some(LINK));
    assert_eq!(bodies(&world, CREATE).len(), 1);
}

#[tokio::test]
async fn calendars_without_teams_say_so_before_anything_is_saved() {
    let (_dir, core, world, base) = setup(true).await;
    world.lock().unwrap().providers = vec!["skypeForConsumer"];
    let refused = core.create_event(args("teams")).await.unwrap_err();
    assert!(refused.to_string().contains("can't create Teams"));
    assert_eq!(count(&core, EVENTS).await, 0);

    // Saved while offline, it is still never sent to guests without a link.
    point_graph_at("http://127.0.0.1:1");
    core.create_event(args("teams")).await.unwrap();
    point_graph_at(&base);
    let refused = core.calendar_sync_now(Some(1)).await.unwrap_err();
    assert!(refused.to_string().contains("can't create Teams"));
    assert!(bodies(&world, CREATE).is_empty());
}

#[tokio::test]
async fn refusals_and_ignored_requests_are_reported() {
    let (_dir, core, world, _) = setup(true).await;
    world.lock().unwrap().failures = vec![400];
    let ev = core.create_event(args("teams")).await.unwrap();
    let why = ev.sync_error.unwrap();
    assert!(why.contains("400") && why.contains("ErrorFixture"), "{why}");

    let (_dir, core, world, _) = setup(true).await;
    world.lock().unwrap().ignore_teams = true;
    let ev = core.create_event(args("teams")).await.unwrap();
    assert!(ev.sync_error.unwrap().contains("without a Teams meeting"));
    assert_eq!(ev.meeting_provider, None);
    assert!(ev.join_url.is_none());
}

#[tokio::test]
async fn new_notes_keep_the_meeting() {
    let (_dir, core, world, _) = setup(true).await;
    let ev = core.create_event(args("teams")).await.unwrap();
    core.calendar_sync_now(Some(1)).await.unwrap();
    let mut change = edit(&reload(&core, ev.id).await);
    change.description = Some("New <agenda>".into());
    core.update_event(change).await.unwrap();
    core.calendar_sync_now(Some(1)).await.unwrap();
    let html = {
        let w = world.lock().unwrap();
        assert_eq!(w.events[0]["isOnlineMeeting"], true);
        w.events[0]["body"]["content"].as_str().unwrap().to_owned()
    };
    assert_eq!(
        html,
        stored_body("New&#32;&lt;agenda&gt;", true).replacen(
            "<div class=\"wrap\">New&#32;&lt;agenda&gt;",
            "New&#32;&lt;agenda&gt;<div class=\"wrap\">",
            1
        )
    );
    let ev = reload(&core, ev.id).await;
    assert_eq!(ev.description.as_deref(), Some("New <agenda>"));
    assert_eq!(ev.join_url.as_deref(), Some(LINK));

    // Moving it leaves the body alone.
    let mut change = edit(&ev);
    change.starts_at += 3_600_000;
    change.ends_at += 3_600_000;
    core.update_event(change).await.unwrap();
    core.calendar_sync_now(Some(1)).await.unwrap();
    let patches = bodies(&world, "PATCH /v1.0/me/events/EV1");
    let keys: Vec<_> = patches
        .last()
        .unwrap()
        .as_object()
        .unwrap()
        .keys()
        .collect();
    assert_eq!(keys, ["end", "start"]);

    // Outlook drops the meeting anyway: put everything back and say so.
    world.lock().unwrap().drop_meeting = true;
    let mut change = edit(&reload(&core, ev.id).await);
    change.description = Some("Third".into());
    core.update_event(change).await.unwrap();
    let why = core
        .calendar_sync_now(Some(1))
        .await
        .unwrap_err()
        .to_string();
    assert!(why.contains("old notes were put back"), "{why}");
    let w = world.lock().unwrap();
    assert_eq!(w.events[0]["isOnlineMeeting"], true);
    assert_eq!(w.events[0]["body"]["content"], html);
}

#[tokio::test]
async fn teams_can_join_an_existing_outlook_event_but_not_leave_it() {
    let (_dir, core, world, _) = setup(true).await;
    let ev = core.create_event(args("none")).await.unwrap();
    core.calendar_sync_now(Some(1)).await.unwrap();
    let ev = reload(&core, ev.id).await;
    assert_eq!(ev.meeting_provider, None);
    let mut change = edit(&ev);
    change.online_meeting = Some("teams".into());
    let ev = core.update_event(change).await.unwrap();
    assert_eq!(ev.join_url.as_deref(), Some(LINK), "{ev:?}");
    assert_eq!(world.lock().unwrap().events.len(), 1);

    core.calendar_sync_now(Some(1)).await.unwrap();
    let mut change = edit(&reload(&core, ev.id).await);
    change.online_meeting = Some("none".into());
    assert!(core.update_event(change).await.is_err());

    core.delete_event(ev.id, true).await.unwrap();
    core.calendar_sync_now(Some(1)).await.unwrap();
    assert!(world.lock().unwrap().events.is_empty());
}

#[tokio::test]
async fn an_unconnected_outlook_calendar_reports_failure_and_respects_disconnecting() {
    let (_dir, core, world, _) = setup(false).await;
    world.lock().unwrap().failures = vec![400];
    let mut plain = args("none");
    plain.attendees.clear();
    let ev = core.create_event(plain.clone()).await.unwrap();
    assert!(ev.sync_error.is_some());

    core.adopt_microsoft_calendars(1, "fixture").await.unwrap();
    core.disconnect_calendar(1).await.unwrap();
    world.lock().unwrap().calls.clear();
    core.connect_microsoft_calendar_quietly(1);
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let ev = core.create_event(plain).await.unwrap();
    assert!(ev.sync_error.is_none());
    assert!(world.lock().unwrap().calls.is_empty());
}

#[tokio::test]
async fn zoom_meetings_follow_their_event() {
    let (_dir, core, world, _) = setup(false).await;
    let ev = core.create_event(args("zoom")).await.unwrap();
    assert_eq!(ev.join_url.as_deref(), Some(ZOOM_LINK));
    assert_eq!(ev.meeting_provider.as_deref(), Some("zoom"));
    let made = bodies(&world, "POST /v2/users/me/meetings").remove(0);
    assert_eq!(made["type"], 2);
    assert_eq!(made["duration"], 30);
    assert_eq!(made["start_time"], "2027-01-15T08:00:00Z");
    // The mailed invitation carries the guests' link, and only that one.
    assert_eq!(count(&core, MAILS).await, 1);
    let mail = "SELECT COUNT(*) FROM message_bodies WHERE COALESCE(text_body, html_body) LIKE '%example.zoom.us/j/987654321%'";
    assert_eq!(count(&core, mail).await, 1);
    let secret = "SELECT (SELECT COUNT(*) FROM message_bodies WHERE COALESCE(text_body, html_body) LIKE '%HOST-SECRET%')
        + (SELECT COUNT(*) FROM calendar_events WHERE join_url LIKE '%HOST-SECRET%' OR meeting_ref LIKE '%HOST%')";
    assert_eq!(count(&core, secret).await, 0);

    let mut change = edit(&ev);
    change.ends_at += 1_800_000;
    let ev = core.update_event(change).await.unwrap();
    assert!(ev.sync_error.is_none());
    let patch = bodies(&world, "PATCH /v2/meetings/987654321").remove(0);
    assert_eq!(patch["duration"], 60);

    // Zoom out of reach: the event still goes, and the person hears about it.
    world.lock().unwrap().failures = vec![500];
    assert!(core.delete_event(ev.id, true).await.unwrap().is_some());
    assert_eq!(count(&core, EVENTS).await, 0);
}

#[tokio::test]
async fn a_zoom_meeting_without_an_event_is_taken_back() {
    let (_dir, core, world, _) = setup(false).await;
    core.db
        .write(|c| {
            c.execute_batch(
                "CREATE TRIGGER refuse BEFORE INSERT ON calendar_events BEGIN SELECT RAISE(ABORT, 'full'); END",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    assert!(core.create_event(args("zoom")).await.is_err());
    assert_eq!(bodies(&world, "DELETE /v2/meetings/987654321").len(), 1);
    assert_eq!(count(&core, MAILS).await, 0);

    // Zoom refuses: nothing is saved and the reason is passed on.
    let (_dir, core, world, _) = setup(false).await;
    world.lock().unwrap().failures = vec![400];
    let why = core.create_event(args("zoom")).await.unwrap_err();
    assert!(why.to_string().contains("fixture refusal"));
    assert_eq!(count(&core, EVENTS).await, 0);
}

#[tokio::test]
async fn zoom_stays_with_an_outlook_event_after_syncing() {
    let (_dir, core, _world, _) = setup(true).await;
    let ev = core.create_event(args("zoom")).await.unwrap();
    core.calendar_sync_now(Some(1)).await.unwrap();
    core.calendar_sync_now(Some(1)).await.unwrap();
    let ev = reload(&core, ev.id).await;
    assert_eq!(ev.join_url.as_deref(), Some(ZOOM_LINK));
    assert_eq!(ev.meeting_provider.as_deref(), Some("zoom"));
    assert_eq!(ev.description.as_deref(), Some("Bring the numbers"));
    assert_eq!(count(&core, MAILS).await, 0, "Outlook invites the guests");
}

/// Counts how often it was asked, and can refuse.
#[derive(Default)]
struct Fence {
    asked: std::sync::atomic::AtomicUsize,
    closed: std::sync::atomic::AtomicBool,
}

impl Fence {
    fn asked(&self) -> usize {
        self.asked.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl SendFence for Fence {
    async fn before_send(&self, _action_id: i64) -> crate::error::Result<()> {
        Ok(())
    }
    async fn before_outside_change(&self) -> crate::error::Result<()> {
        self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        match self.closed.load(std::sync::atomic::Ordering::SeqCst) {
            true => Err(crate::error::CoreError::Offline),
            false => Ok(()),
        }
    }
}

async fn server(connected: bool) -> (tempfile::TempDir, Core, Shared, Arc<Fence>) {
    let fence = Arc::new(Fence::default());
    let options = CoreOptions {
        role: SyncRole::Server,
        send_fence: Some(fence.clone()),
        ..Default::default()
    };
    let (dir, core, world, _) = setup_with(connected, options).await;
    (dir, core, world, fence)
}

/// Carry out a device's change, as the server does when it arrives.
async fn arrive(
    core: &Core,
    op: &'static str,
    args: CreateEventArgs,
) -> crate::error::Result<CalendarEvent> {
    core.db
        .write(move |c| replication::feed::begin(c, op, "phone", "digest"))
        .await
        .unwrap();
    replication::as_op(
        op.into(),
        core.create_event_with(args, Some(Box::new(|_| {}))),
    )
    .await
}

/// The event as a copy of the database from before the answer has it.
async fn forget_answer(core: &Core, id: i64) {
    core.db
        .write(move |c| {
            c.execute(
                "UPDATE calendar_events SET dirty = 1, caldav_href = NULL, etag = NULL,
                        ical_raw = NULL WHERE id = ?1",
                [id],
            )?;
            crate::calendar::outside::doubt_all(c)
        })
        .await
        .unwrap();
}

const DIRTY: &str = "SELECT COUNT(*) FROM calendar_events WHERE dirty = 1 OR deleted = 1";
const ZOOM_MADE: &str = "POST /v2/users/me/meetings";

#[tokio::test]
async fn outlook_guests_are_invited_once_when_the_answer_is_lost() {
    let (_dir, core, world, fence) = server(true).await;
    world.lock().unwrap().lose_answer = true;
    let ev = arrive(&core, "op-1", args("teams")).await.unwrap();
    // The device isn't kept waiting for Outlook.
    assert!(ev.meeting_pending);
    let _ = core.calendar_sync_now(Some(1)).await;
    core.calendar_sync_now(Some(1)).await.unwrap();
    let posts = bodies(&world, CREATE);
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0]["transactionId"], "op-1@comail");
    assert_eq!(fence.asked(), 1);
    assert_eq!(reload(&core, ev.id).await.join_url.as_deref(), Some(LINK));
    assert_eq!(count(&core, DIRTY).await, 0);

    // Another server starts from a copy made before the answer.
    forget_answer(&core, ev.id).await;
    core.calendar_sync_now(Some(1)).await.unwrap();
    assert_eq!(bodies(&world, CREATE).len(), 1);
    assert_eq!(count(&core, DIRTY).await, 0);
}

#[tokio::test]
async fn an_outlook_change_is_not_mailed_again_when_the_answer_is_lost() {
    let (_dir, core, world, _) = server(true).await;
    let ev = arrive(&core, "op-1", args("teams")).await.unwrap();
    core.calendar_sync_now(Some(1)).await.unwrap();
    let ev = reload(&core, ev.id).await;
    world.lock().unwrap().lose_answer = true;
    let mut change = edit(&ev);
    change.summary = "Planning, moved".into();
    core.update_event(change).await.unwrap();
    let _ = core.calendar_sync_now(Some(1)).await;
    core.calendar_sync_now(Some(1)).await.unwrap();
    assert_eq!(bodies(&world, "PATCH /v1.0/me/events/EV1").len(), 1);
    assert_eq!(count(&core, DIRTY).await, 0);
}

#[tokio::test]
async fn an_event_deleted_before_the_answer_goes_from_outlook_too() {
    let (_dir, core, world, _) = server(true).await;
    let ev = arrive(&core, "op-1", args("teams")).await.unwrap();
    core.calendar_sync_now(Some(1)).await.unwrap();
    forget_answer(&core, ev.id).await;
    core.delete_event(ev.id, true).await.unwrap();
    core.calendar_sync_now(Some(1)).await.unwrap();
    assert!(world.lock().unwrap().events.is_empty());
    assert_eq!(bodies(&world, "DELETE /v1.0/me/events/EV1").len(), 1);
    assert_eq!(count(&core, EVENTS).await, 0);
}

#[tokio::test]
async fn nothing_reaches_guests_or_zoom_past_a_closed_fence() {
    let (_dir, core, world, fence) = server(true).await;
    fence
        .closed
        .store(true, std::sync::atomic::Ordering::SeqCst);
    arrive(&core, "op-1", args("teams")).await.unwrap();
    let _ = core.calendar_sync_now(Some(1)).await;
    assert!(bodies(&world, CREATE).is_empty());
    assert_eq!(count(&core, DIRTY).await, 1);
    assert!(arrive(&core, "op-2", args("zoom")).await.is_err());
    assert!(bodies(&world, ZOOM_MADE).is_empty());

    // Both are possible again afterwards.
    fence
        .closed
        .store(false, std::sync::atomic::Ordering::SeqCst);
    core.calendar_sync_now(Some(1)).await.unwrap();
    assert_eq!(bodies(&world, CREATE).len(), 1);
    let ev = arrive(&core, "op-2", args("zoom")).await.unwrap();
    assert_eq!(ev.join_url.as_deref(), Some(ZOOM_LINK));
}

#[tokio::test]
async fn a_zoom_meeting_is_made_once_for_a_change() {
    let (_dir, core, world, _) = server(false).await;
    // Zoom may have made one: nobody makes a second, and no guest hears of it.
    world.lock().unwrap().failures = vec![502];
    for _ in 0..3 {
        let why = arrive(&core, "op-1", args("zoom")).await.unwrap_err();
        assert_eq!(why.message_key(), Some("zoom_unsure"));
    }
    assert_eq!(bodies(&world, ZOOM_MADE).len(), 1);
    assert_eq!(count(&core, EVENTS).await, 0);
    assert_eq!(count(&core, MAILS).await, 0);

    // Zoom refused, so there is none: trying again is fine.
    world.lock().unwrap().failures = vec![400];
    assert!(arrive(&core, "op-2", args("zoom")).await.is_err());
    let ev = arrive(&core, "op-2", args("zoom")).await.unwrap();
    assert_eq!(ev.join_url.as_deref(), Some(ZOOM_LINK));
    assert_eq!(bodies(&world, ZOOM_MADE).len(), 3);

    // Carried out again after a restore: the meeting is the one it had.
    core.db
        .write(|c| Ok(c.execute("DELETE FROM calendar_events", [])?))
        .await
        .unwrap();
    let again = arrive(&core, "op-2", args("zoom")).await.unwrap();
    assert_eq!(again.join_url, ev.join_url);
    assert_eq!(bodies(&world, ZOOM_MADE).len(), 3);
}

#[tokio::test]
async fn a_copy_leaves_meetings_to_its_server() {
    let (_dir, core, world, _) = setup_with(
        false,
        CoreOptions {
            role: SyncRole::Replica,
            ..Default::default()
        },
    )
    .await;
    let ev = core.create_event(args("zoom")).await.unwrap();
    assert!(ev.meeting_pending && ev.join_url.is_none());
    // It can tell that this can't work without asking anyone.
    assert!(core.create_event(args("teams")).await.is_err());
    core.delete_event(ev.id, true).await.unwrap();
    assert!(world.lock().unwrap().calls.is_empty());
}

const ZOOM_CHANGES: &str = "SELECT COUNT(*) FROM zoom_changes";
const STUCK: &str = "SELECT COUNT(*) FROM stuck_changes";
const ZOOM_PATCH: &str = "PATCH /v2/meetings/987654321";
const ZOOM_DELETE: &str = "DELETE /v2/meetings/987654321";

/// The waiting time is over.
async fn later(core: &Core) {
    core.db
        .write(|c| crate::zoom_changes::hurry(c))
        .await
        .unwrap();
    core.push_zoom_changes(None).await.unwrap();
}

#[tokio::test]
async fn a_zoom_change_that_was_cut_off_is_repeated() {
    let (_dir, core, world, fence) = server(false).await;
    let ev = arrive(&core, "op-1", args("zoom")).await.unwrap();
    let asked = fence.asked();
    // A device's change is saved and answered; the server dies before Zoom is
    // told. All that is left is what the database says.
    let mut change = edit(&ev);
    change.summary = "Planning, moved".into();
    replication::as_op("op-2".into(), core.update_event(change))
        .await
        .unwrap();
    assert_eq!(count(&core, ZOOM_CHANGES).await, 1);
    assert!(bodies(&world, ZOOM_PATCH).is_empty());
    world.lock().unwrap().failures = vec![502];
    later(&core).await;
    later(&core).await;
    let patches = bodies(&world, ZOOM_PATCH);
    assert_eq!(patches.len(), 2);
    assert!(patches.iter().all(|p| p["topic"] == "Planning, moved"));
    assert_eq!(fence.asked(), asked + 1);
    assert_eq!(count(&core, ZOOM_CHANGES).await, 0);

    // The same for deleting, and "not found" means it is done.
    replication::as_op("op-3".into(), core.delete_event(ev.id, true))
        .await
        .unwrap();
    assert!(bodies(&world, ZOOM_DELETE).is_empty());
    world.lock().unwrap().gone = true;
    later(&core).await;
    assert_eq!(bodies(&world, ZOOM_DELETE).len(), 1);
    assert_eq!(count(&core, ZOOM_CHANGES).await, 0);
    assert_eq!(count(&core, STUCK).await, 0);
}

#[tokio::test]
async fn a_zoom_change_that_keeps_failing_is_shown_until_it_works() {
    let (_dir, core, world, _) = setup(false).await;
    let ev = core.create_event(args("zoom")).await.unwrap();
    let mut events = core.bus.subscribe();
    world.lock().unwrap().failures = vec![400; 6];
    // On this computer the person hears of the first failure at once.
    assert!(core.delete_event(ev.id, true).await.unwrap().is_some());
    for _ in 0..4 {
        later(&core).await;
    }
    let stuck = core
        .db
        .read(|c| crate::calendar::stuck::list(c))
        .await
        .unwrap();
    assert_eq!(stuck.len(), 1);
    assert_eq!(
        (stuck[0].service.as_str(), stuck[0].change.as_str()),
        ("zoom", "delete")
    );
    assert_eq!(
        stuck[0].title.as_deref(),
        Some(ev.summary.as_deref().unwrap())
    );
    let mut told = 0;
    while let Ok(event) = events.try_recv() {
        told += usize::from(matches!(
            event,
            crate::events::CoreEvent::ChangeStuck(Some(_))
        ));
    }
    assert_eq!(told, 1);
    world.lock().unwrap().failures.clear();
    later(&core).await;
    assert_eq!(count(&core, STUCK).await, 0);
    assert_eq!(count(&core, ZOOM_CHANGES).await, 0);
}

#[tokio::test]
async fn a_newer_zoom_change_replaces_the_waiting_one() {
    let (_dir, core, world, _) = setup(false).await;
    let ev = core.create_event(args("zoom")).await.unwrap();
    world.lock().unwrap().failures = vec![502];
    let mut change = edit(&ev);
    change.summary = "First".into();
    let saved = core.update_event(change).await.unwrap();
    assert!(saved.sync_error.is_some());
    core.delete_event(ev.id, true).await.unwrap();
    later(&core).await;
    // The old state never follows the deletion.
    assert_eq!(bodies(&world, ZOOM_PATCH).len(), 1);
    assert_eq!(bodies(&world, ZOOM_DELETE).len(), 1);
}

#[tokio::test]
async fn an_outlook_change_is_repeated_and_shown_when_it_keeps_failing() {
    let (_dir, core, world, _) = setup(true).await;
    let ev = core.create_event(args("teams")).await.unwrap();
    core.calendar_sync_now(Some(1)).await.unwrap();
    let ev = reload(&core, ev.id).await;
    world.lock().unwrap().failures = vec![503; 50];
    core.delete_event(ev.id, true).await.unwrap();
    for _ in 0..5 {
        let _ = core.calendar_sync_now(Some(1)).await;
    }
    let stuck = core
        .db
        .read(|c| crate::calendar::stuck::list(c))
        .await
        .unwrap();
    assert_eq!(stuck.len(), 1);
    assert_eq!(
        (stuck[0].service.as_str(), stuck[0].change.as_str()),
        ("calendar", "delete")
    );
    // It is still tried, long after the first attempts.
    world.lock().unwrap().failures.clear();
    core.calendar_sync_now(Some(1)).await.unwrap();
    assert!(world.lock().unwrap().events.is_empty());
    assert_eq!(count(&core, STUCK).await, 0);
}
