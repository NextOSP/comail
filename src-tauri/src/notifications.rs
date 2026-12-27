//! Durable native desktop-notification delivery.
//!
//! Sync owns eligibility and enqueues an immutable presentation snapshot in
//! SQLite. This host-side worker is deliberately independent of the webview so
//! tray-hidden windows and temporarily unmounted frontend listeners cannot lose
//! notifications.

use comail_core::{BodyExcerpt, Core, NotificationOutboxItem, RoutedTab};
use std::collections::VecDeque;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::AppHandle;
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_notification::NotificationExt;
use tokio::time::MissedTickBehavior;

const POLL_INTERVAL: Duration = Duration::from_secs(3);
const DISPATCH_BATCH: i64 = 16;
const MAX_RETRY_DELAY_MS: i64 = 5 * 60 * 1_000;
/// How long to hold a notification while its thread awaits AI routing before
/// giving up and scoping against the thread's Important/Other fallback bucket
/// (the tab the list shows it under meanwhile).
const MAX_ROUTING_WAIT_MS: i64 = 30_000;
/// How far out a still-routing notification is deferred between re-checks.
const ROUTING_RECHECK_MS: i64 = 3_000;
/// How long a notification waits for its body to download when the body
/// excerpt is on, before showing without one.
const MAX_BODY_WAIT_MS: i64 = 15_000;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// What to do with one due notification once the user's scope is applied.
enum Decision {
    Deliver,
    /// Wait for the thread's tab to resolve; re-check at this epoch-ms.
    Defer(i64),
    Suppress(&'static str),
}

/// Whether a resolved route key passes the configured notification scope.
/// `"all"` lets everything through; `"tabs"` matches the selected route keys;
/// any other value (including the default `"important"`) keeps the historical
/// Important-only behavior.
fn scope_allows(scope: &str, tabs: &[String], routed_key: &str) -> bool {
    match scope {
        "all" => true,
        "tabs" => tabs.iter().any(|t| t == routed_key),
        _ => routed_key == "important",
    }
}

/// Decide one item's fate without claiming it, so a wait-for-routing deferral
/// never consumes a delivery attempt.
async fn delivery_decision(
    core: &Core,
    item: &NotificationOutboxItem,
    scope: &str,
    tabs: &[String],
    now: i64,
) -> Decision {
    // "all" needs no tab lookup at all.
    if scope == "all" {
        return Decision::Deliver;
    }
    let Some(thread_id) = item.thread_id else {
        return Decision::Suppress("thread unavailable for notification scope");
    };
    match core.notification_thread_tab(thread_id).await {
        Ok(Some(RoutedTab::Resolved(key))) => {
            if scope_allows(scope, tabs, &key) {
                Decision::Deliver
            } else {
                Decision::Suppress("out of notification scope")
            }
        }
        Ok(Some(RoutedTab::Pending { fallback })) => {
            if now - item.created_at < MAX_ROUTING_WAIT_MS {
                Decision::Defer(now + ROUTING_RECHECK_MS)
            } else if scope_allows(scope, tabs, &fallback) {
                Decision::Deliver
            } else {
                Decision::Suppress("out of notification scope")
            }
        }
        Ok(None) => Decision::Suppress("thread no longer present"),
        Err(error) => {
            tracing::warn!(outbox_id = item.id, %error, "notification tab lookup failed");
            Decision::Defer(now + ROUTING_RECHECK_MS)
        }
    }
}

/// Start the single notification dispatcher of a mail engine.
pub fn spawn_dispatcher(app: AppHandle, core: Core) -> tauri::async_runtime::JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        if let Err(error) = core.recover_notification_deliveries().await {
            tracing::warn!(%error, "notification outbox recovery failed");
        }

        let mut tick = tokio::time::interval(POLL_INTERVAL);
        tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut copied_messages = VecDeque::new();
        loop {
            tick.tick().await;
            dispatch_due(
                &core,
                &mut copied_messages,
                |code| app.clipboard().write_text(code),
                |title, body| app.notification().builder().title(title).body(body).show(),
            )
            .await;
        }
    })
}

async fn dispatch_due(
    core: &Core,
    copied_messages: &mut VecDeque<i64>,
    mut write_clipboard: impl FnMut(&str) -> tauri_plugin_clipboard_manager::Result<()>,
    mut notify: impl FnMut(String, String) -> tauri_plugin_notification::Result<()>,
) {
    let settings = match core.get_settings().await {
        Ok(settings) => settings,
        Err(error) => {
            tracing::warn!(%error, "notification dispatcher could not read settings");
            return;
        }
    };
    let notifications_enabled = settings.notifications_enabled;
    let scope = settings.notification_scope;
    let tabs = settings.notification_tabs;
    let due = match core.due_notifications(DISPATCH_BATCH).await {
        Ok(due) => due,
        Err(error) => {
            tracing::warn!(%error, "notification dispatcher could not read outbox");
            return;
        }
    };

    for item in due {
        // The notification snapshot may still have a code even if the message
        // changed after enqueue. Never fall back to displaying that raw subject.
        let code = if settings.copy_verification_codes || notifications_enabled {
            match comail_core::otp::extract(&item.subject, "") {
                Some(code) => Some(code),
                None => core
                    .message_verification_code(item.message_id)
                    .await
                    .ok()
                    .flatten(),
            }
        } else {
            None
        };
        // Copying codes and showing notifications have independent settings.
        let copied = match code.as_deref().filter(|_| settings.copy_verification_codes) {
            Some(code) => {
                match copy_once(copied_messages, item.message_id, || write_clipboard(code)) {
                    Ok(()) => true,
                    Err(error) => {
                        tracing::warn!(outbox_id = item.id, %error, "copying verification code failed");
                        false
                    }
                }
            }
            None => false,
        };

        // Master switch off: claim and suppress so the row reaches a terminal
        // state instead of being re-listed every cycle.
        if !notifications_enabled {
            if core
                .claim_notification_delivery(item.id)
                .await
                .unwrap_or(false)
            {
                suppress(core, item.id, "notifications disabled").await;
            }
            continue;
        }

        // Apply the user's scope before claiming, so waiting for a thread's tab
        // to resolve never consumes a delivery attempt.
        match delivery_decision(core, &item, &scope, &tabs, now_ms()).await {
            Decision::Deliver => {}
            Decision::Defer(not_before) => {
                if let Err(error) = core.defer_notification_delivery(item.id, not_before).await {
                    tracing::warn!(outbox_id = item.id, %error, "notification defer failed");
                }
                continue;
            }
            Decision::Suppress(reason) => {
                if core
                    .claim_notification_delivery(item.id)
                    .await
                    .unwrap_or(false)
                {
                    suppress(core, item.id, reason).await;
                }
                continue;
            }
        }

        // Optional body excerpt. Never for verification-code mail: the body
        // would reveal the code the banner deliberately hides or reformats.
        let excerpt = if settings.notification_body_excerpt && code.is_none() {
            match core.notification_body_excerpt(item.message_id).await {
                Ok(BodyExcerpt::Text(text)) => Some(text),
                Ok(BodyExcerpt::Pending) if now_ms() - item.created_at < MAX_BODY_WAIT_MS => {
                    // The body usually lands within seconds of the headers.
                    let not_before = now_ms() + ROUTING_RECHECK_MS;
                    if let Err(error) = core.defer_notification_delivery(item.id, not_before).await
                    {
                        tracing::warn!(outbox_id = item.id, %error, "notification defer failed");
                    }
                    continue;
                }
                Ok(_) => None,
                Err(error) => {
                    tracing::warn!(outbox_id = item.id, %error, "notification excerpt lookup failed");
                    None
                }
            }
        } else {
            None
        };

        match core.claim_notification_delivery(item.id).await {
            Ok(true) => {}
            Ok(false) => continue,
            Err(error) => {
                tracing::warn!(outbox_id = item.id, %error, "notification claim failed");
                continue;
            }
        }

        let (title, body) = notification_copy(
            &item,
            code.as_deref(),
            settings.copy_verification_codes,
            copied,
            excerpt.as_deref(),
        );
        match notify(title, body) {
            Ok(()) => match core.mark_notification_delivered(item.id).await {
                Ok(true) => {}
                Ok(false) => tracing::warn!(
                    outbox_id = item.id,
                    "native notification sent but outbox state was no longer claimable"
                ),
                Err(error) => tracing::warn!(
                    outbox_id = item.id,
                    %error,
                    "native notification sent but delivery state could not be persisted"
                ),
            },
            Err(error) => {
                let delay_ms = retry_delay_ms(item.attempts.saturating_add(1));
                tracing::warn!(
                    outbox_id = item.id,
                    attempts = item.attempts.saturating_add(1),
                    delay_ms,
                    %error,
                    "native notification failed; scheduled retry"
                );
                if let Err(db_error) = core
                    .retry_notification_delivery(item.id, delay_ms, error.to_string())
                    .await
                {
                    tracing::warn!(
                        outbox_id = item.id,
                        %db_error,
                        "notification retry state could not be persisted"
                    );
                }
            }
        }
    }
}

async fn suppress(core: &Core, id: i64, reason: &'static str) {
    match core.suppress_notification_delivery(id, reason).await {
        Ok(true) => {}
        Ok(false) => tracing::warn!(outbox_id = id, reason, "notification suppression lost race"),
        Err(error) => {
            tracing::warn!(outbox_id = id, reason, %error, "notification suppression failed")
        }
    }
}

fn notification_copy(
    item: &NotificationOutboxItem,
    code: Option<&str>,
    show_code: bool,
    copied: bool,
    excerpt: Option<&str>,
) -> (String, String) {
    let sender = nonempty(item.sender_name.as_deref())
        .or_else(|| nonempty(item.sender_addr.as_deref()))
        .unwrap_or("Slim Email");
    if let Some(code) = code {
        if !show_code {
            return (sender.to_owned(), "New message".to_owned());
        }
        let body = if copied {
            format!("{sender} · Copied to clipboard")
        } else {
            sender.to_owned()
        };
        return (format!("Verification code {code}"), body);
    }
    let subject = nonempty(Some(&item.subject)).unwrap_or("New message");
    match nonempty(excerpt) {
        Some(excerpt) => (sender.to_owned(), format!("{subject}\n{excerpt}")),
        None => (sender.to_owned(), subject.to_owned()),
    }
}

/// A retry must not overwrite the clipboard after a successful copy.
fn copy_once<E>(
    copied: &mut VecDeque<i64>,
    message_id: i64,
    write: impl FnOnce() -> Result<(), E>,
) -> Result<(), E> {
    if !copied.contains(&message_id) {
        write()?;
        if copied.len() == 64 {
            copied.pop_front();
        }
        copied.push_back(message_id);
    }
    Ok(())
}

fn nonempty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

/// Exponential retry beginning at five seconds and capped at five minutes.
fn retry_delay_ms(attempt: i64) -> i64 {
    let exponent = attempt.saturating_sub(1).clamp(0, 6) as u32;
    (5_000_i64.saturating_mul(1_i64 << exponent)).min(MAX_RETRY_DELAY_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: Option<&str>, address: Option<&str>, subject: &str) -> NotificationOutboxItem {
        NotificationOutboxItem {
            id: 1,
            account_id: 2,
            message_id: 3,
            thread_id: Some(4),
            sender_name: name.map(str::to_owned),
            sender_addr: address.map(str::to_owned),
            subject: subject.to_owned(),
            state: "pending".to_owned(),
            attempts: 0,
            not_before: None,
            created_at: 0,
            claimed_at: None,
            delivered_at: None,
            suppressed_at: None,
            suppression_reason: None,
            last_error: None,
        }
    }

    #[test]
    fn copy_prefers_name_then_address_and_has_safe_fallbacks() {
        assert_eq!(
            notification_copy(
                &item(Some(" Alice "), Some("alice@test.dev"), " Hi "),
                None,
                false,
                false,
                None
            ),
            ("Alice".to_owned(), "Hi".to_owned())
        );
        assert_eq!(
            notification_copy(
                &item(Some(" "), Some(" alice@test.dev "), ""),
                None,
                false,
                false,
                None
            ),
            ("alice@test.dev".to_owned(), "New message".to_owned())
        );
        assert_eq!(
            notification_copy(&item(None, None, "Subject"), None, false, false, None),
            ("Slim Email".to_owned(), "Subject".to_owned())
        );
    }

    #[test]
    fn excerpt_follows_the_subject_and_blank_excerpts_are_dropped() {
        let mail = item(Some("Alice"), None, "Lunch");
        assert_eq!(
            notification_copy(&mail, None, false, false, Some("Noon at the usual place?")),
            (
                "Alice".to_owned(),
                "Lunch\nNoon at the usual place?".to_owned()
            )
        );
        assert_eq!(
            notification_copy(&mail, None, false, false, Some("  ")),
            ("Alice".to_owned(), "Lunch".to_owned())
        );
    }

    #[tokio::test]
    async fn code_alerts_respect_scope_and_the_separate_clipboard_switch() {
        use comail_core::db::repo;
        let tmp = tempfile::tempdir().unwrap();
        let core = Core::start(comail_core::config::Paths::for_tests(tmp.path()))
            .await
            .unwrap();
        core.db.write(|conn| {
            conn.execute_batch(
                "INSERT INTO accounts
                    (id,email,provider,auth_kind,username,imap_host,imap_port,smtp_host,smtp_port,created_at)
                 VALUES (1,'test@example.invalid','imap','password','test','localhost',993,'localhost',465,0);
                 INSERT INTO folders (id,account_id,imap_name,role) VALUES (1,1,'INBOX','inbox');
                 INSERT INTO threads (id,account_id,routed_tab) VALUES (1,1,'other');
                 INSERT INTO messages (id,account_id,folder_id,thread_id,subject,date)
                 VALUES (1,1,1,1,'Your verification code is 123456',0);"
            )?;
            Ok(())
        }).await.unwrap();

        for (enabled, scope, tabs, expected_alert) in [
            (true, "important", vec![], false),
            (true, "tabs", vec!["important"], false),
            (true, "tabs", vec!["other"], true),
            (true, "all", vec![], true),
            (false, "all", vec![], false),
        ] {
            for allow_copy in [false, true] {
                let mut settings = core.get_settings().await.unwrap();
                settings.notifications_enabled = enabled;
                settings.notification_scope = scope.into();
                settings.notification_tabs = tabs.iter().map(|t| t.to_string()).collect();
                settings.copy_verification_codes = allow_copy;
                core.db
                    .write(move |conn| {
                        repo::settings::set(conn, &settings)?;
                        conn.execute("DELETE FROM notification_outbox", [])?;
                        repo::notifications::enqueue(conn, 1)?;
                        Ok(())
                    })
                    .await
                    .unwrap();

                let mut clipboard = Vec::new();
                let mut alerts = Vec::new();
                dispatch_due(
                    &core,
                    &mut VecDeque::new(),
                    |code| {
                        clipboard.push(code.to_owned());
                        Ok(())
                    },
                    |title, body| {
                        alerts.push((title, body));
                        Ok(())
                    },
                )
                .await;
                assert_eq!(!clipboard.is_empty(), allow_copy);
                assert_eq!(!alerts.is_empty(), expected_alert);
                if let Some((title, body)) = alerts.first() {
                    assert_eq!(
                        title.contains("123456") || body.contains("123456"),
                        allow_copy
                    );
                }
                assert!(core.due_notifications(1).await.unwrap().is_empty());
            }
        }
    }

    #[test]
    fn code_visibility_and_clipboard_status_follow_their_own_settings() {
        let mail = item(
            Some("Test service"),
            None,
            "Your verification code is 123456",
        );
        let code = comail_core::otp::extract(&mail.subject, "");
        assert_eq!(
            notification_copy(&mail, code.as_deref(), false, false, None),
            ("Test service".into(), "New message".into())
        );
        assert_eq!(
            notification_copy(&mail, code.as_deref(), true, false, None),
            ("Verification code 123456".into(), "Test service".into())
        );
        assert_eq!(
            notification_copy(&mail, code.as_deref(), true, true, None),
            (
                "Verification code 123456".into(),
                "Test service · Copied to clipboard".into()
            )
        );
    }

    #[test]
    fn clipboard_retries_only_a_failed_write() {
        let mut copied = VecDeque::new();
        assert!(copy_once(&mut copied, 7, || Err(())).is_err());
        assert!(copy_once(&mut copied, 7, || Ok::<_, ()>(())).is_ok());
        assert!(copy_once(&mut copied, 7, || Err(())).is_ok());
        assert_eq!(copied.len(), 1);
    }

    #[test]
    fn scope_gates_by_routed_tab() {
        let tabs = vec!["important".to_owned(), "split:3".to_owned()];

        // "all" ignores the tab entirely.
        assert!(scope_allows("all", &[], "other"));
        assert!(scope_allows("all", &[], "label:9"));

        // "tabs" matches only the selected route keys.
        assert!(scope_allows("tabs", &tabs, "important"));
        assert!(scope_allows("tabs", &tabs, "split:3"));
        assert!(!scope_allows("tabs", &tabs, "other"));
        assert!(!scope_allows("tabs", &tabs, "split:4"));

        // The default (and any unknown value) is Important-only.
        assert!(scope_allows("important", &tabs, "important"));
        assert!(!scope_allows("important", &tabs, "other"));
        assert!(!scope_allows("", &tabs, "other"));
    }

    #[test]
    fn retry_backoff_is_bounded() {
        assert_eq!(retry_delay_ms(1), 5_000);
        assert_eq!(retry_delay_ms(2), 10_000);
        assert_eq!(retry_delay_ms(5), 80_000);
        assert_eq!(retry_delay_ms(7), MAX_RETRY_DELAY_MS);
        assert_eq!(retry_delay_ms(100), MAX_RETRY_DELAY_MS);
    }
}
