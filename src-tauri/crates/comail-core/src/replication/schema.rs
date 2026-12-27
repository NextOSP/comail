//! Which rows are shared, and the triggers that notice when one changes.

use crate::error::{CoreError, Result};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value};

/// A shared table. Columns not listed in `private` are shared, new ones
/// included, so a private column has to be named here.
pub struct Table {
    pub name: &'static str,
    pub key: &'static [&'static str],
    /// Columns that mean nothing on another device: file paths, positions in
    /// the mail server's lists, progress of local work.
    pub private: &'static [&'static str],
}

const fn table(
    name: &'static str,
    key: &'static [&'static str],
    private: &'static [&'static str],
) -> Table {
    Table { name, key, private }
}

/// Parents first, so a new copy fills in a useful order.
pub const TABLES: &[Table] = &[
    table("accounts", &["id"], &[]),
    table("labels", &["id"], &[]),
    table("split_rules", &["id"], &[]),
    table("snippets", &["id"], &[]),
    table(
        "folders",
        &["id"],
        &[
            "uidnext",
            "highestmodseq",
            "last_seen_uid",
            "backfill_cursor",
            "backfill_done",
            "stable_identity_cursor",
            "stable_identity_uidvalidity",
            "flag_cursor",
            "header_repair_after",
        ],
    ),
    table("caldav_config", &["account_id"], &[]),
    table("carddav_config", &["account_id"], &["last_synced_at"]),
    table(
        "calendars",
        &["id"],
        &["ctag", "sync_token", "last_synced_at"],
    ),
    table(
        "address_books",
        &["id"],
        &["ctag", "sync_token", "last_synced_at"],
    ),
    table("threads", &["id"], &[]),
    table(
        "messages",
        &["id"],
        &[
            "raw_path",
            "body_state",
            "embedding_state",
            "mime_plan_json",
            "automations_applied",
        ],
    ),
    table("message_bodies", &["message_id"], &[]),
    table("attachments", &["id"], &["file_path"]),
    table(
        "drafts_meta",
        &["message_id"],
        &["remote_uid", "reply_refs"],
    ),
    table("draft_attachments", &["id"], &["file_path"]),
    table("pending_actions", &["id"], &["left_as"]),
    table("message_labels", &["message_id", "label_id"], &[]),
    table("snoozes", &["thread_id"], &[]),
    table("follow_ups", &["message_id"], &[]),
    table("message_opens", &["message_id"], &[]),
    table("open_addresses", &["base"], &[]),
    table("reset_message_rows", &["message_id"], &[]),
    table("unverified_move_messages", &["message_id"], &[]),
    table("private_sent_snapshots", &["message_id"], &[]),
    table("contacts", &["id"], &[]),
    table("contact_accounts", &["contact_id", "account_id"], &[]),
    table("contact_cards", &["id"], &[]),
    table("contact_card_emails", &["card_id", "email"], &[]),
    table(
        "calendar_events",
        &["id"],
        &["notified_at", "push_asked", "push_safe", "push_tries"],
    ),
    table(
        "calendar_invite_exceptions",
        &["account_id", "ical_uid", "original_at"],
        &[],
    ),
    table("unsubscribes", &["account_id", "sender"], &[]),
    table("search_events", &["id"], &[]),
    table("stuck_changes", &["id"], &[]),
];

/// Settings that belong to a device: how its window looks and what runs on it.
pub const DEVICE_SETTINGS: &[&str] = &[
    "zoomPercent",
    "inboxUi",
    "composeInWindow",
    "dockBadgeEnabled",
    "dockBadgeSource",
    "trayBadgeEnabled",
    "embeddingBackend",
    "embeddingModel",
    "mcpEnabled",
    "mcpPort",
    "mcpAllowDrafts",
    "mcpAllowSend",
    "mcpAllowActions",
    "mcpAllowPermanentDelete",
    "mcpAllowSettings",
    "mcpAllowCalendar",
    "mcpInstructions",
];

/// What `conn` holds of [`DEVICE_SETTINGS`].
pub fn device_settings(conn: &Connection) -> Result<Map<String, Value>> {
    let mut all = stored_settings(conn)?;
    all.retain(|name, _| DEVICE_SETTINGS.contains(&name.as_str()));
    Ok(all)
}

/// Give a copy the settings this device had before. What was chosen here since
/// wins: only what is missing or still at its default is filled in, and what AI
/// clients may do only where nothing is stored, so that nothing is allowed again.
pub fn keep_device_settings(conn: &Connection, before: &Map<String, Value>) -> Result<()> {
    let now = stored_settings(conn)?;
    let defaults = serde_json::to_value(crate::models::Settings::default())?;
    conn.execute(
        "INSERT INTO app_settings (key, value) VALUES ('settings', '{}') ON CONFLICT DO NOTHING",
        [],
    )?;
    for name in DEVICE_SETTINGS {
        let Some(value) = before.get(*name) else {
            continue;
        };
        let free = match now.get(*name) {
            None => true,
            Some(here) => !name.starts_with("mcp") && defaults.get(*name) == Some(here),
        };
        if free {
            conn.execute(
                "UPDATE app_settings SET value = json_set(value, ?1, json(?2)) WHERE key = 'settings'",
                params![format!("$.\"{name}\""), value.to_string()],
            )?;
        }
    }
    Ok(())
}

fn stored_settings(conn: &Connection) -> Result<Map<String, Value>> {
    let text: Option<String> = conn
        .query_row(
            "SELECT value FROM app_settings WHERE key = 'settings'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(match text {
        Some(text) => serde_json::from_str(&text)?,
        None => Map::new(),
    })
}

/// Secrets inside the settings. A copy may change them but never gets them.
pub const SECRET_SETTINGS: &[&str] = &["googleClientSecret", "msClientSecret"];

pub fn find(name: &str) -> Option<&'static Table> {
    TABLES.iter().find(|t| t.name == name)
}

impl Table {
    /// Every column, in table order.
    pub fn columns(&self, conn: &Connection) -> Result<Vec<String>> {
        let mut stmt = conn.prepare_cached("SELECT name FROM pragma_table_info(?1)")?;
        let names = stmt
            .query_map([self.name], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(names)
    }

    pub fn shared_columns(&self, conn: &Connection) -> Result<Vec<String>> {
        let mut columns = self.columns(conn)?;
        columns.retain(|c| !self.private.contains(&c.as_str()));
        Ok(columns)
    }

    /// The key as SQL text, with columns taken from `row` ("NEW", "OLD", "t").
    pub fn key_sql(&self, row: &str) -> String {
        format!("json_array({})", list(self.key, |c| format!("{row}.{c}")))
    }

    pub fn key_match(&self) -> String {
        self.key
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{c} = json_extract(?1, '$[{i}]')"))
            .collect::<Vec<_>>()
            .join(" AND ")
    }
}

pub fn list<T: AsRef<str>>(items: &[T], f: impl Fn(&str) -> String) -> String {
    items
        .iter()
        .map(|i| f(i.as_ref()))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn json_object(columns: &[String], row: &str) -> String {
    // Several calls merged, since one takes a limited number of arguments.
    let parts: Vec<String> = columns
        .chunks(40)
        .map(|chunk| {
            format!(
                "json_object({})",
                list(chunk, |c| format!("'{c}', {row}.{c}"))
            )
        })
        .collect();
    match parts.as_slice() {
        [one] => one.clone(),
        parts => format!(
            "(SELECT json_group_object(key, CASE type WHEN 'true' THEN json('true')
                WHEN 'false' THEN json('false') ELSE atom END)
              FROM (SELECT key, type, atom FROM json_each({})))",
            parts.join(") UNION ALL SELECT key, type, atom FROM json_each(")
        ),
    }
}

/// `(name, value now, value before)` of each shared setting that differs.
/// `->` keeps the JSON form, so the text "1" and the number 1 stay apart.
fn changed_settings(old: Option<&str>, hidden: &[&str]) -> String {
    let hidden = list(hidden, |c| format!("'{c}'"));
    let before = old.map_or("NULL".into(), |old| format!("({old} -> n.fullkey)"));
    format!(
        "SELECT n.key AS name, (NEW.value -> n.fullkey) AS now, {before} AS before
         FROM json_each(NEW.value) n
         WHERE n.key NOT IN ({hidden}) AND now IS NOT before"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Server,
    Replica,
}

pub fn role(conn: &Connection) -> Result<Option<Role>> {
    let role: Option<String> = conn
        .query_row("SELECT role FROM sync_state", [], |r| r.get(0))
        .optional()?;
    Ok(role.map(|r| match r.as_str() {
        "server" => Role::Server,
        _ => Role::Replica,
    }))
}

pub(super) fn drop_triggers(conn: &Connection) -> Result<()> {
    let names: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'trigger' AND name LIKE 'sync!_%' ESCAPE '!'")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for name in names {
        conn.execute_batch(&format!("DROP TRIGGER \"{name}\""))?;
    }
    Ok(())
}

/// Give the next number to a row, and note that the current op had an effect.
fn bump(table: &str, key: &str, deleted: bool) -> String {
    // Delete and insert instead of an upsert: inside a trigger the outer
    // statement decides what a conflict does.
    format!(
        "UPDATE sync_state SET seq = seq + 1;
         DELETE FROM sync_changes WHERE tbl = '{table}' AND k = {key};
         INSERT INTO sync_changes (tbl, k, seq, deleted)
             SELECT '{table}', {key}, seq, {deleted} FROM sync_state;
         UPDATE sync_ops SET touched = 1
             WHERE id = (SELECT op FROM sync_state) AND touched = 0;",
        deleted = deleted as i64,
    )
}

/// Make this database the server's. Safe to repeat; a database that already
/// holds mail gets a number for every row, newest mail first.
pub fn install_server(tx: &rusqlite::Transaction<'_>, restored: bool) -> Result<()> {
    if role(tx)? == Some(Role::Replica) {
        return Err(CoreError::Other(
            "this database is a copy of a server's and can't be a server".into(),
        ));
    }
    let new = tx.execute(
        "INSERT INTO sync_state (id, role) VALUES (1, 'server') ON CONFLICT DO NOTHING",
        [],
    )? == 1;
    tx.execute(
        "UPDATE sync_state SET op = NULL,
             epoch = CASE WHEN ?1 OR epoch IS NULL THEN lower(hex(randomblob(16))) ELSE epoch END",
        [restored],
    )?;
    drop_triggers(tx)?;
    for t in TABLES {
        let name = t.name;
        let shared = t.shared_columns(tx)?;
        let (new_key, old_key) = (t.key_sql("NEW"), t.key_sql("OLD"));
        // The copies never see how a message was filed in Sent.
        let when = |row: &str| match name {
            "pending_actions" => format!("WHEN {row}.kind <> 'file_sent'"),
            _ => String::new(),
        };
        let changed = shared
            .iter()
            .map(|c| match (name, c.as_str()) {
                // An account goes from idle to syncing and back every minute.
                ("accounts", "sync_state") => {
                    "(OLD.sync_state = 'needs_reauth') <> (NEW.sync_state = 'needs_reauth')".into()
                }
                _ => format!("OLD.{c} IS NOT NEW.{c}"),
            })
            .collect::<Vec<_>>()
            .join(" OR ");
        let log = |key: &str| {
            format!(
                "INSERT INTO sync_touched (op, tbl, k, inserted)
                 SELECT op, '{name}', {key}, 1 FROM sync_state WHERE op IS NOT NULL;"
            )
        };
        // Changing a draft's parts changes the draft: its digest is sent with it.
        let part_of = match name {
            "message_bodies" => Some("message_id"),
            "draft_attachments" => Some("draft_id"),
            _ => None,
        };
        let with_draft = |row: &str| {
            match part_of {
            Some(column) => format!(
                "UPDATE sync_state SET seq = seq + 1
                     WHERE EXISTS (SELECT 1 FROM messages WHERE id = {row}.{column} AND is_draft = 1);
                 UPDATE sync_changes SET seq = (SELECT seq FROM sync_state)
                     WHERE tbl = 'messages' AND k = json_array({row}.{column})
                       AND EXISTS (SELECT 1 FROM messages WHERE id = {row}.{column} AND is_draft = 1);"
            ),
            None => String::new(),
        }
        };
        let columns = list(&shared, |c| c.to_owned());
        tx.execute_batch(&format!(
            "CREATE TRIGGER sync_{name}_new AFTER INSERT ON {name} {when_new} BEGIN
                 {bump_new} {log} {draft_new}
             END;
             CREATE TRIGGER sync_{name}_changed AFTER UPDATE OF {columns} ON {name}
             WHEN {changed} BEGIN {bump_new} {draft_new} END;
             CREATE TRIGGER sync_{name}_gone AFTER DELETE ON {name} {when_old} BEGIN
                 {bump_old} {draft_old}
             END;",
            when_new = when("NEW"),
            when_old = when("OLD"),
            bump_new = bump(name, &new_key, false),
            bump_old = bump(name, &old_key, true),
            log = log(&new_key),
            draft_new = with_draft("NEW"),
            draft_old = with_draft("OLD"),
        ))?;
        if new {
            let order = match name {
                "threads" => "t.last_message_at DESC",
                "messages" => "t.date DESC",
                "message_bodies" => "(SELECT date FROM messages m WHERE m.id = t.message_id) DESC",
                _ => &list(t.key, |c| format!("t.{c}")),
            };
            tx.execute_batch(&format!(
                "INSERT INTO sync_changes (tbl, k, seq, deleted)
                     SELECT '{name}', {key}, (SELECT seq FROM sync_state)
                         + row_number() OVER (ORDER BY {order}), 0 FROM {name} t {filter};
                 UPDATE sync_state SET seq = COALESCE((SELECT MAX(seq) FROM sync_changes), 0);",
                key = t.key_sql("t"),
                filter = match name {
                    "pending_actions" => "WHERE t.kind <> 'file_sent'",
                    _ => "",
                },
            ))?;
        }
    }
    // Settings are one row here and one entry per setting to the copies. The
    // first save writes every default, which is nobody's change and gets no
    // time: a device's older, real change must still win over it.
    let settings = |old: Option<&str>| {
        let changed = changed_settings(old, &[DEVICE_SETTINGS, SECRET_SETTINGS].concat());
        format!(
            "DELETE FROM sync_changes WHERE tbl = 'settings'
                 AND k IN (SELECT json_array(name) FROM ({changed}));
             INSERT INTO sync_changes (tbl, k, seq, deleted)
                 SELECT 'settings', json_array(name),
                        (SELECT seq FROM sync_state) + row_number() OVER (), 0 FROM ({changed});
             UPDATE sync_state SET seq = MAX(seq, COALESCE((SELECT MAX(seq) FROM sync_changes), 0));
             DELETE FROM sync_setting_times
                 WHERE name IN (SELECT name FROM ({changed}) WHERE before IS NOT NULL);
             INSERT INTO sync_setting_times (name, at)
                 SELECT name, CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER)
                 FROM ({changed}) WHERE before IS NOT NULL;
             UPDATE sync_ops SET touched = 1 WHERE id = (SELECT op FROM sync_state);"
        )
    };
    tx.execute_batch(&format!(
        "CREATE TRIGGER sync_settings_new AFTER INSERT ON app_settings WHEN NEW.key = 'settings'
         BEGIN {} END;
         CREATE TRIGGER sync_settings_changed AFTER UPDATE OF value ON app_settings
         WHEN NEW.key = 'settings' BEGIN {} END;",
        settings(None),
        settings(Some("OLD.value")),
    ))?;
    if new {
        // Runs the trigger above once for what is there.
        tx.execute_batch(
            "CREATE TEMP TABLE sync_settings_copy AS
                 SELECT value FROM app_settings WHERE key = 'settings';
             DELETE FROM app_settings WHERE key = 'settings';
             INSERT INTO app_settings (key, value) SELECT 'settings', value FROM sync_settings_copy;
             DROP TABLE sync_settings_copy;
             DELETE FROM sync_setting_times;",
        )?;
    }
    Ok(())
}

/// Make an empty database a copy of a server's.
pub fn install_replica(tx: &rusqlite::Transaction<'_>) -> Result<()> {
    match role(tx)? {
        Some(Role::Replica) => {}
        Some(Role::Server) => {
            return Err(CoreError::Other(
                "this database is a server's and can't be a copy".into(),
            ));
        }
        None => {
            let mail: bool =
                tx.query_row("SELECT EXISTS (SELECT 1 FROM accounts)", [], |r| r.get(0))?;
            if mail {
                return Err(CoreError::Other(
                    "this database holds its own mail and can't become a copy".into(),
                ));
            }
            tx.execute(
                "INSERT INTO sync_state (id, role, replica)
                 VALUES (1, 'replica', lower(hex(randomblob(16))))",
                [],
            )?;
            // Pulled rows are the server's finished state; running its other
            // triggers again would add to it.
            tx.execute_batch(
                "INSERT INTO sync_set_aside (name, sql)
                     SELECT name, sql FROM sqlite_schema WHERE type = 'trigger';",
            )?;
            let names: Vec<String> = tx
                .prepare("SELECT name FROM sync_set_aside")?
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            for name in names {
                tx.execute_batch(&format!("DROP TRIGGER \"{name}\""))?;
            }
        }
    }
    tx.execute("UPDATE sync_state SET op = NULL", [])?;
    drop_triggers(tx)?;
    let in_op = "(SELECT op FROM sync_state) IS NOT NULL";
    let touch = |name: &str, key: &str, inserted: bool| {
        format!(
            "INSERT INTO sync_touched (op, tbl, k, inserted)
                 SELECT op, '{name}', {key}, {} FROM sync_state;
             UPDATE sync_outbox SET touched = 1
                 WHERE id = (SELECT op FROM sync_state) AND touched = 0;",
            inserted as i64
        )
    };
    for t in TABLES {
        let name = t.name;
        let (new_key, old_key) = (t.key_sql("NEW"), t.key_sql("OLD"));
        let keep = format!(
            "INSERT INTO sync_shadow (tbl, k, row) SELECT '{name}', {old_key}, {row}
                 WHERE NOT EXISTS (SELECT 1 FROM sync_shadow WHERE tbl = '{name}' AND k = {old_key});",
            row = json_object(&t.columns(tx)?, "OLD"),
        );
        tx.execute_batch(&format!(
            "CREATE TRIGGER sync_{name}_new AFTER INSERT ON {name} WHEN {in_op} BEGIN
                 INSERT INTO sync_shadow (tbl, k, row) SELECT '{name}', {new_key}, NULL
                     WHERE NOT EXISTS (SELECT 1 FROM sync_shadow WHERE tbl = '{name}' AND k = {new_key});
                 {touch_new}
             END;
             CREATE TRIGGER sync_{name}_changed BEFORE UPDATE OF {columns} ON {name} WHEN {in_op} BEGIN
                 {keep} {touch_old}
             END;
             CREATE TRIGGER sync_{name}_gone BEFORE DELETE ON {name} WHEN {in_op} BEGIN
                 {keep} {touch_old}
             END;",
            touch_new = touch(name, &new_key, true),
            touch_old = touch(name, &old_key, false),
            columns = list(&t.shared_columns(tx)?, |c| c.to_owned()),
        ))?;
    }
    let settings = |old: Option<&str>| {
        let changed = changed_settings(old, DEVICE_SETTINGS);
        format!(
            "INSERT INTO sync_shadow (tbl, k, row)
                 SELECT 'settings', json_array(name),
                        CASE WHEN before IS NULL THEN NULL ELSE json_object('value', json(before)) END
                 FROM ({changed})
                 WHERE NOT EXISTS (SELECT 1 FROM sync_shadow s
                                   WHERE s.tbl = 'settings' AND s.k = json_array(name));
             INSERT INTO sync_touched (op, tbl, k, inserted)
                 SELECT (SELECT op FROM sync_state), 'settings', json_array(name), 0 FROM ({changed});
             UPDATE sync_outbox SET touched = 1 WHERE id = (SELECT op FROM sync_state);"
        )
    };
    tx.execute_batch(&format!(
        "CREATE TRIGGER sync_settings_new AFTER INSERT ON app_settings
         WHEN NEW.key = 'settings' AND {in_op} BEGIN {} END;
         CREATE TRIGGER sync_settings_changed AFTER UPDATE OF value ON app_settings
         WHEN NEW.key = 'settings' AND {in_op} BEGIN {} END;",
        settings(None),
        settings(Some("OLD.value")),
    ))?;
    Ok(())
}

/// Remove everything that makes a database a copy. See [`super::copy::detach`].
pub(super) fn uninstall_replica(tx: &rusqlite::Transaction<'_>) -> Result<()> {
    drop_triggers(tx)?;
    let aside: Vec<String> = tx
        .prepare("SELECT sql FROM sync_set_aside")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for sql in aside {
        tx.execute_batch(&sql)?;
    }
    for table in [
        "sync_state",
        "sync_outbox",
        "sync_touched",
        "sync_shadow",
        "sync_ids",
        "sync_drafts",
        "sync_seen",
        "sync_set_aside",
    ] {
        tx.execute(&format!("DELETE FROM {table}"), [])?;
    }
    tx.execute(
        "DELETE FROM app_settings WHERE key IN ('sync_blob_dir', 'server_connection')",
        [],
    )?;
    Ok(())
}

/// The id for a row made on a copy: below 0, so it can't meet a server's.
/// `None` on every other database, where SQLite picks the id.
pub fn local_id(conn: &Connection) -> Result<Option<i64>> {
    // Upgrades of old databases add events and threads before this table is
    // there.
    if !conn.table_exists(None, "sync_state")? {
        return Ok(None);
    }
    let mut stmt = conn.prepare_cached(
        "UPDATE sync_state SET next_local = next_local - 1 WHERE role = 'replica'
         RETURNING next_local",
    )?;
    Ok(stmt.query_row([], |r| r.get(0)).optional()?)
}
