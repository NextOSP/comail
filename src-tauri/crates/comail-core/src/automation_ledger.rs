//! Guards on the automation rules that run on new mail, webhooks included:
//!
//! - Mail in Bin/Trash or Spam/Junk is never automated ([`is_skipped_folder`]).
//!   Gmail mail deleted elsewhere comes back as a new Bin row, which must not
//!   fire a rule again.
//! - A rule acts on an email once per account ([`claim`]): the same email back
//!   in that account as a new row (synced again, or its copy in All Mail)
//!   doesn't fire it again. Each account's copy fires on its own.
//! - Mail already in the inbox when the user runs the rules by hand is never
//!   announced as new ([`settle_inbox`]).

use crate::error::Result;
use crate::models::roles;
use rusqlite::{Connection, OptionalExtension};
use std::collections::HashSet;

/// Whether automations skip mail in this folder: the Bin/Trash or Spam/Junk,
/// by its complete name whatever role is stored, or by its `trash` or `spam`
/// role. A role that discovery only guessed from the last part of a nested
/// name doesn't count (`special_use` is false when the server didn't mark the
/// folder): `Research/Spam` and `[Gmail]/Research/Spam` are labels. The Inbox
/// and All Mail are never skipped.
pub fn is_skipped_folder(
    role: Option<&str>,
    special_use: bool,
    imap_name: &str,
    delimiter: Option<&str>,
) -> bool {
    if matches!(role, Some(roles::INBOX | roles::ALL)) {
        return false;
    }
    let name = imap_name.trim().to_ascii_lowercase();
    let (gmail, rest) = match name
        .strip_prefix("[gmail]/")
        .or_else(|| name.strip_prefix("[google mail]/"))
    {
        Some(rest) => (true, rest),
        None => (false, name.as_str()),
    };
    if matches!(rest, "bin" | "trash" | "spam") || (!gmail && rest == "junk") {
        return true;
    }
    let nested = rest.contains(delimiter.filter(|d| !d.is_empty()).unwrap_or("/"));
    matches!(role, Some(roles::TRASH | roles::SPAM)) && (special_use || !nested)
}

/// The folders [`is_skipped_folder`] skips.
pub fn skipped_folder_ids(conn: &Connection) -> Result<Vec<i64>> {
    let mut stmt =
        conn.prepare_cached("SELECT id, role, role_source, imap_name, delimiter FROM folders")?;
    let folders = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, String>(2)? == "special_use",
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(folders
        .into_iter()
        .filter(|(_, role, special_use, name, delimiter)| {
            is_skipped_folder(role.as_deref(), *special_use, name, delimiter.as_deref())
        })
        .map(|(id, ..)| id)
        .collect())
}

/// Whether message row `message` still exists, outside the `skipped` folders.
/// False once it is gone (expunged) or in the Bin or Spam.
pub fn eligible(conn: &Connection, skipped: &[i64], message: i64) -> Result<bool> {
    let folder: Option<Option<i64>> = conn
        .query_row(
            "SELECT folder_id FROM messages WHERE id = ?1",
            [message],
            |r| r.get(0),
        )
        .optional()?;
    Ok(folder.is_some_and(|f| !f.is_some_and(|f| skipped.contains(&f))))
}

/// Mark the mail in the `skipped` folders that no pass has handled yet as
/// handled, so no rule ever runs on it.
pub fn settle_skipped(conn: &Connection, skipped: &[i64]) -> Result<()> {
    for folder in skipped {
        conn.execute(
            "UPDATE messages SET automations_applied = 1
             WHERE folder_id = ?1 AND automations_applied = 0",
            [folder],
        )?;
    }
    Ok(())
}

/// The mail "Run automations" treats as existing: every message of the
/// conversations in an inbox folder (see
/// [`crate::route::reroute::inbox_thread_ids`]), returned by row id. Marked
/// handled here, together with the same account's other rows of those emails
/// (same Message-ID, any folder or conversation), so the new-mail pass can't
/// announce them, not even through a copy, and not when the run fails on them.
/// Other accounts' copies are theirs and stay as they are. The run picks its
/// targets from the returned set only, so mail stored after this stays new.
pub fn settle_inbox(conn: &Connection) -> Result<HashSet<i64>> {
    let inbox = email_rows(
        conn,
        "SELECT id, account_id, message_id FROM messages WHERE thread_id IN (
             SELECT m.thread_id FROM messages m JOIN folders f ON f.id = m.folder_id
             WHERE f.role = ?1)",
        [roles::INBOX],
    )?;
    let emails: HashSet<(i64, &str)> = inbox
        .iter()
        .filter_map(|(_, account, id)| Some((*account, message_id_key(id.as_deref()?)?)))
        .collect();
    let existing: HashSet<i64> = inbox.iter().map(|(id, ..)| *id).collect();
    let pending = email_rows(
        conn,
        "SELECT id, account_id, message_id FROM messages WHERE automations_applied = 0",
        [],
    )?;
    let mut settle = conn.prepare("UPDATE messages SET automations_applied = 1 WHERE id = ?1")?;
    for (id, account, message_id) in pending {
        let copy = message_id
            .as_deref()
            .and_then(message_id_key)
            .is_some_and(|key| emails.contains(&(account, key)));
        if existing.contains(&id) || copy {
            settle.execute([id])?;
        }
    }
    Ok(existing)
}

/// (row id, account, Message-ID) of each message `sql` selects.
fn email_rows(
    conn: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<(i64, i64, Option<String>)>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt
        .query_map(params, |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The key a Message-ID is claimed under: trimmed, without its `<>`, case
/// kept (`Abc@example.com` and `abc@example.com` can be two emails). None
/// when nothing is left.
pub fn message_id_key(message_id: &str) -> Option<&str> {
    let key = message_id
        .trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .trim();
    (!key.is_empty()).then_some(key)
}

/// Record that rule `rule_id` acts on message row `message`. False when it
/// already did on another row of the same account with the same Message-ID:
/// the rule then skips its actions, webhook included. Mail without a
/// Message-ID always wins; its row's `automations_applied` flag alone runs the
/// rule once. Call it in the transaction that runs the rule's actions, so a
/// rollback releases the claim.
pub fn claim(conn: &Connection, rule_id: &str, message: i64) -> Result<bool> {
    let (account_id, message_id): (i64, Option<String>) = conn.query_row(
        "SELECT account_id, message_id FROM messages WHERE id = ?1",
        [message],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let Some(key) = message_id.as_deref().and_then(message_id_key) else {
        return Ok(true);
    };
    let added = conn.execute(
        "INSERT OR IGNORE INTO automation_rule_deliveries (account_id, rule_id, message_id_key)
         VALUES (?1, ?2, ?3)",
        rusqlite::params![account_id, rule_id, key],
    )?;
    Ok(added == 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testutil;

    #[test]
    fn bin_trash_spam_and_junk_are_skipped_by_role_or_whole_name() {
        const SERVER: bool = true;
        const GUESS: bool = false;
        let slash = Some("/");
        for (role, source, name, delimiter) in [
            (Some(roles::TRASH), SERVER, "[Gmail]/Bin", slash),
            (Some(roles::TRASH), GUESS, "Papierkorb", slash),
            (Some(roles::TRASH), GUESS, "[Gmail]/Papierkorb", slash),
            (Some(roles::SPAM), SERVER, "[Gmail]/Spam", slash),
            (Some(roles::SPAM), GUESS, "Junk E-mail", slash),
            (Some(roles::TRASH), GUESS, "Deleted Items", None),
            // The server says so, nested or not.
            (Some(roles::SPAM), SERVER, "INBOX.Junk", Some(".")),
            // Role-less: Gmail's legacy "Trash" label beside its Bin, and
            // servers without SPECIAL-USE.
            (None, GUESS, "Trash", None),
            (None, GUESS, "[Gmail]/Bin", None),
            (None, GUESS, "[Gmail]/Trash", None),
            (None, GUESS, "[Gmail]/Spam", None),
            (None, GUESS, "[Google Mail]/Bin", None),
            (None, GUESS, "Bin", None),
            (None, GUESS, "Spam", None),
            (None, GUESS, "Junk", None),
            (None, GUESS, "TRASH", None),
            // A stale role doesn't hide the name.
            (Some(roles::ARCHIVE), GUESS, "Spam", slash),
        ] {
            assert!(
                is_skipped_folder(role, source, name, delimiter),
                "{name} ({role:?}) is skipped"
            );
        }
        for (role, source, name, delimiter) in [
            (Some(roles::INBOX), SERVER, "INBOX", slash),
            (Some(roles::ALL), SERVER, "[Gmail]/All Mail", slash),
            (Some(roles::SENT), SERVER, "[Gmail]/Sent Mail", slash),
            (Some(roles::ARCHIVE), GUESS, "Archive", slash),
            (None, GUESS, "Receipts", None),
            // Custom labels that only end in a special name, also with the
            // role discovery guesses from that last part.
            (None, GUESS, "[Gmail]/Research/Spam", None),
            (Some(roles::SPAM), GUESS, "[Gmail]/Research/Spam", slash),
            (None, GUESS, "[Google Mail]/Old/Bin", None),
            (Some(roles::TRASH), GUESS, "[Google Mail]/Old/Bin", slash),
            (None, GUESS, "Research/Spam", None),
            (Some(roles::SPAM), GUESS, "Research/Spam", slash),
            (Some(roles::SPAM), GUESS, "Research/Spam", None),
            (Some(roles::SPAM), GUESS, "Projects.Junk", Some(".")),
            (None, GUESS, "Projects/Junk", None),
            (Some(roles::TRASH), GUESS, "Old/Trash", slash),
            (None, GUESS, "Spam reports", None),
        ] {
            assert!(
                !is_skipped_folder(role, source, name, delimiter),
                "{name} ({role:?}) runs"
            );
        }
    }

    #[test]
    fn stored_skipped_folders_are_found_and_settled() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        c.execute_batch(
            "INSERT INTO folders (id, account_id, imap_name, delimiter, role, role_source) VALUES
               (2, 1, '[Gmail]/Bin', '/', 'trash', 'special_use'),
               (3, 1, 'Trash', '/', NULL, 'legacy'),
               (4, 1, '[Gmail]/Spam', NULL, NULL, 'legacy'),
               (5, 1, 'Research/Spam', '/', 'spam', 'name'),
               (6, 1, '[Gmail]/All Mail', '/', 'all', 'special_use'),
               (7, 1, '[Gmail]/Research/Spam', '/', 'spam', 'gmail_name');
             INSERT INTO messages (id, account_id, folder_id, subject, date) VALUES
               (1, 1, 1, 'inbox', 0), (2, 1, 2, 'bin', 0), (3, 1, 3, 'trash', 0),
               (4, 1, 4, 'spam', 0), (5, 1, 5, 'label', 0), (6, 1, 6, 'all', 0);",
        )
        .unwrap();
        let skipped = skipped_folder_ids(&c).unwrap();
        assert_eq!(skipped, vec![2, 3, 4]);
        assert!(eligible(&c, &skipped, 1).unwrap());
        assert!(!eligible(&c, &skipped, 2).unwrap(), "in the Bin");
        assert!(eligible(&c, &skipped, 5).unwrap());
        assert!(!eligible(&c, &skipped, 99).unwrap(), "gone");
        settle_skipped(&c, &skipped).unwrap();
        let applied: Vec<(i64, bool)> = c
            .prepare("SELECT id, automations_applied FROM messages ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            applied,
            vec![
                (1, false),
                (2, true),
                (3, true),
                (4, true),
                (5, false),
                (6, false)
            ]
        );
    }

    #[test]
    fn message_id_keys_drop_brackets_and_keep_case() {
        assert_eq!(
            message_id_key(" <Abc@Example.com> "),
            Some("Abc@Example.com")
        );
        assert_eq!(message_id_key("abc@example.com"), Some("abc@example.com"));
        assert_eq!(message_id_key("< x@y >"), Some("x@y"));
        assert_eq!(message_id_key("<>"), None);
        assert_eq!(message_id_key("  "), None);
    }

    #[test]
    fn a_rule_claims_an_email_once_per_account() {
        let c = testutil::conn();
        testutil::seed_account(&c);
        c.execute_batch(
            "INSERT INTO accounts (id, email, provider, auth_kind, username,
                 imap_host, imap_port, smtp_host, smtp_port, created_at)
               VALUES (2,'work@test.dev','imap','password','work','h',993,'h',587,0);
             INSERT INTO messages (id, account_id, message_id, subject, date) VALUES
               (1, 1, '<Alert-1@service.test>', 'a', 0),
               (2, 1, 'Alert-1@service.test', 'a', 0),
               (3, 2, 'Alert-1@service.test', 'a', 0),
               (4, 1, 'alert-1@service.test', 'a', 0),
               (5, 1, NULL, 'a', 0),
               (6, 1, '', 'a', 0);",
        )
        .unwrap();
        let claim = |rule: &str, message: i64| claim(&c, rule, message).unwrap();
        assert!(claim("hook", 1));
        // The same email in a new row of the same account.
        assert!(!claim("hook", 2));
        assert!(!claim("hook", 1));
        // Another rule, another account, another id (by case alone).
        assert!(claim("other", 2));
        assert!(claim("hook", 3));
        assert!(claim("hook", 4));
        // No Message-ID: nothing to claim, nothing recorded.
        assert!(claim("hook", 5));
        assert!(claim("hook", 5));
        assert!(claim("hook", 6));
        let rows: i64 = c
            .query_row("SELECT count(*) FROM automation_rule_deliveries", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(rows, 4);
    }
}
