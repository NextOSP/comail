//! Minimal Microsoft Graph client: write events (Teams meetings included) into
//! the user's Outlook / Microsoft 365 calendar, and pull calendars +
//! events back (calendarView delta) for two-way sync - Microsoft has no
//! CalDAV endpoint, so Graph is the only calendar API for these accounts.
//!
//! Auth is a delegated (per-user) Graph access token obtained separately from
//! the mail token, see `oauth::tokens::TokenProvider::access_token_for_scope`.

use crate::error::{CoreError, Result};

pub const GRAPH_BASE: &str = "https://graph.microsoft.com/v1.0";

/// The meeting service work and school calendars use for Teams.
const TEAMS_PROVIDER: &str = "teamsForBusiness";

/// The API root. Tests point it at a local fake server; the address check in
/// `graph_url` applies to whichever root is in use.
#[cfg(not(test))]
fn base() -> String {
    GRAPH_BASE.to_owned()
}

#[cfg(test)]
thread_local! {
    pub(crate) static TEST_BASE: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn base() -> String {
    TEST_BASE
        .with(|b| b.borrow().clone())
        .unwrap_or_else(|| GRAPH_BASE.to_owned())
}

/// What Graph says about an event it just stored.
#[derive(Debug, Clone, Default)]
pub struct StoredEvent {
    pub id: String,
    /// The event is an online meeting, whether or not its link is ready.
    pub online: bool,
    pub join_url: Option<String>,
}

fn stored_event(v: &serde_json::Value) -> StoredEvent {
    let join_url = v["onlineMeeting"]["joinUrl"]
        .as_str()
        .filter(|u| !u.is_empty())
        .map(str::to_owned);
    StoredEvent {
        id: v["id"].as_str().unwrap_or_default().to_owned(),
        online: v["isOnlineMeeting"].as_bool() == Some(true) || join_url.is_some(),
        join_url,
    }
}

/// One attendee for a Graph calendar event.
pub struct GraphAttendee {
    pub email: String,
    pub name: Option<String>,
}

/// Compose the Outlook HTML body from Comail's plain-text notes and optional link.
pub(crate) fn event_body_html(notes: Option<&str>, join_url: Option<&str>) -> Option<String> {
    let notes = ammonia::clean_text(notes.unwrap_or("")).replace('\n', "<br>");
    if let Some(url) = join_url {
        Some(format!(
            r#"{notes}<p><a href="{}">Join the meeting</a></p>"#,
            ammonia::clean_text(url)
        ))
    } else {
        Some(notes).filter(|html| !html.is_empty())
    }
}

/// A calendar event to create in the user's Microsoft 365 calendar.
pub struct GraphEvent<'a> {
    pub subject: &'a str,
    pub body_html: Option<String>,
    pub location: Option<&'a str>,
    pub start_ms: i64,
    pub end_ms: i64,
    pub all_day: bool,
    pub attendees: Vec<GraphAttendee>,
    /// Ask Outlook to make this event a Teams meeting.
    pub teams: bool,
}

/// Send a JSON request to Graph. `path_or_url` is either a v1.0 path
/// (`/me/events`) or an absolute URL (delta/next links come back absolute).
/// `401`/`403` map to `NeedsReauth` so callers can trigger consent. Returns
/// the HTTP status and raw body so callers can react to e.g. `410 Gone`.
async fn request_raw(
    method: reqwest::Method,
    access_token: &str,
    path_or_url: &str,
    body: Option<&serde_json::Value>,
    time_zone: Option<&str>,
) -> Result<(u16, String)> {
    let url = graph_url(path_or_url)?;
    let allow_redirect = method == reqwest::Method::GET;
    let client = reqwest::Client::builder()
        .user_agent("comail-graph/0.1")
        .timeout(std::time::Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            if allow_redirect
                && attempt.previous().len() < 5
                && graph_url(attempt.url().as_str()).is_ok()
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|e| CoreError::Network(format!("graph http client: {e}")))?;

    // reqwest is built without the `json` feature here, so set the body/headers
    // by hand rather than `.json()`.
    let mut req = client.request(method, url).bearer_auth(access_token);
    if let Some(zone) = time_zone {
        req = req.header("Prefer", format!(r#"outlook.timezone="{zone}""#));
    }
    if let Some(body) = body {
        req = req
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_string());
    }
    let resp = req
        .send()
        .await
        .map_err(|e| CoreError::Network(format!("graph request failed: {}", e.without_url())))?;

    let status = resp.status();
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err(CoreError::NeedsReauth);
    }
    // Errors can echo event contents or a URL containing a private sync token,
    // so only the short machine code leaves this function.
    if !status.is_success() {
        let code = resp
            .text()
            .await
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v["error"]["code"].as_str().map(str::to_owned))
            .filter(|c| c.len() <= 64 && c.chars().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or_default();
        return Ok((status.as_u16(), code));
    }
    let text = resp
        .text()
        .await
        .map_err(|e| CoreError::Network(format!("graph response body: {}", e.without_url())))?;
    Ok((status.as_u16(), text))
}

/// Graph returns absolute continuation addresses, including ones stored across restarts.
fn graph_url(path_or_url: &str) -> Result<reqwest::Url> {
    let root = base();
    let base = reqwest::Url::parse(&root).expect("valid Graph endpoint");
    let url = if path_or_url.starts_with('/') && !path_or_url.starts_with("//") {
        reqwest::Url::parse(&format!("{root}{path_or_url}"))
    } else {
        reqwest::Url::parse(path_or_url)
    }
    .map_err(|_| CoreError::CalDav("invalid Graph request address".into()))?;
    if url.origin() != base.origin()
        || !url.path().starts_with("/v1.0/")
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(CoreError::CalDav(
            "unexpected Graph request destination".into(),
        ));
    }
    Ok(url)
}

/// Like `request_raw`, but any non-2xx is an error and the body is parsed.
async fn request_json(
    method: reqwest::Method,
    access_token: &str,
    path_or_url: &str,
    body: Option<&serde_json::Value>,
) -> Result<serde_json::Value> {
    let m = method.clone();
    let (status, text) = request_raw(method, access_token, path_or_url, body, None).await?;
    if !(200..300).contains(&status) {
        // 4xx is Microsoft's answer about this request; the rest may pass.
        return Err(
            if (400..500).contains(&status) && ![408, 429].contains(&status) {
                let code = if text.is_empty() {
                    text
                } else {
                    format!(", {text}")
                };
                CoreError::CalDav(format!("Microsoft refused the request ({status}{code})"))
            } else {
                CoreError::Network(format!("graph {m} failed ({status})"))
            },
        );
    }
    serde_json::from_str(&text).map_err(|e| CoreError::Other(format!("graph response parse: {e}")))
}

async fn post(
    access_token: &str,
    path: &str,
    body: &serde_json::Value,
) -> Result<serde_json::Value> {
    request_json(reqwest::Method::POST, access_token, path, Some(body)).await
}

pub(crate) fn event_payload(
    ev: &GraphEvent<'_>,
    transaction_id: Option<&str>,
) -> Result<serde_json::Value> {
    let attendees: Vec<serde_json::Value> = ev
        .attendees
        .iter()
        .map(|a| {
            serde_json::json!({
                "emailAddress": { "address": a.email, "name": a.name },
                "type": "required",
            })
        })
        .collect();

    let mut payload = serde_json::json!({
        "subject": ev.subject,
        "isAllDay": ev.all_day,
        "start": { "dateTime": graph_datetime(ev.start_ms, ev.all_day)?, "timeZone": "UTC" },
        "end": { "dateTime": graph_datetime(ev.end_ms, ev.all_day)?, "timeZone": "UTC" },
        "attendees": attendees,
    });
    if let Some(html) = &ev.body_html {
        payload["body"] = serde_json::json!({ "contentType": "HTML", "content": html });
    }
    if let Some(loc) = ev.location {
        payload["location"] = serde_json::json!({ "displayName": loc });
    }
    if ev.teams {
        payload["isOnlineMeeting"] = serde_json::json!(true);
        payload["onlineMeetingProvider"] = serde_json::json!(TEAMS_PROVIDER);
    }
    if let Some(id) = transaction_id {
        payload["transactionId"] = serde_json::json!(id);
    }
    Ok(payload)
}

/// Create an event in a Microsoft 365 calendar (the default one when
/// `calendar_id` is None). Times are sent in UTC (`timeZone: "UTC"`);
/// Outlook/Teams render them in the viewer's own timezone. Microsoft emails
/// the attendees. A repeat with the same `transaction_id` creates nothing new.
pub async fn create_calendar_event(
    access_token: &str,
    calendar_id: Option<&str>,
    ev: &GraphEvent<'_>,
    transaction_id: Option<&str>,
) -> Result<StoredEvent> {
    let path = match calendar_id {
        Some(id) => format!("/me/calendars/{id}/events"),
        None => "/me/events".to_string(),
    };
    let payload = event_payload(ev, transaction_id)?;
    let created = post(access_token, &path, &payload).await?;
    Ok(stored_event(&created))
}

/// The event an earlier [`create_calendar_event`] with this `transaction_id`
/// made, if it arrived. It is looked for around its start.
pub async fn find_created(
    access_token: &str,
    calendar_id: &str,
    transaction_id: &str,
    start_ms: i64,
) -> Result<Option<StoredEvent>> {
    const DAY: i64 = 86_400_000;
    let (from, to) = (
        graph_datetime(start_ms - DAY, false)?,
        graph_datetime(start_ms + DAY, false)?,
    );
    let mut next = Some(format!(
        "/me/calendars/{calendar_id}/events?$select=id,transactionId,isOnlineMeeting,onlineMeeting\
         &$filter=start/dateTime ge '{from}' and start/dateTime le '{to}'&$top=100"
    ));
    while let Some(url) = next {
        let page = request_json(reqwest::Method::GET, access_token, &url, None).await?;
        let events = page["value"]
            .as_array()
            .ok_or_else(|| CoreError::CalDav("incomplete Graph calendar response".into()))?;
        if let Some(found) = events
            .iter()
            .find(|e| e["transactionId"].as_str() == Some(transaction_id))
        {
            return Ok(Some(stored_event(found)));
        }
        next = page["@odata.nextLink"].as_str().map(str::to_owned);
    }
    Ok(None)
}

/// Whether a calendar (the default one when `calendar_id` is None) can hold
/// Teams meetings. Personal Microsoft accounts usually can't. An answer
/// without the list says nothing either way, so it doesn't block.
pub async fn allows_teams(access_token: &str, calendar_id: Option<&str>) -> Result<bool> {
    let path = match calendar_id {
        Some(id) => format!("/me/calendars/{id}"),
        None => "/me/calendar".to_string(),
    };
    let calendar = request_json(
        reqwest::Method::GET,
        access_token,
        &format!("{path}?$select=allowedOnlineMeetingProviders"),
        None,
    )
    .await?;
    Ok(calendar["allowedOnlineMeetingProviders"]
        .as_array()
        .is_none_or(|list| list.iter().any(|p| p.as_str() == Some(TEAMS_PROVIDER))))
}

/// The stored meeting state and the untouched HTML body of one event.
pub async fn event_body(access_token: &str, event_id: &str) -> Result<(StoredEvent, String)> {
    let value = request_json(
        reqwest::Method::GET,
        access_token,
        &format!("/me/events/{event_id}?$select=id,body,isOnlineMeeting,onlineMeeting"),
        None,
    )
    .await?;
    let html = value["body"]["content"].as_str().unwrap_or_default();
    Ok((stored_event(&value), html.to_owned()))
}

/// Locate the join details Teams adds under the notes: `(start of the
/// visible content, start of that block)`. None when it isn't recognisable.
fn meeting_block(html: &str) -> Option<(usize, usize)> {
    const RULE: &str = "________________";
    let lower = html.to_ascii_lowercase();
    let content = lower
        .find("<body")
        .and_then(|b| lower[b..].find('>').map(|e| b + e + 1))
        .unwrap_or(0);
    // Newer blocks carry `me-email-*` classes; older ones are a ruled-off
    // section naming Microsoft Teams above the link.
    let classed = lower[content..].find("me-email-").map(|i| content + i);
    let link = ["https://teams.microsoft.com/", "https://teams.live.com/"]
        .iter()
        .filter_map(|host| lower[content..].find(host))
        .min()
        .map(|i| content + i);
    let first = classed.into_iter().chain(link).min()?;
    let rule = lower[content..first]
        .rfind(RULE)
        .map(|i| content + i)
        .filter(|at| {
            let between = mail_parser::decoders::html::html_to_text(&lower[*at..first]);
            between
                .trim_matches(|c: char| c == '_' || c.is_whitespace())
                .len()
                <= 200
        });
    let mut start = match (rule, classed) {
        (Some(at), _) => {
            at - lower[content..at].len() + lower[content..at].trim_end_matches('_').len()
        }
        (None, Some(at)) => content + lower[content..at].rfind('<')?,
        (None, None) => return None,
    };
    // Take along the tags opened just for the block.
    loop {
        let before = lower[content..start].trim_end();
        if !before.ends_with('>') {
            break;
        }
        let Some(open) = before.rfind('<') else { break };
        let tag = &before[open + 1..];
        if tag.starts_with(['/', '!']) || is_void(tag) {
            break;
        }
        start = content + open;
    }
    Some((content, start))
}

fn is_void(tag: &str) -> bool {
    let name: String = tag
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect();
    tag.ends_with("/>")
        || ["br", "hr", "img", "meta", "link", "input", "wbr"].contains(&name.as_str())
}

/// Swap the notes above the Teams join details, keeping those details byte
/// for byte: Outlook turns the meeting off when they go missing.
pub(crate) fn replace_meeting_notes(html: &str, notes: Option<&str>) -> Option<String> {
    let (content, start) = meeting_block(html)?;
    // Containers opened above the block are closed below it.
    let mut open: Vec<(String, &str)> = Vec::new();
    let above = &html[content..start];
    let mut at = 0;
    while let Some(lt) = above[at..].find('<').map(|i| at + i) {
        let Some(gt) = above[lt..].find('>').map(|i| lt + i + 1) else {
            break;
        };
        let tag = &above[lt..gt];
        at = gt;
        let inner = tag[1..].trim_start_matches('/');
        if inner.starts_with('!') || is_void(&inner.to_ascii_lowercase()) {
            continue;
        }
        let name: String = inner
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase();
        if !tag.starts_with("</") {
            open.push((name, tag));
        } else if let Some(i) = open.iter().rposition(|(n, _)| *n == name) {
            open.truncate(i);
        }
    }
    let mut out = html[..content].to_owned();
    out.push_str(&event_body_html(notes, None).unwrap_or_default());
    out.extend(open.iter().map(|(_, tag)| *tag));
    out.push_str(&html[start..]);
    Some(out)
}

/// The notes a person wrote, without the join details: the Teams block, or
/// the "Join the meeting" line `event_body_html` adds (whose link is returned).
fn own_notes(html: &str, online: bool) -> (String, Option<String>) {
    static JOIN_LINE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(
            r#"(?is)<p[^>]*>\s*<a\s[^>]*?href="([^"]+)"[^>]*>\s*Join the meeting\s*</a>\s*</p>"#,
        )
        .expect("valid pattern")
    });
    if online && let Some((_, start)) = meeting_block(html) {
        return (html[..start].to_owned(), None);
    }
    match JOIN_LINE.captures(html) {
        Some(found) => (
            JOIN_LINE.replace(html, "").into_owned(),
            // Links go out with their punctuation escaped.
            Some(
                mail_parser::decoders::html::html_to_text(&found[1])
                    .trim()
                    .to_owned(),
            ),
        ),
        None => (html.to_owned(), None),
    }
}

/// Read the editable fields before PATCHing a legacy row or an online meeting body.
pub async fn get_calendar_event(access_token: &str, event_id: &str) -> Result<DeltaEvent> {
    let mut value = request_json(
        reqwest::Method::GET,
        access_token,
        &format!("/me/events/{event_id}"),
        None,
    )
    .await?;
    resolve_all_day_dates(access_token, &mut value).await?;
    let event = parse_delta_event(&value)
        .filter(|e| !e.removed && e.id == event_id)
        .ok_or_else(|| CoreError::CalDav("incomplete Graph event".into()))?;
    Ok(event)
}

/// Send only edited properties; Graph retains all omitted fields.
pub async fn update_calendar_event(
    access_token: &str,
    event_id: &str,
    patch: &serde_json::Value,
) -> Result<StoredEvent> {
    request_json(
        reqwest::Method::PATCH,
        access_token,
        &format!("/me/events/{event_id}"),
        Some(patch),
    )
    .await
    .map(|v| stored_event(&v))
}

/// Delete an event via `DELETE /me/events/{id}`. A 404 counts as success
/// (already gone remotely).
pub async fn delete_calendar_event(access_token: &str, event_id: &str) -> Result<()> {
    let (status, _) = request_raw(
        reqwest::Method::DELETE,
        access_token,
        &format!("/me/events/{event_id}"),
        None,
        None,
    )
    .await?;
    if (200..300).contains(&status) || status == 404 {
        Ok(())
    } else {
        Err(CoreError::Network(format!(
            "graph DELETE event failed ({status})"
        )))
    }
}

/// One calendar from `GET /me/calendars`.
pub struct GraphCalendar {
    pub id: String,
    pub name: Option<String>,
    /// CSS-style color ("lightBlue" presets map poorly; hexColor when present).
    pub hex_color: Option<String>,
    pub is_default: bool,
    pub can_edit: bool,
}

/// List the account's calendars.
pub async fn list_calendars(access_token: &str) -> Result<Vec<GraphCalendar>> {
    let mut out = Vec::new();
    let mut url =
        "/me/calendars?$select=id,name,hexColor,isDefaultCalendar,canEdit&$top=100".to_string();
    let mut visited = std::collections::HashSet::new();
    loop {
        if !visited.insert(url.clone()) {
            return Err(CoreError::CalDav(
                "Graph repeated a calendar list page".into(),
            ));
        }
        let page = request_json(reqwest::Method::GET, access_token, &url, None).await?;
        let calendars = page["value"]
            .as_array()
            .ok_or_else(|| CoreError::CalDav("missing Graph calendar list".into()))?;
        for c in calendars {
            let id = c["id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or_else(|| CoreError::CalDav("Graph calendar has no id".into()))?;
            out.push(GraphCalendar {
                id: id.to_string(),
                name: c
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                hex_color: c
                    .get("hexColor")
                    .and_then(|v| v.as_str())
                    .filter(|s| s.starts_with('#'))
                    .map(|s| s.to_string()),
                is_default: c
                    .get("isDefaultCalendar")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                can_edit: c.get("canEdit").and_then(|v| v.as_bool()).unwrap_or(true),
            });
        }
        match page.get("@odata.nextLink") {
            Some(link) => {
                url = link
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| CoreError::CalDav("invalid Graph calendar continuation".into()))?
                    .to_owned()
            }
            None => break,
        }
    }
    Ok(out)
}

/// One event from a calendarView delta page, reduced to the fields sync
/// stores. `removed` items carry only the id.
pub struct DeltaEvent {
    pub id: String,
    pub removed: bool,
    pub ical_uid: Option<String>,
    /// "singleInstance" | "occurrence" | "exception" | "seriesMaster"
    pub event_type: Option<String>,
    /// Set on occurrence/exception instances; identifies the (unstored)
    /// series master so its own `@removed` delta item can cascade-delete
    /// every materialized occurrence of that series.
    pub series_master_id: Option<String>,
    pub etag: Option<String>,
    pub subject: Option<String>,
    pub description: Option<String>,
    pub body_preview: Option<String>,
    pub online_meeting: bool,
    /// That online meeting is a Teams one.
    pub teams: bool,
    pub location: Option<String>,
    pub organizer_email: Option<String>,
    pub attendees: Vec<(String, Option<String>, Option<String>)>, // (email, name, partstat)
    pub join_url: Option<String>,
    pub start_ms: i64,
    pub end_ms: Option<i64>,
    pub all_day: bool,
    pub cancelled: bool,
}

pub struct DeltaPage {
    pub events: Vec<DeltaEvent>,
    pub next_link: Option<String>,
    pub delta_link: Option<String>,
}

/// Build the initial calendarView delta URL for a calendar and time window.
/// Timestamps use the `Z` suffix: an RFC 3339 `+00:00` offset would put a
/// literal `+` in the query string, which decodes to a space server-side.
pub fn delta_url(calendar_id: &str, start_ms: i64, end_ms: i64) -> Result<String> {
    let utc_z = |ms: i64| -> Result<String> {
        chrono::DateTime::from_timestamp_millis(ms)
            .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string())
            .ok_or_else(|| CoreError::Other("invalid timestamp".into()))
    };
    Ok(format!(
        "{}/me/calendars/{calendar_id}/calendarView/delta?startDateTime={}&endDateTime={}",
        base(),
        utc_z(start_ms)?,
        utc_z(end_ms)?
    ))
}

/// Fetch one delta page (initial URL, nextLink or deltaLink). `Ok(None)`
/// means the delta token expired (`410 Gone`): the caller restarts from a
/// fresh `delta_url`.
pub async fn delta_page(access_token: &str, url: &str) -> Result<Option<DeltaPage>> {
    let (status, text) = request_raw(reqwest::Method::GET, access_token, url, None, None).await?;
    if status == 410 {
        return Ok(None);
    }
    if !(200..300).contains(&status) {
        return Err(CoreError::Network(format!("graph delta failed ({status})")));
    }
    let mut page: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| CoreError::CalDav(format!("invalid Graph calendar page: {e}")))?;
    if let Some(items) = page["value"].as_array_mut() {
        for item in items {
            resolve_all_day_dates(access_token, item).await?;
        }
    }
    Ok(Some(parse_delta_page(&page)?))
}

/// Windows zone names and custom zones need Outlook to render their actual
/// civil dates when the delta response has converted midnight to a UTC time.
async fn resolve_all_day_dates(token: &str, value: &mut serde_json::Value) -> Result<()> {
    if value["isAllDay"].as_bool() != Some(true) {
        return Ok(());
    }
    if event_time(value, "start", "originalStartTimeZone", true).is_some()
        && event_time(value, "end", "originalEndTimeZone", true).is_some()
    {
        return Ok(());
    }
    let zone = value["originalStartTimeZone"]
        .as_str()
        .filter(|z| !z.is_empty() && !z.contains(['"', '\\']))
        .ok_or_else(|| {
            CoreError::CalDav("Microsoft all-day event lacks its original time zone".into())
        })?;
    let id = value["id"]
        .as_str()
        .ok_or_else(|| CoreError::CalDav("Microsoft event has no id".into()))?;
    let (status, body) = request_raw(
        reqwest::Method::GET,
        token,
        &format!("/me/events/{id}"),
        None,
        Some(zone),
    )
    .await?;
    if status != 200 {
        return Err(CoreError::CalDav(format!(
            "Graph all-day event request failed ({status})"
        )));
    }
    let formatted: serde_json::Value = serde_json::from_str(&body)?;
    if formatted["id"] != value["id"]
        || formatted["isAllDay"].as_bool() != Some(true)
        || !["start", "end"].iter().all(|key| {
            graph_wall_time(&formatted[key])
                .is_some_and(|wall| wall.time() == chrono::NaiveTime::MIN)
        })
    {
        return Err(CoreError::CalDav(
            "Microsoft did not return the original all-day dates".into(),
        ));
    }
    *value = formatted;
    Ok(())
}

pub(crate) fn parse_delta_page(page: &serde_json::Value) -> Result<DeltaPage> {
    let link = |key| -> Result<Option<String>> {
        page.get(key)
            .map(|value| {
                let link = value
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| CoreError::CalDav("invalid Graph continuation link".into()))?;
                graph_url(link)?;
                Ok(link.to_owned())
            })
            .transpose()
    };
    let next_link = link("@odata.nextLink")?;
    let delta_link = link("@odata.deltaLink")?;
    if next_link.is_some() == delta_link.is_some() {
        return Err(CoreError::CalDav(
            "Graph calendar page needs a continuation or final sync link".into(),
        ));
    }
    let values = page["value"]
        .as_array()
        .ok_or_else(|| CoreError::CalDav("missing Graph calendar event list".into()))?;
    let events = values
        .iter()
        .map(|v| {
            parse_delta_event(v)
                .ok_or_else(|| CoreError::CalDav("incomplete Graph calendar event".into()))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(DeltaPage {
        events,
        next_link,
        delta_link,
    })
}

fn parse_delta_event(v: &serde_json::Value) -> Option<DeltaEvent> {
    let id = v.get("id")?.as_str()?.trim();
    if id.is_empty() {
        return None;
    }
    let id = id.to_owned();
    if let Some(removed) = v.get("@removed") {
        if removed.get("reason")?.as_str()? != "deleted" {
            return None;
        }
        return Some(DeltaEvent {
            id,
            removed: true,
            ical_uid: None,
            event_type: None,
            series_master_id: None,
            etag: None,
            subject: None,
            description: None,
            body_preview: None,
            online_meeting: false,
            teams: false,
            location: None,
            organizer_email: None,
            attendees: Vec::new(),
            join_url: None,
            start_ms: 0,
            end_ms: None,
            all_day: false,
            cancelled: false,
        });
    }
    let s = |path: &[&str]| -> Option<String> {
        let mut cur = v;
        for k in path {
            cur = cur.get(k)?;
        }
        cur.as_str()
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
    };
    let body = v.get("body")?;
    let content = body.get("content")?.as_str()?;
    let online_meeting =
        v["isOnlineMeeting"].as_bool() == Some(true) || v["onlineMeeting"].is_object();
    let mut own_link = None;
    let description = match body
        .get("contentType")?
        .as_str()?
        .to_ascii_lowercase()
        .as_str()
    {
        "html" => {
            let (notes, link) = own_notes(content, online_meeting);
            own_link = link;
            mail_parser::decoders::html::html_to_text(&notes)
        }
        "text" => content.to_owned(),
        _ => return None,
    };
    v.get("subject")?.as_str()?;
    let all_day = v.get("isAllDay").and_then(|x| x.as_bool()).unwrap_or(false);
    let attendees = v
        .get("attendees")
        .and_then(|x| x.as_array())?
        .iter()
        .map(|a| {
            let email = a
                .get("emailAddress")
                .and_then(|e| e.get("address"))
                .and_then(|x| x.as_str())?
                .to_string();
            let name = a
                .get("emailAddress")
                .and_then(|e| e.get("name"))
                .and_then(|x| x.as_str())
                .map(|s| s.to_string());
            let partstat = a
                .get("status")
                .and_then(|st| st.get("response"))
                .and_then(|x| x.as_str())
                .map(|r| match r {
                    "accepted" | "organizer" => "ACCEPTED".to_string(),
                    "declined" => "DECLINED".to_string(),
                    "tentativelyAccepted" => "TENTATIVE".to_string(),
                    _ => "NEEDS-ACTION".to_string(),
                });
            Some((email, name, partstat))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(DeltaEvent {
        removed: false,
        ical_uid: s(&["iCalUId"]),
        event_type: s(&["type"]),
        series_master_id: s(&["seriesMasterId"]),
        etag: s(&["@odata.etag"]).or_else(|| s(&["changeKey"])),
        subject: s(&["subject"]),
        description: Some(description.trim().to_owned()).filter(|s| !s.is_empty()),
        body_preview: s(&["bodyPreview"]),
        online_meeting,
        teams: online_meeting && v["onlineMeetingProvider"].as_str() == Some(TEAMS_PROVIDER),
        location: s(&["location", "displayName"]),
        organizer_email: s(&["organizer", "emailAddress", "address"]),
        attendees,
        join_url: s(&["onlineMeeting", "joinUrl"])
            .or_else(|| s(&["onlineMeetingUrl"]))
            .or(own_link),
        start_ms: event_time(v, "start", "originalStartTimeZone", all_day)?,
        end_ms: Some(event_time(v, "end", "originalEndTimeZone", all_day)?),
        all_day,
        cancelled: v
            .get("isCancelled")
            .and_then(|x| x.as_bool())
            .unwrap_or(false),
        id,
    })
}

/// For an all-day item, Comail's grid expects the event's civil date at
/// local midnight. A UTC instant would display the previous date west of UTC.
fn event_time(
    event: &serde_json::Value,
    field: &str,
    original_zone: &str,
    all_day: bool,
) -> Option<i64> {
    use chrono::TimeZone;
    let time = event.get(field)?;
    let wall = graph_wall_time(time)?;
    if !all_day {
        return parse_graph_time(Some(time));
    }
    let date = if wall.time() == chrono::NaiveTime::MIN {
        wall.date()
    } else {
        // If Graph converted the original midnight to UTC, recover the
        // original civil date before converting it to the device's midnight.
        let zone: chrono_tz::Tz = event.get(original_zone)?.as_str()?.parse().ok()?;
        let civil = wall.and_utc().with_timezone(&zone);
        if civil.time() != chrono::NaiveTime::MIN {
            return None;
        }
        civil.date_naive()
    };
    Some(
        chrono::Local
            .from_local_datetime(&date.and_time(chrono::NaiveTime::MIN))
            .earliest()?
            .timestamp_millis(),
    )
}

/// Parse a Graph `{ dateTime, timeZone }` pair into epoch ms. Graph returns
/// UTC unless a Prefer header asks otherwise (we don't), so the local-style
/// string is interpreted as UTC.
fn parse_graph_time(v: Option<&serde_json::Value>) -> Option<i64> {
    Some(graph_wall_time(v?)?.and_utc().timestamp_millis())
}

fn graph_wall_time(v: &serde_json::Value) -> Option<chrono::NaiveDateTime> {
    let dt = v.get("dateTime")?.as_str()?;
    let fmt = if dt.contains('.') {
        "%Y-%m-%dT%H:%M:%S%.f"
    } else {
        "%Y-%m-%dT%H:%M:%S"
    };
    chrono::NaiveDateTime::parse_from_str(dt, fmt).ok()
}

/// Graph's `dateTime` field is a local-style ISO string paired with `timeZone`.
/// We pass UTC, so format the instant as `YYYY-MM-DDTHH:MM:SS`; all-day events
/// must sit on a midnight boundary.
fn graph_datetime(ms: i64, all_day: bool) -> Result<String> {
    let dt = chrono::DateTime::from_timestamp_millis(ms)
        .ok_or_else(|| CoreError::Other("invalid timestamp".into()))?;
    Ok(if all_day {
        dt.with_timezone(&chrono::Local)
            .format("%Y-%m-%dT00:00:00")
            .to_string()
    } else {
        dt.format("%Y-%m-%dT%H:%M:%S").to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_requests_keep_the_configured_api_origin_and_opaque_query() {
        let continuation = format!("{GRAPH_BASE}/me/calendarView/delta?$skiptoken=a%2Bb%3D");
        assert_eq!(graph_url(&continuation).unwrap().as_str(), continuation);
        assert_eq!(
            graph_url("/me/events").unwrap().as_str(),
            format!("{GRAPH_BASE}/me/events")
        );
        for unsupported in [
            "https://calendar.example.test/v1.0/me/events",
            "http://graph.microsoft.com/v1.0/me/events",
            "https://graph.microsoft.com:8443/v1.0/me/events",
            "https://graph.microsoft.com/beta/me/events",
            "//graph.microsoft.com/v1.0/me/events",
        ] {
            assert!(graph_url(unsupported).is_err());
        }
    }

    #[test]
    fn parses_delta_event_fields() {
        let v = serde_json::json!({
            "id": "AAMkAD1",
            "@odata.etag": "W/\"abc\"",
            "iCalUId": "040000008200E0",
            "type": "singleInstance",
            "subject": "Standup",
            "bodyPreview": "daily",
            "body":{"contentType":"html","content":"<p>daily with the complete agenda</p>"},
            "isAllDay": false,
            "isCancelled": false,
            "location": { "displayName": "Room 1" },
            "organizer": { "emailAddress": { "address": "boss@x.com", "name": "Boss" } },
            "attendees": [
                { "emailAddress": { "address": "a@x.com", "name": "A" },
                  "status": { "response": "tentativelyAccepted" } }
            ],
            "onlineMeeting": { "joinUrl": "https://teams.microsoft.com/l/x" },
            "start": { "dateTime": "2026-08-01T09:00:00.0000000", "timeZone": "UTC" },
            "end": { "dateTime": "2026-08-01T10:00:00.0000000", "timeZone": "UTC" }
        });
        let ev = parse_delta_event(&v).unwrap();
        assert!(!ev.removed);
        assert_eq!(ev.subject.as_deref(), Some("Standup"));
        assert_eq!(
            ev.description.as_deref(),
            Some("daily with the complete agenda")
        );
        assert_eq!(ev.ical_uid.as_deref(), Some("040000008200E0"));
        assert_eq!(ev.location.as_deref(), Some("Room 1"));
        assert_eq!(ev.organizer_email.as_deref(), Some("boss@x.com"));
        assert_eq!(ev.attendees[0].2.as_deref(), Some("TENTATIVE"));
        assert_eq!(
            ev.join_url.as_deref(),
            Some("https://teams.microsoft.com/l/x")
        );
        // 2026-08-01T09:00Z
        assert_eq!(ev.start_ms, 1_785_574_800_000);
        assert_eq!(ev.end_ms, Some(1_785_578_400_000));
    }

    #[test]
    fn parses_series_master_id_on_occurrence() {
        let v = serde_json::json!({
            "id": "AAMkAD1-occ1",
            "type": "occurrence",
            "subject": "Recurring",
            "attendees": [],
            "body": {"contentType":"text","content":""},
            "seriesMasterId": "AAMkAD1-master",
            "start": { "dateTime": "2026-08-01T09:00:00.0000000", "timeZone": "UTC" },
            "end": { "dateTime": "2026-08-01T10:00:00.0000000", "timeZone": "UTC" }
        });
        let ev = parse_delta_event(&v).unwrap();
        assert_eq!(ev.series_master_id.as_deref(), Some("AAMkAD1-master"));
    }

    #[test]
    fn parses_removed_delta_item() {
        let v = serde_json::json!({
            "id": "gone1",
            "@removed": { "reason": "deleted" }
        });
        let ev = parse_delta_event(&v).unwrap();
        assert!(ev.removed);
        assert_eq!(ev.id, "gone1");
    }

    #[test]
    fn delta_url_uses_z_suffix() {
        let url = delta_url("CAL1", 1_785_574_800_000, 1_785_578_400_000).unwrap();
        assert_eq!(
            url,
            "https://graph.microsoft.com/v1.0/me/calendars/CAL1/calendarView/delta\
             ?startDateTime=2026-08-01T09:00:00Z&endDateTime=2026-08-01T10:00:00Z"
        );
    }

    #[test]
    fn parses_time_without_fraction() {
        let v = serde_json::json!({ "dateTime": "2026-08-01T09:00:00", "timeZone": "UTC" });
        assert_eq!(parse_graph_time(Some(&v)), Some(1_785_574_800_000));
    }
    #[test]
    fn all_day_dates_round_trip_across_the_date_line_and_dst() {
        // Local dates are also tested in separate processes with TZ=New_York and Tokyo.
        for (utc, original, expected) in [
            ("2026-03-07T15:00:00", "Asia/Tokyo", "2026-03-08"),
            ("2026-03-08T05:00:00", "America/New_York", "2026-03-08"),
            ("2026-03-09T04:00:00", "America/New_York", "2026-03-09"),
            ("2026-03-08T00:00:00", "UTC", "2026-03-08"),
        ] {
            let item = serde_json::json!({"start":{"dateTime":utc,"timeZone":"UTC"},"originalStartTimeZone":original});
            let ms = event_time(&item, "start", "originalStartTimeZone", true).unwrap();
            assert_eq!(
                graph_datetime(ms, true).unwrap(),
                format!("{expected}T00:00:00")
            );
            let local = chrono::DateTime::from_timestamp_millis(ms)
                .unwrap()
                .with_timezone(&chrono::Local);
            assert_eq!(
                local.format("%Y-%m-%d %H:%M:%S").to_string(),
                format!("{expected} 00:00:00")
            );
        }
    }
    #[test]
    fn retried_creates_keep_the_same_transaction_id_after_local_changes() {
        let mut event = GraphEvent {
            subject: "Original",
            body_html: None,
            location: None,
            start_ms: 10_000_000,
            end_ms: 11_000_000,
            all_day: false,
            attendees: vec![],
            teams: false,
        };
        let stable_uid = "meeting-42@comail";
        let first = event_payload(&event, Some(stable_uid)).unwrap();
        event.subject = "Edited";
        let retry = event_payload(&event, Some(stable_uid)).unwrap();
        assert_eq!(first["transactionId"], stable_uid);
        assert_eq!(retry["transactionId"], first["transactionId"]);
        assert!(
            event_payload(&event, None)
                .unwrap()
                .get("transactionId")
                .is_none()
        );
    }
}
