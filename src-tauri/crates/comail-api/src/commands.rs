use crate::inputs::*;
use crate::{OpenUrl, Policy};
use comail_core::Core;
use comail_core::error::{CoreError, Result};
use comail_core::models::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Declares each command once: `Policy name(arguments) => { body }`. The body
/// sees `core` and `open_url`, and its value is the reply.
macro_rules! commands {
    (|$core:ident, $open_url:ident|
        $($(#[$doc:meta])* $policy:ident $name:ident($($arg:ident: $ty:ty),* $(,)?) => $body:block)*
    ) => {
        /// Every command [`dispatch`] answers.
        pub const COMMANDS: &[(&str, Policy)] = &[$((stringify!($name), Policy::$policy)),*];

        /// Run one command with the arguments the interface sent (an object
        /// with camelCase keys). Returns the reply as JSON text; an error is
        /// the JSON the interface localizes (`CoreError::to_ipc_json`).
        pub async fn dispatch(
            $core: &Core,
            command: &str,
            args: &Value,
            $open_url: OpenUrl,
        ) -> std::result::Result<String, String> {
            let reply = match command {
                $(stringify!($name) => {
                    #[derive(Deserialize)]
                    #[serde(rename_all = "camelCase")]
                    struct Args { $($arg: $ty),* }
                    // Boxed so one command's locals don't size every call.
                    Box::pin(async move {
                        let Args { $($arg),* } = parse(command, args)?;
                        reply(&$body)
                    })
                    .await
                })*
                _ => Err(CoreError::Other(format!("unknown command {command}"))),
            };
            reply.map_err(|e| e.to_ipc_json())
        }
    };
}

fn parse<'a, T: Deserialize<'a>>(command: &str, args: &'a Value) -> Result<T> {
    static NONE: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| serde_json::json!({}));
    T::deserialize(if args.is_null() { &*NONE } else { args })
        .map_err(|e| CoreError::Other(format!("invalid arguments for {command}: {e}")))
}

fn reply<T: Serialize>(value: &T) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}

commands! { |core, open_url|
    LocalRead list_accounts() => {
        core.list_accounts().await?
    }

    Online add_account_password(args: AddPasswordAccountArgs) => {
        core.add_account_password(args).await?
    }

    Online set_account_password(account_id: i64, password: String) => {
        core.set_account_password(account_id, password).await?
    }

    Online test_connection(args: AddPasswordAccountArgs) => {
        core.test_connection(&args).await
    }

    OfflineOp set_account_display_name(account_id: i64, name: String) => {
        core.set_account_display_name(account_id, &name).await?
    }

    Online remove_account(account_id: i64) => {
        core.remove_account(account_id).await?
    }

    Online start_oauth(provider: Provider, signup: Option<bool>) => {
        core.start_oauth(provider, signup.unwrap_or(false), open_url).await?
    }

    Online reauth_account(account_id: i64) => {
        core.reauth_account(account_id, open_url).await?
    }

    Online cancel_oauth() => {
        core.cancel_oauth();
    }

    LocalRead list_threads(
        view: View,
        split_id: Option<i64>,
        account_id: Option<i64>,
        label_id: Option<i64>,
        folder_id: Option<i64>,
        cursor: Option<i64>,
        limit: Option<i64>,
    ) => {
        core
            .list_threads(
                view,
                split_id,
                account_id,
                label_id,
                folder_id,
                cursor,
                limit.unwrap_or(50),
            )
            .await?
    }

    LocalRead get_thread(thread_id: i64) => {
        core.get_thread(thread_id).await?
    }

    Online prepare_compose_source(message_id: i64, forward: bool) => {
        core.prepare_compose_source(message_id, forward).await?
    }

    Online get_body(message_id: i64) => {
        core.get_body(message_id).await?
    }

    LocalRead thread_unsubscribe_message(thread_id: i64) => {
        core.thread_unsubscribe_message(thread_id).await?
    }

    LocalRead sender_inbox_threads(message_id: i64) => {
        core.sender_inbox_threads(message_id).await?
    }

    Online unsubscribe_message(message_id: i64) => {
        core.unsubscribe_message(message_id).await?
    }

    LocalRead list_subscriptions(account_id: Option<i64>) => {
        core.list_subscriptions(account_id).await?
    }

    LocalRead list_folders(account_id: Option<i64>) => {
        core.list_folders(account_id).await?
    }

    Online create_archive_folder(account_id: i64, language: String) => {
        core.create_archive_folder(account_id, language).await?
    }

    OfflineOp perform_action(args: PerformActionArgs) => {
        core.perform_action(args).await?
    }

    OfflineOp undo_last() => {
        let undone = core.undo_last().await?;
        serde_json::json!({ "undone": undone })
    }

    OfflineOp cancel_send(action_id: i64) => {
        let cancelled = core.cancel_send(action_id).await?;
        serde_json::json!({ "cancelled": cancelled })
    }

    OfflineOp send_now(action_id: i64) => {
        let sent = core.send_now(action_id).await?;
        serde_json::json!({ "sent": sent })
    }

    OfflineOp save_draft(args: SaveDraftArgs) => {
        let draft_id = core.save_draft(args).await?;
        serde_json::json!({ "draftId": draft_id })
    }

    LocalRead get_draft(draft_id: i64) => {
        core.get_draft(draft_id).await?
    }

    OfflineOp reopen_draft(draft_id: i64) => {
        core.reopen_draft(draft_id).await?
    }

    OfflineOp delete_draft(draft_id: i64) => {
        core.delete_draft(draft_id).await?
    }

    OfflineOp queue_send(args: QueueSendArgs) => {
        core.queue_send(args).await?
    }

    /// Extracts the attachment to disk and returns its path (frontend opens it
    /// with the opener plugin).
    DeviceOnly get_attachment(attachment_id: i64) => {
        core.get_attachment(attachment_id).await?
    }

    /// The project's current notice (NOTIFICATION.md), or None when there is none.
    DeviceOnly fetch_notice() => {
        comail_core::notice::fetch_notice_markdown().await?
    }

    /// Save (download) an attachment to a caller-chosen destination path.
    DeviceOnly save_attachment(attachment_id: i64, dest: String) => {
        core.save_attachment(attachment_id, dest).await?
    }

    /// Converts the attachment to a safe in-app preview payload (sanitized
    /// HTML / text / cell grid / base64 media) without touching the disk.
    Online preview_attachment(attachment_id: i64) => {
        core.preview_attachment(attachment_id).await?
    }

    LocalRead list_contacts(prefix: String, account_id: Option<i64>, limit: Option<i64>) => {
        core.list_contacts(prefix, account_id, limit.unwrap_or(8)).await?
    }

    LocalRead suggest_contacts(query: String, account_id: Option<i64>, limit: Option<i64>) => {
        core.suggest_contacts(query, account_id, limit.unwrap_or(4)).await?
    }

    OfflineOp cancel_follow_up(thread_id: i64) => {
        core.cancel_follow_up(thread_id).await?
    }

    LocalRead last_sending_account(email: String) => {
        core.last_sending_account(email).await?
    }

    LocalRead list_events(start_ms: i64, end_ms: i64) => {
        core.list_events(start_ms, end_ms).await?
    }

    LocalRead events_for_message(message_id: i64) => {
        core.events_for_message(message_id).await?
    }

    OfflineOp create_event(args: CreateEventArgs) => {
        core.create_event_with(args, Some(open_url)).await?
    }

    OfflineOp rsvp_event(args: RsvpEventArgs) => {
        core.rsvp_event(args).await?
    }

    OfflineOp update_event(args: UpdateEventArgs) => {
        core.update_event_with(args, Some(open_url)).await?
    }

    /// Returns why the event's Zoom meeting couldn't be deleted, if it couldn't.
    OfflineOp delete_event(event_id: i64, notify: Option<bool>) => {
        core.delete_event(event_id, notify.unwrap_or(true)).await?
    }

    Online connect_calendar(args: ConnectCalendarArgs) => {
        if args.kind == "google" {
            let account_id = args.account_id;
            core
                .connect_google_calendar(account_id, open_url)
                .await?
        } else if args.kind == "microsoft" {
            let account_id = args.account_id;
            core
                .connect_microsoft_calendar(account_id, open_url)
                .await?
        } else {
            core.connect_calendar(args).await?
    }
    }

    /// Whether colleagues' photos load for a Microsoft account: "on", "off" or
    /// "unavailable".
    Online org_photos_status(account_id: i64) => {
        core.org_photos_status(account_id).await?
    }

    /// Let comail read colleagues' photos from the organization directory (asks
    /// in the browser).
    Online allow_org_photos(account_id: i64) => {
        core.allow_org_photos(account_id, open_url).await?
    }

    /// Changes a calendar provider or Zoom keeps refusing.
    LocalRead list_stuck_changes() => {
        core.db.read(|c| comail_core::calendar::stuck::list(c)).await?
    }

    /// Whether sent messages can be tracked, and why not.
    LocalRead open_tracking_status() => {
        core.open_tracking_status().await?
    }

    Online zoom_status() => {
        core.zoom_status().await?
    }

    /// Sign in to Zoom in the browser.
    Online connect_zoom() => {
        core.connect_zoom(open_url).await?
    }

    Online disconnect_zoom() => {
        core.disconnect_zoom().await?
    }

    Online disconnect_calendar(account_id: i64) => {
        core.disconnect_calendar(account_id).await?
    }

    LocalRead list_calendars(account_id: Option<i64>) => {
        core.list_calendars(account_id).await?
    }

    Online set_calendar_enabled(calendar_id: i64, enabled: bool) => {
        core.set_calendar_enabled(calendar_id, enabled).await?
    }

    Online set_calendar_color(calendar_id: i64, color: Option<String>) => {
        core.set_calendar_color(calendar_id, color).await?
    }

    Online set_default_calendar(calendar_id: i64) => {
        core.set_default_calendar(calendar_id).await?
    }

    Online calendar_sync_now(account_id: Option<i64>) => {
        core.calendar_sync_now(account_id).await?
    }

    Online connect_contacts(args: ConnectContactsArgs) => {
        core.connect_contacts(args).await?
    }

    Online disconnect_contacts(account_id: i64) => {
        core.disconnect_contacts(account_id).await?
    }

    LocalRead list_contact_servers() => {
        core.list_contact_servers().await?
    }

    Online set_address_book_enabled(address_book_id: i64, enabled: bool) => {
        core.set_address_book_enabled(address_book_id, enabled).await?
    }

    Online contacts_sync_now(account_id: Option<i64>) => {
        core.contacts_sync_now(account_id).await;
    }

    LocalRead get_contact_card(email: String) => {
        core.get_contact_card(email).await?
    }

    LocalRead list_calendar_logins() => {
        core.list_calendar_logins().await?
    }

    /// The frontend reports its startup show (first-run intro) is done - or that
    /// there is none - releasing the deferred account sync (and with it the first
    /// OS keyring access) in comail-core.
    DeviceOnly ui_ready() => {
        core.notify_ui_ready();
    }

    Online ai_status() => {
        core.ai_status().await?
    }

    /// Newest one-time code from mail received in the last `max_age_minutes`.
    LocalRead latest_verification_code(max_age_minutes: Option<i64>) => {
        core.latest_verification_code(max_age_minutes.unwrap_or(30)).await?
    }

    Online set_ai_key(api_key: String) => {
        core.set_ai_key(api_key).await?
    }

    Online set_decision_key(provider: String, api_key: String) => {
        core.set_decision_key(provider, api_key).await?
    }

    Online test_decision_provider() => {
        core.test_decision_provider().await?
    }

    Online create_category(name: String, color: String, description: String) => {
        core.create_category(name, color, description).await?
    }

    Online ai_list_models() => {
        core.ai_list_models().await?
    }

    Online ai_usage_stats() => {
        core.ai_usage_stats().await?
    }

    LocalRead email_stats() => {
        core.email_stats().await?
    }

    Online set_rule_webhook_token(rule_id: String, token: String) => {
        core.set_rule_webhook_token(rule_id, token).await?
    }

    Online test_rule_webhook(
        rule_id: String,
        rule_name: String,
        url: String,
        token: String,
        use_saved_token: bool,
    ) => {
        core.test_rule_webhook(rule_id, rule_name, url, token, use_saved_token).await?
    }

    Online has_rule_webhook_token(rule_id: String) => {
        core.has_rule_webhook_token(rule_id).await?
    }

    Online ai_plan_automation(prompt: String) => {
        core.ai_plan_automation(prompt).await?
    }

    Online ai_command(query: String) => {
        core.ai_command(query).await?
    }

    Online ai_search_filter(
        request: String,
        history: Option<Vec<comail_core::ai::search_filter::FilterTurn>>,
        account_id: Option<i64>,
    ) => {
        core.ai_search_filter(request, history.unwrap_or_default(), account_id).await?
    }

    Online ai_summarize(thread_id: i64) => {
        core.ai_summarize(thread_id).await?
    }

    Online ai_quick_replies(thread_id: i64) => {
        core.ai_quick_replies(thread_id).await?
    }

    Online ai_draft(
        thread_id: Option<i64>,
        reply_to_message_id: Option<i64>,
        instruction: String,
        current_draft: Option<String>,
        sender_name: Option<String>,
        voice: Option<bool>,
        has_signature: Option<bool>,
        tone: Option<String>,
        length: Option<String>,
        request_id: Option<String>,
    ) => {
        core
            .ai_draft(
                thread_id,
                reply_to_message_id,
                instruction,
                current_draft.unwrap_or_default(),
                sender_name.unwrap_or_default(),
                voice,
                has_signature.unwrap_or(false),
                tone,
                length,
                request_id,
            )
            .await?
    }

    Online ai_translate(
        text: String,
        target: String,
        target_name: String,
        source: Option<String>,
        request_id: Option<String>,
    ) => {
        core.ai_translate(text, target, target_name, source, request_id).await?
    }

    LocalRead detect_language(text: String) => {
        core.detect_language(&text)
    }

    Online ai_draft_actions(thread_id: Option<i64>, draft: String) => {
        core.ai_draft_actions(thread_id, draft).await?
    }

    Online ai_proofread(body: String) => {
        core.ai_proofread(body).await?
    }

    Online ai_signature(name: String, email: String) => {
        core.ai_signature(name, email).await?
    }

    Online ai_learn_voice() => {
        core.ai_learn_voice().await?
    }

    Online assistant_send(chat_id: Option<String>, text: String, account_id: Option<i64>) => {
        core.assistant_send(chat_id, text, account_id).await?
    }

    Online assistant_stop(turn_id: String) => {
        core.assistant_stop(turn_id).await?
    }

    Online assistant_decide(
        turn_id: String,
        step_id: String,
        approve: bool,
        note: Option<String>,
    ) => {
        core.assistant_decide(turn_id, step_id, approve, note).await?
    }

    Online assistant_list() => {
        core.assistant_list().await?
    }

    Online assistant_get(chat_id: String) => {
        core.assistant_get(chat_id).await?
    }

    Online assistant_rename(chat_id: String, title: String) => {
        core.assistant_rename(chat_id, title).await?
    }

    Online assistant_delete(chat_id: String) => {
        core.assistant_delete(chat_id).await?
    }

    DeviceOnly embedding_status() => {
        core.embedding_status().await?
    }

    DeviceOnly semantic_reindex() => {
        core.semantic_reindex().await?
    }

    Online search(args: SearchArgs) => {
        core.search(args.query, args.account_id, args.limit.unwrap_or(50)).await?
    }

    /// The live "what will this search do" summary behind the search box.
    LocalRead explain_search(query: String) => {
        core.explain_search(query).await?
    }

    /// Remember a thread opened from search results (local ranking feedback).
    OfflineOp record_search_open(query: String, thread_id: i64) => {
        core.record_search_open(query, thread_id).await?
    }

    OfflineOp clear_search_history() => {
        core.clear_search_history().await?
    }

    /// Fire-and-forget: pre-compute the query embedding while the user types so
    /// the search issued when they pause hits the cache.
    Online warm_search_embedding(query: String) => {
        core.warm_query_embedding(query).await;
    }

    LocalRead list_snippets() => {
        core.list_snippets().await?
    }

    Online save_snippet(snippet: SnippetInput) => {
        core
            .save_snippet(
                snippet.id,
                snippet.name,
                snippet.shortcut,
                snippet.subject,
                snippet.body_text,
            )
            .await?
    }

    Online delete_snippet(snippet_id: i64) => {
        core.delete_snippet(snippet_id).await?
    }

    OfflineOp use_snippet(snippet_id: i64) => {
        core.use_snippet(snippet_id).await?
    }

    LocalRead list_splits() => {
        core.list_splits().await?
    }

    Online save_split(
        split: SplitInput,
        apply_existing: Option<bool>,
        expected: Option<SplitRule>,
    ) => {
        core
            .save_split_if_current(
                split.id,
                split.name,
                split.position,
                split.query,
                split.condition,
                split.target,
                split.ai,
                split.count_all,
                apply_existing.unwrap_or(true),
                expected,
            )
            .await?
    }

    Online set_split_color(split_id: i64, color: Option<String>) => {
        core.set_split_color(split_id, color).await?
    }

    /// `apply_existing` (default true) also re-sorts inbox threads the change
    /// affects; false applies the rule to future mail only.
    Online delete_split(
        split_id: i64,
        apply_existing: Option<bool>,
        expected: Option<SplitRule>,
    ) => {
        core.delete_split_if_current(split_id, apply_existing.unwrap_or(true), expected).await?
    }

    /// How many inbox threads a pending save/delete/reorder would move.
    Online preview_rule_change(change: comail_core::route::reroute::RuleChange) => {
        core.preview_rule_change(change).await?
    }

    LocalRead find_matching_split(thread_id: i64) => {
        core.find_matching_split(thread_id).await?
    }

    /// Move threads into an inbox tab by hand (#227).
    OfflineOp move_to_tab(thread_ids: Vec<i64>, tab: String) => {
        core.move_to_tab(thread_ids, tab).await?
    }

    /// Why a thread is in its tab, with a trace of each split rule tried.
    LocalRead explain_route(thread_id: i64) => {
        core.explain_route(thread_id).await?
    }

    /// Dry-run a draft split condition against recent mail.
    Online preview_split_condition(condition: RuleCondition, limit: Option<usize>) => {
        core.preview_split_condition(condition, limit.unwrap_or(5)).await?
    }

    /// Persist the shared top-to-bottom order of custom splits and auto-label tabs.
    Online reorder_tabs(order: Vec<TabRef>, apply_existing: Option<bool>) => {
        let order = order.into_iter().map(|t| (t.kind, t.id)).collect();
        core
            .reorder_tabs(order, apply_existing.unwrap_or(true))
            .await?
    }

    LocalRead list_labels() => {
        core.list_labels().await?
    }

    Online save_label(label: LabelInput) => {
        core.save_label(label.id, label.name, label.color, label.position).await?
    }

    Online delete_label(label_id: i64) => {
        core.delete_label(label_id).await?
    }

    Online restore_auto_labels() => {
        core.restore_auto_labels().await?
    }

    Online sync_now(account_id: Option<i64>) => {
        core.sync_now(account_id).await?
    }

    Online get_sync_status() => {
        core.get_sync_status().await?
    }

    Online relabel_auto() => {
        core.relabel_auto().await?
    }

    Online reroute_all() => {
        core.reroute_all().await?
    }

    LocalRead unread_counts(account_id: Option<i64>) => {
        core.unread_counts(account_id).await?
    }

    LocalRead tab_totals(account_id: Option<i64>) => {
        core.tab_totals(account_id).await?
    }

    Online sender_avatar(email: String) => {
        core.sender_avatar(&email).await
    }

    LocalRead get_settings() => {
        core.get_settings().await?
    }

    OfflineOp set_settings(settings: Settings) => {
        core.set_settings(settings).await?
    }

    DeviceOnly export_settings(
        kind: String,
        include_secrets: bool,
        password: Option<String>,
        path: String,
        local: Option<serde_json::Map<String, serde_json::Value>>,
    ) => {
        core
            .export_settings(
                kind,
                include_secrets,
                password,
                path,
                local.unwrap_or_default(),
            )
            .await?
    }

    DeviceOnly inspect_settings_file(path: String, password: Option<String>) => {
        core.inspect_settings_file(path, password).await?
    }

    DeviceOnly import_settings(path: String, password: Option<String>, include_secrets: bool) => {
        core.import_settings(path, password, include_secrets).await?
    }

    DeviceOnly mcp_status() => {
        core.mcp_status().await?
    }

    DeviceOnly mcp_get_token() => {
        core.mcp_token().await?
    }

    DeviceOnly mcp_regenerate_token() => {
        core.mcp_regenerate_token().await?
    }

    DeviceOnly mcp_activity() => {
        core.mcp_activity()
    }

    DeviceOnly mcp_list_clients() => {
        core.mcp_list_clients().await?
    }

    DeviceOnly mcp_client_snippet(id: String) => {
        core.mcp_client_snippet(id).await?
    }
}
