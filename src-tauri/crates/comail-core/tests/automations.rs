//! Automation rules on new mail: deterministic conditions (the rule decision
//! API), AI instructions answered by a decision model (a local stand-in for
//! TypeSafe Jev), and the "provider down" path that must leave mail for a
//! later retry instead of dropping or blocking it.

mod support;

use comail_core::Core;
use comail_core::accounts::credentials::{Credentials, Slot};
use comail_core::config::Paths;
use comail_core::db::{Db, repo};
use comail_core::models::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A localhost port with nothing listening: connections are refused instantly.
fn dead_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    port
}

/// Minimal OpenRouter-dialect decisions endpoint: every `noul` question gets
/// `probability`, every `choice` question `choice` (or its first option).
/// Returns the port and the captured request bodies.
async fn fake_decisions(probability: f64) -> (u16, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    fake_decisions_with(probability, None).await
}

async fn fake_decisions_with(
    probability: f64,
    choice: Option<&'static str>,
) -> (u16, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    let open = std::sync::Arc::new(tokio::sync::Semaphore::new(
        tokio::sync::Semaphore::MAX_PERMITS,
    ));
    fake_decisions_behind(probability, choice, open).await
}

/// The same, but each answer waits for a permit of `gate`.
async fn fake_decisions_behind(
    probability: f64,
    choice: Option<&'static str>,
    gate: std::sync::Arc<tokio::sync::Semaphore>,
) -> (u16, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let (log, gate) = (log.clone(), gate.clone());
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                // Read headers, then exactly Content-Length body bytes.
                let body = loop {
                    let n = sock.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf).to_string();
                    if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                        let len = head
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if rest.len() >= len {
                            break rest.to_string();
                        }
                    }
                };
                let req: serde_json::Value = serde_json::from_str(&body).unwrap();
                log.lock().unwrap().push(body);
                gate.acquire().await.unwrap().forget();
                let mut answers = serde_json::Map::new();
                for (name, q) in req["questions"].as_object().unwrap() {
                    if q["type"] == "noul" {
                        answers.insert(
                            name.clone(),
                            serde_json::json!({"type": "noul", "noul": probability}),
                        );
                    } else if q["type"] == "choice" {
                        let first = q["criteria"]
                            .as_object()
                            .unwrap()
                            .keys()
                            .next()
                            .unwrap()
                            .clone();
                        answers.insert(
                            name.clone(),
                            serde_json::json!({
                                "type": "choice",
                                "choice": choice.map(str::to_string).unwrap_or(first),
                                "confidence": 0.9,
                            }),
                        );
                    }
                }
                let out = serde_json::json!({
                    "model": req["model"],
                    "answers": answers,
                    "usage": {"input_tokens": 12, "output_tokens": 0},
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{out}",
                    out.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    (port, seen)
}

fn rule(
    id: &str,
    instruction: &str,
    condition: Option<RuleCondition>,
    prefix: &str,
) -> AiAutomationRule {
    AiAutomationRule {
        id: id.into(),
        name: id.into(),
        source_prompt: String::new(),
        instruction: instruction.into(),
        enabled: true,
        actions: vec![AiAutomationAction {
            kind: "subject_prefix".into(),
            value: prefix.into(),
        }],
        condition,
        min_confidence: None,
        read_body: false,
    }
}

/// Seed an offline account, three inbound messages (two recent, one too old
/// to automate) and the settings, all before the core starts.
async fn seed(db: &Db, settings: Settings) -> Vec<i64> {
    let day = 24 * 60 * 60 * 1000;
    seed_mail(
        db,
        settings,
        vec![
            ("billing@vendor.test", "Invoice 1042", 0, false),
            ("friend@pals.test", "Dinner?", 0, false),
            ("billing@vendor.test", "Invoice 0999", 10 * day, false),
        ],
    )
    .await
}

/// Seed an offline account, one inbox thread per `(from, subject, age in ms,
/// automated)` and the settings, all before the core starts.
async fn seed_mail(
    db: &Db,
    settings: Settings,
    mail: Vec<(&'static str, &'static str, i64, bool)>,
) -> Vec<i64> {
    db.write(move |conn| {
        let port = dead_port();
        let account_id = repo::accounts::insert(
            conn,
            &repo::accounts::NewAccount {
                email: "me@example.com",
                display_name: None,
                provider: Provider::Imap,
                auth_kind: AuthKind::Password,
                username: "me",
                imap_host: "127.0.0.1",
                imap_port: port,
                smtp_host: "127.0.0.1",
                smtp_port: port,
                imap_security: Default::default(),
                trusted_certificate: None,
            },
        )?;
        let inbox = repo::folders::upsert(conn, account_id, "INBOX", None, Some(roles::INBOX))?;
        let mut ids = Vec::new();
        for (i, (from, subject, age, automated)) in mail.into_iter().enumerate() {
            let thread_id = repo::threads::create(conn, account_id, None, subject)?;
            let msg = repo::messages::NewMessage {
                account_id,
                folder_id: inbox,
                uid: Some(i as i64 + 1),
                message_id: Some(format!("m{i}@example.com")),
                gm_msgid: None,
                gm_thrid: None,
                subject: subject.into(),
                from: Some(Address {
                    name: None,
                    email: from.into(),
                }),
                to: vec![Address {
                    name: None,
                    email: "me@example.com".into(),
                }],
                cc: vec![],
                bcc: vec![],
                date: now_ms() - age,
                internal_date: None,
                is_read: false,
                is_starred: false,
                is_draft: false,
                is_outgoing: false,
                is_automated: automated,
                has_attachments: false,
                size: None,
                snippet: "amount due".into(),
                references: vec![],
                list_unsubscribe: None,
                list_unsubscribe_post: None,
                sender_addr: None,
            };
            repo::messages::insert(conn, &msg, thread_id)?;
            repo::threads::recompute(conn, thread_id)?;
            ids.push(thread_id);
        }
        repo::settings::set(conn, &settings)?;
        Ok(ids)
    })
    .await
    .expect("seed")
}

/// (local subject prefix, automations_applied) of each thread's message.
async fn state(db: &Db, threads: &[i64]) -> Vec<(String, bool)> {
    let threads = threads.to_vec();
    db.read(move |conn| {
        let mut out = Vec::new();
        for t in threads {
            out.push(conn.query_row(
                "SELECT COALESCE(local_subject_prefix,''), automations_applied
                 FROM messages WHERE thread_id = ?1",
                [t],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?);
        }
        Ok(out)
    })
    .await
    .unwrap()
}

fn vendor_condition() -> RuleCondition {
    RuleCondition::Sender {
        op: TextOp::EndsWith,
        value: "@vendor.test".into(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn condition_and_decision_model_rules_apply_once() {
    if !support::in_test_process(condition_and_decision_model_rules_apply_once, false) {
        return;
    }
    let (port, seen) = fake_decisions(0.9).await;
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths::for_tests(tmp.path());
    paths.ensure().unwrap();
    let db = Db::open(&paths.db_file()).unwrap();

    let mut settings = Settings::default();
    settings.decision_provider = "custom".into();
    settings.decision_base_url = format!("http://127.0.0.1:{port}/api/alpha/decisions");
    settings.decision_model = "typesafe/jev-1.14".into();
    settings.ai_automation_rules = vec![
        // Deterministic only: no model call.
        rule("vendor", "", Some(vendor_condition()), "[V] "),
        // Condition-gated AI rule: only vendor mail is asked about.
        rule(
            "invoice",
            "It is an invoice",
            Some(vendor_condition()),
            "[INV] ",
        ),
    ];
    let threads = seed(&db, settings).await;

    let core = Core::start(Paths::for_tests(tmp.path())).await.unwrap();
    // The background router may race us; both paths converge on one result.
    while core.run_automations(50).await.unwrap() > 0 {}

    let s = state(&db, &threads).await;
    assert_eq!(
        s[0],
        ("[V] [INV] ".to_string(), true),
        "both rules, in rule order"
    );
    assert_eq!(
        s[1],
        (String::new(), true),
        "no rule matched, still settled"
    );
    assert_eq!(s[2], (String::new(), true), "too old to automate");

    let bodies = seen.lock().unwrap().clone();
    assert_eq!(
        bodies.len(),
        1,
        "one decision call, only for the gated thread"
    );
    assert!(bodies[0].contains("\"noul\"") && bodies[0].contains("Invoice 1042"));

    // Once per message: a second pass changes nothing.
    assert_eq!(core.run_automations(50).await.unwrap(), 0);
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_provider_down_retries_later() {
    if !support::in_test_process(decision_provider_down_retries_later, false) {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths::for_tests(tmp.path());
    paths.ensure().unwrap();
    let db = Db::open(&paths.db_file()).unwrap();

    let mut settings = Settings::default();
    settings.decision_provider = "custom".into();
    settings.decision_base_url = format!("http://127.0.0.1:{}/api/alpha/decisions", dead_port());
    settings.ai_automation_rules = vec![rule("invoice", "It is an invoice", None, "[INV] ")];
    let threads = seed(&db, settings).await;

    let core = Core::start(Paths::for_tests(tmp.path())).await.unwrap();
    assert!(core.run_automations(50).await.is_err(), "every call failed");
    let s = state(&db, &threads).await;
    assert_eq!(s[0], (String::new(), false), "left for a later retry");
    assert_eq!(s[1], (String::new(), false), "left for a later retry");
    assert_eq!(s[2], (String::new(), true), "too old to automate");
}

/// Each thread's stored tab.
async fn tabs(db: &Db, threads: &[i64]) -> Vec<Option<String>> {
    let threads = threads.to_vec();
    db.read(move |conn| {
        let mut out = Vec::new();
        for t in threads {
            out.push(
                conn.query_row("SELECT routed_tab FROM threads WHERE id = ?1", [t], |r| {
                    r.get(0)
                })?,
            );
        }
        Ok(out)
    })
    .await
    .unwrap()
}

fn invoice_split_check() -> AiCheck {
    AiCheck {
        instruction: "It is an invoice".into(),
        min_confidence: None,
    }
}

/// Split rules with an AI check: the decision model answers it, a dead primary
/// falls through to the backup, and with no AI at all the check counts as
/// "no" instead of leaving mail stuck as pending.
#[tokio::test(flavor = "multi_thread")]
async fn split_ai_check_uses_backup_and_works_without_ai() {
    if !support::in_test_process(split_ai_check_uses_backup_and_works_without_ai, false) {
        return;
    }
    let (port, seen) = fake_decisions(0.9).await;
    for with_ai in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::for_tests(tmp.path());
        paths.ensure().unwrap();
        let db = Db::open(&paths.db_file()).unwrap();
        let mut settings = Settings::default();
        if with_ai {
            // Primary is down; the backup answers.
            settings.decision_provider = "custom".into();
            settings.decision_base_url =
                format!("http://127.0.0.1:{}/api/alpha/decisions", dead_port());
            settings.decision_backups = vec![DecisionEndpoint {
                provider: "custom".into(),
                model: "typesafe/jev-1.14".into(),
                base_url: format!("http://127.0.0.1:{port}/api/alpha/decisions"),
                format: "openrouter".into(),
            }];
        }
        let threads = seed(&db, settings).await;
        let core = Core::start(Paths::for_tests(tmp.path())).await.unwrap();
        let split = core
            .save_split(
                None,
                "Invoices".into(),
                0,
                SplitRuleQuery::default(),
                Some(RuleCondition::Sender {
                    op: TextOp::EndsWith,
                    value: "@vendor.test".into(),
                }),
                None,
                Some(invoice_split_check()),
                false,
                true,
            )
            .await
            .unwrap();
        core.reroute_all().await.unwrap();
        while core.classify_pending(50).await.unwrap() > 0 {}

        let t = tabs(&db, &threads).await;
        let key = format!("split:{}", split.id);
        if with_ai {
            assert_eq!(t[0].as_deref(), Some(key.as_str()), "AI said invoice");
            assert_eq!(
                t[2].as_deref(),
                Some(key.as_str()),
                "old mail re-sorted too"
            );
        } else {
            assert_ne!(t[0].as_deref(), Some(key.as_str()), "no AI: check is no");
        }
        assert_ne!(
            t[1].as_deref(),
            Some(key.as_str()),
            "condition gates the check"
        );
        assert!(
            t.iter().all(|k| k.as_deref() != Some("pending")),
            "nothing left pending: {t:?}"
        );
    }
    let bodies = seen.lock().unwrap().clone();
    assert!(!bodies.is_empty());
    assert!(
        bodies.iter().all(|b| !b.contains("Dinner")),
        "only gated threads are sent to the model"
    );
}

/// A custom category is offered to the decision model and routes mail.
#[tokio::test(flavor = "multi_thread")]
async fn custom_category_is_chosen_by_decision_model() {
    if !support::in_test_process(custom_category_is_chosen_by_decision_model, false) {
        return;
    }
    let (port, seen) = fake_decisions_with(0.9, Some("Receipts")).await;
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths::for_tests(tmp.path());
    paths.ensure().unwrap();
    let db = Db::open(&paths.db_file()).unwrap();
    let mut settings = Settings::default();
    settings.ai_categorize = true;
    settings.decision_provider = "custom".into();
    settings.decision_base_url = format!("http://127.0.0.1:{port}/api/alpha/decisions");
    let threads = seed(&db, settings).await;
    let core = Core::start(Paths::for_tests(tmp.path())).await.unwrap();
    let cat = core
        .create_category(
            "Receipts".into(),
            "#888888".into(),
            "Purchase receipts".into(),
        )
        .await
        .unwrap();
    assert!(cat.is_auto);
    core.reroute_all().await.unwrap();
    while core.classify_pending(50).await.unwrap() > 0 {}

    let t = tabs(&db, &threads).await;
    let key = format!("label:{}", cat.id);
    assert_eq!(t[0].as_deref(), Some(key.as_str()), "{t:?}");
    let bodies = seen.lock().unwrap().clone();
    assert!(
        bodies.iter().any(|b| b.contains("Purchase receipts")),
        "guidance sent"
    );
}

/// A category made while the model still thinks about the old list: those
/// answers must not count, and making it must not wait for the model.
#[tokio::test(flavor = "multi_thread")]
async fn answers_from_before_a_category_existed_are_dropped() {
    if !support::in_test_process(answers_from_before_a_category_existed_are_dropped, false) {
        return;
    }
    let gate = std::sync::Arc::new(tokio::sync::Semaphore::new(0));
    let (port, seen) = fake_decisions_behind(0.9, Some("Receipts"), gate.clone()).await;
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths::for_tests(tmp.path());
    paths.ensure().unwrap();
    let db = Db::open(&paths.db_file()).unwrap();
    let mut settings = Settings::default();
    settings.ai_categorize = true;
    settings.decision_provider = "custom".into();
    settings.decision_base_url = format!("http://127.0.0.1:{port}/api/alpha/decisions");
    let threads = seed(&db, settings).await;
    let set_all = async |tab: &'static str| {
        db.write(move |c| Ok(c.execute("UPDATE threads SET routed_tab = ?1", [tab])?))
            .await
            .unwrap()
    };
    let moment = std::time::Duration::from_millis(25);
    set_all("pending").await;
    let core = Core::start(Paths::for_tests(tmp.path())).await.unwrap();
    let old = tokio::spawn({
        let core = core.clone();
        async move { core.classify_pending(50).await }
    });
    // The model has the question, with the old list.
    for _ in 0..600 {
        if !seen.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(moment).await;
    }
    assert!(!seen.lock().unwrap().is_empty(), "nobody asked the model");
    let making = core.create_category(
        "Receipts".into(),
        "#888888".into(),
        "Purchase receipts".into(),
    );
    let cat = tokio::time::timeout(std::time::Duration::from_secs(20), making)
        .await
        .expect("making a category waits for the model")
        .unwrap();
    // Sort everything again, and only then let the old answers arrive.
    set_all("other").await;
    let again = tokio::spawn({
        let core = core.clone();
        async move { core.reroute_all().await }
    });
    let waiting = async || {
        let t = tabs(&db, &threads).await;
        t.iter().all(|k| k.as_deref() == Some("pending"))
    };
    for _ in 0..600 {
        if waiting().await {
            break;
        }
        tokio::time::sleep(moment).await;
    }
    assert!(waiting().await, "not sorted again");
    gate.add_permits(1000);
    old.await.unwrap().unwrap();
    again.await.unwrap().unwrap();
    while core.classify_pending(50).await.unwrap() > 0 {}

    let key = format!("label:{}", cat.id);
    let t = tabs(&db, &threads).await;
    assert!(
        t.iter().all(|k| k.as_deref() == Some(key.as_str())),
        "{t:?}"
    );
}

/// A rule's own confidence bar overrides the global one.
#[tokio::test(flavor = "multi_thread")]
async fn per_rule_confidence_overrides_global() {
    if !support::in_test_process(per_rule_confidence_overrides_global, false) {
        return;
    }
    let (port, _) = fake_decisions(0.8).await;
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths::for_tests(tmp.path());
    paths.ensure().unwrap();
    let db = Db::open(&paths.db_file()).unwrap();
    let mut settings = Settings::default();
    settings.decision_provider = "custom".into();
    settings.decision_base_url = format!("http://127.0.0.1:{port}/api/alpha/decisions");
    let mut strict = rule(
        "strict",
        "It is an invoice",
        Some(vendor_condition()),
        "[S] ",
    );
    strict.min_confidence = Some(0.95);
    let lenient = rule(
        "lenient",
        "It is an invoice",
        Some(vendor_condition()),
        "[L] ",
    );
    settings.ai_automation_rules = vec![strict, lenient];
    let threads = seed(&db, settings).await;
    let core = Core::start(Paths::for_tests(tmp.path())).await.unwrap();
    while core.run_automations(50).await.unwrap() > 0 {}
    let s = state(&db, &threads).await;
    assert_eq!(s[0].0, "[L] ", "0.8 passes the global 0.6 but not 0.95");
}

/// Mark the one-shot startup re-sort done, so it can't race a test's own.
async fn skip_backfill(db: &Db) {
    db.write(|conn| {
        conn.execute(
            "INSERT INTO route_cache (sender_domain, route_key)
             VALUES ('__routing_backfill__', '1')",
            [],
        )?;
        Ok(())
    })
    .await
    .unwrap();
}

/// A rule that moves mail matching `condition` to the tab `route`.
fn route_rule(id: &str, condition: RuleCondition, route: &str) -> AiAutomationRule {
    AiAutomationRule {
        id: id.into(),
        name: id.into(),
        source_prompt: String::new(),
        instruction: String::new(),
        enabled: true,
        actions: vec![AiAutomationAction {
            kind: "route_to".into(),
            value: route.into(),
        }],
        condition: Some(condition),
        min_confidence: None,
        read_body: false,
    }
}

fn sorted_ids(page: ThreadPage) -> Vec<i64> {
    let mut ids: Vec<i64> = page.threads.iter().map(|t| t.id).collect();
    ids.sort();
    ids
}

/// The reporter's tabs in #103: the built-in categories replaced by three.
async fn reporter_categories(core: &Core) -> Vec<Label> {
    for label in core.list_labels().await.unwrap() {
        if label.is_auto {
            core.delete_label(label.id).await.unwrap();
        }
    }
    let mut out = Vec::new();
    for name in ["Notifications", "Newsletters", "Invites"] {
        out.push(
            core.create_category(name.into(), "#888888".into(), String::new())
                .await
                .unwrap(),
        );
    }
    out
}

/// Issue #103: rules made under Rules & automations never filed the mail
/// already in the inbox. "Run automations" only re-ran split rules and
/// categories, and the automation rules only ever saw newly received mail.
#[tokio::test(flavor = "multi_thread")]
async fn run_automations_files_mail_already_in_the_inbox() {
    if !support::in_test_process(run_automations_files_mail_already_in_the_inbox, false) {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths::for_tests(tmp.path());
    paths.ensure().unwrap();
    let db = Db::open(&paths.db_file()).unwrap();
    let day = 24 * 60 * 60 * 1000;
    let threads = seed_mail(
        &db,
        Settings::default(),
        vec![
            (
                "notifications@github.com",
                "Re: [NextOSP/comail] Understanding tabs and tagging (Issue #103)",
                0,
                true,
            ),
            (
                "wordpress@blog.example",
                "[My Blog] Please moderate: \"Hello world\"",
                12 * day,
                true,
            ),
            ("friend@pals.test", "Dinner?", 0, false),
        ],
    )
    .await;
    skip_backfill(&db).await;
    let core = Core::start(Paths::for_tests(tmp.path())).await.unwrap();
    // The mail arrived before any rule existed, so it counts as handled.
    core.run_automations(50).await.unwrap();

    // Notifications is the first of the reporter's three tabs.
    let tab_id = reporter_categories(&core).await[0].id;
    let notifications = format!("label:{tab_id}");
    let mut settings = core.get_settings().await.unwrap();
    settings.ai_automation_rules = vec![
        route_rule(
            "github",
            RuleCondition::Sender {
                op: TextOp::EndsWith,
                value: "@github.com".into(),
            },
            &notifications,
        ),
        route_rule(
            "wordpress",
            RuleCondition::Sender {
                op: TextOp::Contains,
                value: "wordpress".into(),
            },
            &notifications,
        ),
    ];
    core.set_settings(settings).await.unwrap();

    // The background pass only looks at new mail: nothing here moves.
    assert_eq!(core.run_automations(50).await.unwrap(), 0);
    assert_eq!(tabs(&db, &threads).await, vec![None, None, None]);
    // "Re-run auto labels" re-sorts without running the rules.
    core.relabel_auto().await.unwrap();
    assert_eq!(tabs(&db, &threads).await, vec![None, None, None]);

    // "Run automations".
    core.reroute_all().await.unwrap();
    let filed = vec![Some(notifications.clone()), Some(notifications), None];
    assert_eq!(tabs(&db, &threads).await, filed);
    let tab = core
        .list_threads(View::Inbox, None, None, Some(tab_id), None, None, 50)
        .await
        .unwrap();
    assert_eq!(sorted_ids(tab), vec![threads[0], threads[1]]);
    let other = core
        .list_threads(View::Inbox, Some(-2), None, None, None, None, 50)
        .await
        .unwrap();
    assert!(other.threads.is_empty(), "nothing left in Other");

    // Running it again changes nothing.
    core.reroute_all().await.unwrap();
    assert_eq!(tabs(&db, &threads).await, filed);
}

/// Issue #103: giving a conversation a category's label files it under that
/// tab, and it stays there through re-sorts until the label comes off. Other
/// labels stay plain tags.
#[tokio::test(flavor = "multi_thread")]
async fn category_label_moves_the_conversation_to_its_tab() {
    if !support::in_test_process(category_label_moves_the_conversation_to_its_tab, false) {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths::for_tests(tmp.path());
    paths.ensure().unwrap();
    let db = Db::open(&paths.db_file()).unwrap();
    let threads = seed_mail(
        &db,
        Settings::default(),
        vec![
            ("news@letters.example", "This week in Rust", 0, true),
            ("friend@pals.test", "Dinner?", 0, false),
        ],
    )
    .await;
    skip_backfill(&db).await;
    let core = Core::start(Paths::for_tests(tmp.path())).await.unwrap();
    let categories = reporter_categories(&core).await;
    let newsletters = categories[1].id;
    let label = |kind, thread: i64, label_id: i64| PerformActionArgs {
        kind,
        thread_ids: vec![thread],
        params: Some(ActionParams {
            wake_at: None,
            target_folder_id: None,
            label_id: Some(label_id),
        }),
    };

    core.perform_action(label(ActionKind::AddLabel, threads[0], newsletters))
        .await
        .unwrap();
    let key = format!("label:{newsletters}");
    assert_eq!(tabs(&db, &threads).await, vec![Some(key.clone()), None]);
    let tab = core
        .list_threads(View::Inbox, None, None, Some(newsletters), None, None, 50)
        .await
        .unwrap();
    assert_eq!(sorted_ids(tab), vec![threads[0]]);

    // A rule sending this sender elsewhere, then "Run automations": it stays.
    let mut settings = core.get_settings().await.unwrap();
    settings.ai_automation_rules = vec![route_rule(
        "letters",
        RuleCondition::Sender {
            op: TextOp::EndsWith,
            value: "@letters.example".into(),
        },
        "important",
    )];
    core.set_settings(settings).await.unwrap();
    core.reroute_all().await.unwrap();
    assert_eq!(tabs(&db, &threads).await, vec![Some(key), None]);

    // Taking the label off sends it back; the next run applies the rule.
    core.perform_action(label(ActionKind::RemoveLabel, threads[0], newsletters))
        .await
        .unwrap();
    assert_eq!(tabs(&db, &threads).await, vec![None, None]);
    core.reroute_all().await.unwrap();
    assert_eq!(
        tabs(&db, &threads).await,
        vec![Some("important".into()), None]
    );

    // A label that isn't a tab is just a tag.
    let work = core
        .save_label(None, "Work".into(), "#2563eb".into(), 0)
        .await
        .unwrap();
    core.perform_action(label(ActionKind::AddLabel, threads[1], work.id))
        .await
        .unwrap();
    assert_eq!(tabs(&db, &threads).await[1], None);

    // With category tabs switched off, a category label is a tag too.
    let mut settings = core.get_settings().await.unwrap();
    settings.auto_labels_enabled = false;
    core.set_settings(settings).await.unwrap();
    core.perform_action(label(ActionKind::AddLabel, threads[1], newsletters))
        .await
        .unwrap();
    assert_eq!(tabs(&db, &threads).await[1], None);
}

#[tokio::test(flavor = "multi_thread")]
async fn rule_queue_failure_rolls_back_all_actions_and_can_retry() {
    if !support::in_test_process(
        rule_queue_failure_rolls_back_all_actions_and_can_retry,
        false,
    ) {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths::for_tests(tmp.path());
    paths.ensure().unwrap();
    let db = Db::open(&paths.db_file()).unwrap();
    let mut invoice = rule("vendor", "", Some(vendor_condition()), "[Paid] ");
    for kind in ["mark_read", "star"] {
        invoice.actions.push(AiAutomationAction {
            kind: kind.into(),
            value: String::new(),
        });
    }
    let settings = Settings {
        ai_automation_rules: vec![invoice],
        ..Settings::default()
    };
    seed_mail(&db, settings, vec![("s@vendor.test", "Invoice", 0, false)]).await;
    db.write(|conn| {
        Ok(conn.execute_batch(
            "CREATE TRIGGER fail_star BEFORE INSERT ON pending_actions WHEN NEW.kind='star'
         BEGIN SELECT RAISE(ABORT, 'simulated queue failure'); END;",
        )?)
    })
    .await
    .unwrap();
    let core = Core::start(paths).await.unwrap();
    let state = || {
        db.read(|conn| {
            Ok(conn.query_row(
                "SELECT is_read,is_starred,automations_applied,COALESCE(local_subject_prefix,''),
         (SELECT count(*) FROM pending_actions WHERE kind IN ('mark_read','star')) FROM messages",
                [],
                |r| {
                    Ok((
                        r.get::<_, bool>(0)?,
                        r.get::<_, bool>(1)?,
                        r.get::<_, bool>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, i64>(4)?,
                    ))
                },
            )?)
        })
    };
    assert!(core.run_automations(50).await.is_err());
    assert_eq!(
        state().await.unwrap(),
        (false, false, false, String::new(), 0)
    );
    db.write(|conn| Ok(conn.execute_batch("DROP TRIGGER fail_star")?))
        .await
        .unwrap();
    core.run_automations(50).await.unwrap();
    assert_eq!(core.run_automations(50).await.unwrap(), 0);
    assert_eq!(
        state().await.unwrap(),
        (true, true, true, "[Paid] ".into(), 2)
    );
}

/// Requests a local endpoint received, as (head, body).
type Posts = std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>;

/// A local endpoint that records every request and answers 200.
async fn fake_webhook() -> (u16, Posts) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Posts::default();
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let log = log.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                // Read the head, then exactly Content-Length body bytes.
                let (head, body) = loop {
                    let n = sock.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
                        continue;
                    };
                    let head = String::from_utf8_lossy(&buf[..end]).to_string();
                    let len = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    let start = end + 4;
                    if buf.len() >= start + len {
                        let body = String::from_utf8_lossy(&buf[start..start + len]).to_string();
                        break (head, body);
                    }
                };
                log.lock().unwrap().push((head, body));
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await;
            });
        }
    });
    (port, seen)
}

/// The requests seen once there are `count` of them, or after ten seconds.
async fn received(seen: &Posts, count: usize) -> Vec<(String, String)> {
    for _ in 0..500 {
        if seen.lock().unwrap().len() >= count {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    seen.lock().unwrap().clone()
}

/// A `webhook` action announces a newly received message once, with its
/// text and the rule's bearer token, and stays quiet when "Run automations"
/// re-applies the rule to mail already in the inbox. The token stays with the
/// webhook's origin.
#[tokio::test(flavor = "multi_thread")]
async fn webhook_announces_new_mail_once_with_the_rule_token() {
    if !support::in_test_process(webhook_announces_new_mail_once_with_the_rule_token, false) {
        return;
    }
    let (port, seen) = fake_webhook().await;
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths::for_tests(tmp.path());
    paths.ensure().unwrap();
    let db = Db::open(&paths.db_file()).unwrap();

    let id = "vendor-hook";
    let mut hook = rule(id, "", Some(vendor_condition()), "[V] ");
    hook.name = "Vendor mail".into();
    hook.actions.push(AiAutomationAction {
        kind: "webhook".into(),
        value: format!("http://127.0.0.1:{port}/hooks/mail?source=comail"),
    });
    let mut settings = Settings::default();
    settings.ai_automation_rules = vec![hook];
    let threads = seed(&db, settings).await;
    skip_backfill(&db).await;
    // The account is offline, so the body the webhook waits for is already
    // downloaded; a message without one would be announced with a null body
    // after the wait.
    let vendor = threads[0];
    db.write(move |conn| {
        let message: i64 = conn.query_row(
            "SELECT id FROM messages WHERE thread_id = ?1",
            [vendor],
            |r| r.get(0),
        )?;
        let text = "Amount due: $40.\nPay by Friday.";
        repo::messages::store_body(conn, message, Some(text), None, None, false, None)
    })
    .await
    .unwrap();
    // Stored before the core starts, so the background pass sends it too.
    Credentials::default()
        .store(0, Slot::WebhookToken(id.into()), "s3cret-key")
        .unwrap();

    let core = Core::start(Paths::for_tests(tmp.path())).await.unwrap();
    // The background router may race us; either pass announces it once.
    while core.run_automations(50).await.unwrap() > 0 {}

    let posts = received(&seen, 1).await;
    assert_eq!(posts.len(), 1, "only the recent vendor mail is announced");
    let (head, body) = &posts[0];
    assert!(
        head.starts_with("POST /hooks/mail?source=comail HTTP/1.1"),
        "{head}"
    );
    let head = head.to_ascii_lowercase();
    assert!(head.contains("authorization: bearer s3cret-key"), "{head}");
    assert!(head.contains("content-type: application/json"), "{head}");
    let sent: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(sent["event"], "rule.matched");
    assert_eq!(
        sent["rule"],
        serde_json::json!({ "id": id, "name": "Vendor mail" })
    );
    let message = &sent["message"];
    assert_eq!(message["threadId"], threads[0]);
    assert_eq!(message["account"], "me@example.com");
    assert_eq!(message["messageId"], "m0@example.com");
    assert_eq!(
        message["from"],
        serde_json::json!({ "name": null, "email": "billing@vendor.test" })
    );
    assert_eq!(message["to"][0]["email"], "me@example.com");
    // The original subject, not the rule's local "[V] " prefix.
    assert_eq!(message["subject"], "Invoice 1042");
    assert_eq!(message["snippet"], "amount due");
    assert_eq!(message["hasAttachments"], false);
    assert_eq!(message["body"], "Amount due: $40.\nPay by Friday.");
    assert_eq!(message["bodyTruncated"], false);
    assert!(message["date"].as_str().unwrap().ends_with('Z'));

    // "Run automations" re-applies the rule to existing mail, quietly.
    core.reroute_all().await.unwrap();
    assert_eq!(core.run_automations(50).await.unwrap(), 0);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(seen.lock().unwrap().len(), 1, "existing mail stays quiet");

    // The token belongs to the rule's webhook and its origin: a new path
    // keeps it, another host drops it, and so does removing the webhook.
    let retarget = |settings: &mut Settings, url: String| {
        let hook = settings.ai_automation_rules[0]
            .actions
            .iter_mut()
            .find(|action| action.kind == "webhook")
            .unwrap();
        hook.value = url;
    };
    assert!(core.has_rule_webhook_token(id.into()).await.unwrap());
    let mut settings = core.get_settings().await.unwrap();
    retarget(&mut settings, format!("http://127.0.0.1:{port}/hooks/v2"));
    core.set_settings(settings).await.unwrap();
    assert!(core.has_rule_webhook_token(id.into()).await.unwrap());
    let mut settings = core.get_settings().await.unwrap();
    retarget(&mut settings, format!("http://localhost:{port}/hooks/v2"));
    core.set_settings(settings).await.unwrap();
    assert!(!core.has_rule_webhook_token(id.into()).await.unwrap());

    Credentials::default()
        .store(0, Slot::WebhookToken(id.into()), "s3cret-key")
        .unwrap();
    let mut settings = core.get_settings().await.unwrap();
    settings.ai_automation_rules[0]
        .actions
        .retain(|action| action.kind != "webhook");
    core.set_settings(settings).await.unwrap();
    assert!(!core.has_rule_webhook_token(id.into()).await.unwrap());

    // Set and cleared through the API; unsendable tokens are refused.
    let set = |rule: &str, token: &str| core.set_rule_webhook_token(rule.into(), token.into());
    set(id, " key-2 ").await.unwrap();
    assert!(core.has_rule_webhook_token(id.into()).await.unwrap());
    assert!(set(id, "two words").await.is_err());
    assert!(set("a:c0", "key").await.is_err());
    set(id, "").await.unwrap();
    assert!(!core.has_rule_webhook_token(id.into()).await.unwrap());
}

/// Store `text` as the downloaded body of each thread's message.
async fn store_bodies(db: &Db, bodies: Vec<(i64, &'static str)>) {
    db.write(move |conn| {
        for (thread, text) in bodies {
            let message: i64 = conn.query_row(
                "SELECT id FROM messages WHERE thread_id = ?1",
                [thread],
                |r| r.get(0),
            )?;
            repo::messages::store_body(conn, message, Some(text), None, None, false, None)?;
        }
        Ok(())
    })
    .await
    .unwrap();
}

/// Move each thread's messages to `folder`.
async fn move_threads(db: &Db, threads: Vec<i64>, folder: i64) {
    db.write(move |conn| {
        for thread in threads {
            conn.execute(
                "UPDATE messages SET folder_id = ?1 WHERE thread_id = ?2",
                [folder, thread],
            )?;
        }
        Ok(())
    })
    .await
    .unwrap();
}

/// Rules never act on mail in the Bin or Spam, so no webhook fires for it:
/// not for mail stored there (spam as it arrives, or mail deleted on another
/// device, which comes back as a new Bin row), and not for mail moved there
/// while its webhook waits for the body. A label that only ends in "Spam" is
/// not the Spam folder.
#[tokio::test(flavor = "multi_thread")]
async fn webhook_skips_mail_in_the_bin_or_spam() {
    use repo::folders::{DetectedRole, RoleSource};
    if !support::in_test_process(webhook_skips_mail_in_the_bin_or_spam, false) {
        return;
    }
    let (port, seen) = fake_webhook().await;
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths::for_tests(tmp.path());
    paths.ensure().unwrap();
    let db = Db::open(&paths.db_file()).unwrap();

    let mut hook = rule("vendor-hook", "", Some(vendor_condition()), "[V] ");
    hook.actions.push(AiAutomationAction {
        kind: "webhook".into(),
        value: format!("http://127.0.0.1:{port}/hook"),
    });
    let settings = Settings {
        ai_automation_rules: vec![hook],
        ..Default::default()
    };
    let minute = 60 * 1000;
    let threads = seed_mail(
        &db,
        settings,
        vec![
            ("billing@vendor.test", "Invoice in Spam", minute, false),
            ("billing@vendor.test", "Invoice in the Bin", minute, false),
            (
                "billing@vendor.test",
                "Invoice under a label",
                minute,
                false,
            ),
            // The newest, so its webhook goes out after the label's.
            (
                "billing@vendor.test",
                "Invoice binned while waiting",
                0,
                false,
            ),
        ],
    )
    .await;
    skip_backfill(&db).await;
    let (spam, bin, label) = db
        .write(|conn| {
            let account: i64 = conn.query_row("SELECT id FROM accounts", [], |r| r.get(0))?;
            let role = |role, source| Some(DetectedRole { role, source });
            let spam = repo::folders::upsert_detected(
                conn,
                account,
                "[Gmail]/Spam",
                Some("/"),
                role(roles::SPAM, RoleSource::SpecialUse),
            )?;
            // Gmail's legacy "Trash" label, without a role.
            let bin = repo::folders::upsert(conn, account, "Trash", Some("/"), None)?;
            let label = repo::folders::upsert_detected(
                conn,
                account,
                "Research/Spam",
                Some("/"),
                role(roles::SPAM, RoleSource::Name),
            )?;
            Ok((spam, bin, label))
        })
        .await
        .unwrap();
    move_threads(&db, vec![threads[0]], spam).await;
    move_threads(&db, vec![threads[1]], bin).await;
    move_threads(&db, vec![threads[2]], label).await;
    // The label's body is there; the last one's never downloads (offline),
    // so its webhook waits.
    store_bodies(&db, vec![(threads[2], "Amount due: $40.")]).await;

    let core = Core::start(Paths::for_tests(tmp.path())).await.unwrap();
    while core.run_automations(50).await.unwrap() > 0 {}
    let after = state(&db, &threads).await;
    assert_eq!(
        after,
        vec![
            (String::new(), true),
            (String::new(), true),
            ("[V] ".into(), true),
            ("[V] ".into(), true),
        ],
        "the rule skips Spam and the Bin, and runs under the label and in the inbox"
    );
    let posts = received(&seen, 1).await;
    assert_eq!(posts.len(), 1);
    let sent: serde_json::Value = serde_json::from_str(&posts[0].1).unwrap();
    assert_eq!(sent["message"]["subject"], "Invoice under a label");

    // Binned while its webhook waits for the body: once the body lands, the
    // webhook sees the Bin and stays quiet.
    move_threads(&db, vec![threads[3]], bin).await;
    store_bodies(&db, vec![(threads[3], "Amount due: $12.")]).await;
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    assert_eq!(seen.lock().unwrap().len(), 1, "mail in the Bin is not sent");
}

/// A rule that reads the full email sends the downloaded text to the decision
/// model in place of the preview; a rule that doesn't keeps to the preview,
/// even on an email another rule reads in full.
#[tokio::test(flavor = "multi_thread")]
async fn ai_check_reads_the_body_only_when_its_rule_asks() {
    if !support::in_test_process(ai_check_reads_the_body_only_when_its_rule_asks, false) {
        return;
    }
    let (port, seen) = fake_decisions(0.9).await;
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths::for_tests(tmp.path());
    paths.ensure().unwrap();
    let db = Db::open(&paths.db_file()).unwrap();

    let mut reader = rule(
        "reader",
        "It asks to pay by a date",
        Some(vendor_condition()),
        "[R] ",
    );
    reader.read_body = true;
    // Same email as `reader`, preview only.
    let skimmer = rule(
        "skimmer",
        "It is a reminder",
        Some(vendor_condition()),
        "[S] ",
    );
    let friends = RuleCondition::Sender {
        op: TextOp::EndsWith,
        value: "@pals.test".into(),
    };
    let preview = rule("preview", "It is an invitation", Some(friends), "[P] ");
    let settings = Settings {
        decision_provider: "custom".into(),
        decision_base_url: format!("http://127.0.0.1:{port}/api/alpha/decisions"),
        decision_model: "typesafe/jev-1.14".into(),
        ai_automation_rules: vec![reader, skimmer, preview],
        ..Default::default()
    };
    let threads = seed(&db, settings).await;
    skip_backfill(&db).await;
    store_bodies(
        &db,
        vec![
            (threads[0], "Amount due: $40.\nPay by Friday."),
            (threads[1], "Dinner at eight, my place."),
        ],
    )
    .await;

    let core = Core::start(Paths::for_tests(tmp.path())).await.unwrap();
    while core.run_automations(50).await.unwrap() > 0 {}

    let s = state(&db, &threads).await;
    assert_eq!(s[0].0, "[R] [S] ");
    assert_eq!(s[1].0, "[P] ");
    // (state, question ids) of every decision call, in no particular order.
    let mut calls: Vec<(String, Vec<String>)> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|body| {
            let request: serde_json::Value = serde_json::from_str(body).unwrap();
            let questions = request["questions"].as_object().unwrap();
            (
                request["state"].as_str().unwrap().to_string(),
                questions.keys().cloned().collect(),
            )
        })
        .collect();
    calls.sort();
    assert_eq!(
        calls,
        vec![
            (
                "From: billing@vendor.test\nSubject: Invoice 1042\n\nAmount due: $40.\nPay by Friday."
                    .to_string(),
                vec!["reader".to_string()],
            ),
            (
                "From: billing@vendor.test\nSubject: Invoice 1042\n\namount due".to_string(),
                vec!["skimmer".to_string()],
            ),
            (
                "From: friend@pals.test\nSubject: Dinner?\n\namount due".to_string(),
                vec!["preview".to_string()],
            ),
        ],
        "each check sees what its own rule asked for; bodies stay out of preview-only checks"
    );
}

/// The rule editor's Test button posts a made-up message once, with the token
/// typed in the form, or the rule's saved token only to the origin the saved
/// rule posts to, and reports what the receiver answered.
#[tokio::test(flavor = "multi_thread")]
async fn webhook_test_sends_a_sample_and_keeps_the_token_to_its_origin() {
    if !support::in_test_process(
        webhook_test_sends_a_sample_and_keeps_the_token_to_its_origin,
        false,
    ) {
        return;
    }
    let (port, seen) = fake_webhook().await;
    let (other_port, other_seen) = fake_webhook().await;
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths::for_tests(tmp.path());
    paths.ensure().unwrap();
    let db = Db::open(&paths.db_file()).unwrap();

    let id = "vendor-hook";
    let url = format!("http://127.0.0.1:{port}/hooks/mail");
    let mut hook = rule(id, "", Some(vendor_condition()), "[V] ");
    hook.actions.push(AiAutomationAction {
        kind: "webhook".into(),
        value: url.clone(),
    });
    let settings = Settings {
        ai_automation_rules: vec![hook],
        ..Default::default()
    };
    // No mail, so only the tests reach the endpoints.
    seed_mail(&db, settings, vec![]).await;
    skip_backfill(&db).await;
    Credentials::default()
        .store(0, Slot::WebhookToken(id.into()), "s3cret-key")
        .unwrap();
    let core = Core::start(Paths::for_tests(tmp.path())).await.unwrap();
    let test = |url: String, token: &str, saved: bool| {
        core.test_rule_webhook(id.into(), "Vendor mail".into(), url, token.into(), saved)
    };

    // The saved token, to the origin the saved rule posts to.
    let result = test(format!("{url}?v=2"), "", true).await.unwrap();
    assert!(result.ok && result.sent_token, "{result:?}");
    assert_eq!(result.status, Some(200));
    let posts = received(&seen, 1).await;
    let (head, body) = &posts[0];
    assert!(head.starts_with("POST /hooks/mail?v=2 HTTP/1.1"), "{head}");
    assert!(
        head.to_ascii_lowercase()
            .contains("authorization: bearer s3cret-key"),
        "{head}"
    );
    let sent: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(sent["event"], "rule.test");
    assert_eq!(
        sent["rule"],
        serde_json::json!({ "id": id, "name": "Vendor mail" })
    );
    // Made up down to the account: no real address leaves the device.
    assert_eq!(sent["message"]["account"], "you@example.invalid");
    assert_eq!(sent["message"]["subject"], "Slim Email webhook test");

    // Another origin never gets the saved token, even when asked to use it.
    let other = format!("http://127.0.0.1:{other_port}/in");
    let result = test(other.clone(), "", true).await.unwrap();
    assert!(result.ok && !result.sent_token, "{result:?}");
    let posts = received(&other_seen, 1).await;
    assert!(
        !posts[0].0.to_ascii_lowercase().contains("authorization:"),
        "{}",
        posts[0].0
    );

    // A token typed in the form goes where the form points.
    let result = test(other, "typed-key", false).await.unwrap();
    assert!(result.sent_token, "{result:?}");
    let posts = received(&other_seen, 2).await;
    assert!(
        posts[1]
            .0
            .to_ascii_lowercase()
            .contains("authorization: bearer typed-key"),
        "{}",
        posts[1].0
    );

    // Nothing listening: reported, not an error.
    let result = test(format!("http://127.0.0.1:{}/in", dead_port()), "", false)
        .await
        .unwrap();
    assert!(!result.ok && result.status.is_none(), "{result:?}");
    assert_eq!(result.failure.as_deref(), Some("connect"));

    // What could never be saved is refused before anything is sent.
    assert!(test(url.clone(), "two words", false).await.is_err());
    assert!(
        test("http://hooks.example.com/in".into(), "", false)
            .await
            .is_err()
    );
    assert_eq!(seen.lock().unwrap().len(), 1);
}

/// New mail whose body is still downloading is not waited for: its thread
/// skips the pass (left unautomated, body requested) while mail without a
/// full-email rule is automated right away.
#[tokio::test(flavor = "multi_thread")]
async fn a_full_email_check_does_not_hold_up_the_pass() {
    if !support::in_test_process(a_full_email_check_does_not_hold_up_the_pass, false) {
        return;
    }
    let (port, _seen) = fake_decisions(0.9).await;
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths::for_tests(tmp.path());
    paths.ensure().unwrap();
    let db = Db::open(&paths.db_file()).unwrap();

    let mut reader = rule(
        "reader",
        "It asks to pay by a date",
        Some(vendor_condition()),
        "[R] ",
    );
    reader.read_body = true;
    let friends = RuleCondition::Sender {
        op: TextOp::EndsWith,
        value: "@pals.test".into(),
    };
    let preview = rule("preview", "It is an invitation", Some(friends), "[P] ");
    let settings = Settings {
        decision_provider: "custom".into(),
        decision_base_url: format!("http://127.0.0.1:{port}/api/alpha/decisions"),
        decision_model: "typesafe/jev-1.14".into(),
        ai_automation_rules: vec![reader, preview],
        ..Default::default()
    };
    let threads = seed(&db, settings).await;
    skip_backfill(&db).await;

    let core = Core::start(Paths::for_tests(tmp.path())).await.unwrap();
    let started = std::time::Instant::now();
    core.run_automations(50).await.unwrap();
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "the pass waited for a body"
    );

    let s = state(&db, &threads).await;
    assert_eq!(s[0], (String::new(), false), "waits for its body");
    assert_eq!(s[1], ("[P] ".to_string(), true));
}

/// A full-email check whose body never downloads still runs. The seeded
/// account is offline, so the download fails, and a failed download announces
/// nothing: once the wait is over, the thread has to be checked on its preview
/// with no other mail change to start that pass.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "waits out the one-minute body wait"]
async fn a_full_email_check_falls_back_to_the_preview_on_its_own() {
    if !support::in_test_process(
        a_full_email_check_falls_back_to_the_preview_on_its_own,
        false,
    ) {
        return;
    }
    let (port, seen) = fake_decisions(0.9).await;
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths::for_tests(tmp.path());
    paths.ensure().unwrap();
    let db = Db::open(&paths.db_file()).unwrap();

    let mut reader = rule(
        "reader",
        "It asks to pay by a date",
        Some(vendor_condition()),
        "[R] ",
    );
    reader.read_body = true;
    let settings = Settings {
        decision_provider: "custom".into(),
        decision_base_url: format!("http://127.0.0.1:{port}/api/alpha/decisions"),
        decision_model: "typesafe/jev-1.14".into(),
        ai_automation_rules: vec![reader],
        ..Default::default()
    };
    let threads = seed(&db, settings).await;
    skip_backfill(&db).await;

    let core = Core::start(Paths::for_tests(tmp.path())).await.unwrap();
    core.run_automations(50).await.unwrap();
    assert_eq!(
        state(&db, &threads).await[0],
        (String::new(), false),
        "waits for its body"
    );
    assert!(seen.lock().unwrap().is_empty(), "no check before the wait");

    tokio::time::sleep(std::time::Duration::from_secs(70)).await;
    assert_eq!(
        state(&db, &threads).await[0],
        ("[R] ".to_string(), true),
        "checked on its preview once the wait is over"
    );
    assert_eq!(seen.lock().unwrap().len(), 1);
}
