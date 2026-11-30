//! Save the sender's private MIME after SMTP delivery. Message-ID narrows the
//! search; only exact MIME or a tagged APPENDUID proves the server identity.
use super::*;
use crate::db::repo::folders::Folder;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AppendAttempt {
    folder: i64,
    validity: Option<i64>,
    next_uid: Option<i64>,
    accepted: bool,
    receipt_validity: Option<u32>,
    receipt_uid: Option<u32>,
}

async fn remember(ctx: &SyncCtx, id: i64, attempt: Option<AppendAttempt>) -> Result<()> {
    let json = serde_json::to_string(&attempt)?;
    ctx.db
        .write(move |conn| {
            let changed = conn.execute(
                "UPDATE pending_actions SET payload=json_set(payload,'$.sentAppend',json(?2))
                      WHERE id=?1 AND state='inflight'",
                params![id, json],
            )?;
            if changed != 1 {
                return Err(CoreError::ActionDeferred(
                    "Sent filing is no longer claimed".into(),
                ));
            }
            Ok(())
        })
        .await
}

async fn matching_uids(session: &mut Session, message_id: &str, raw: &[u8]) -> Result<Vec<u32>> {
    let mut matches = Vec::new();
    for uid in imap::uid_search_message_id(session, message_id).await? {
        let remote = imap::fetch_full(session, uid).await?.ok_or_else(|| {
            CoreError::ActionDeferred("Server omitted a candidate Sent copy".into())
        })?;
        if remote == raw {
            matches.push(uid);
        }
    }
    Ok(matches)
}

fn attach_proven_uid(
    tx: &Connection,
    sent: &Folder,
    local: Option<i64>,
    validity: i64,
    uid: u32,
) -> Result<()> {
    let Some(local) = local else { return Ok(()) };
    let current = repo::folders::get(tx, sent.id)?;
    if current.as_ref().and_then(|f| f.uidvalidity) != Some(validity) {
        return Err(CoreError::ActionDeferred(
            "Waiting for the current Sent mailbox version".into(),
        ));
    }
    // A local move, UID reset or delete can finish while the server is busy.
    let eligible: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM messages WHERE id=?1 AND account_id=?2 AND is_outgoing=1
         AND is_draft=0 AND uid IS NULL AND (folder_id IS NULL OR folder_id=?3)
         AND NOT EXISTS(SELECT 1 FROM reset_message_rows WHERE message_id=?1)
         AND NOT EXISTS(SELECT 1 FROM unverified_move_messages WHERE message_id=?1))",
        params![local, sent.account_id, sent.id],
        |r| r.get(0),
    )?;
    if !eligible {
        return Ok(());
    }
    let mut old_thread = None;
    if let Some(other) = repo::messages::by_folder_uid(tx, sent.id, uid.into())? {
        // Previous versions could import the same UID while the APPEND reply
        // was in flight. Keep independently used rows and their local state.
        let in_use: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pending_actions WHERE message_id=?1)
             OR EXISTS(SELECT 1 FROM message_labels WHERE message_id=?1)
             OR EXISTS(SELECT 1 FROM draft_attachments WHERE draft_id=?1)
             OR EXISTS(SELECT 1 FROM drafts_meta WHERE in_reply_to_message_id=?1 OR message_id=?1)
             OR EXISTS(SELECT 1 FROM calendar_events WHERE message_id=?1)
             OR EXISTS(SELECT 1 FROM notification_outbox WHERE message_id=?1)
             OR EXISTS(SELECT 1 FROM snoozes WHERE thread_id=?2)
             OR EXISTS(SELECT 1 FROM attachments WHERE message_id=?1 AND file_path IS NOT NULL)
             OR EXISTS(SELECT 1 FROM messages WHERE id=?1 AND (raw_path IS NOT NULL OR is_starred OR is_draft))
             OR EXISTS(SELECT 1 FROM private_sent_snapshots WHERE message_id=?1)",
            params![other.id,other.thread_id], |r| r.get(0))?;
        if in_use {
            return Ok(());
        }
        old_thread = other.thread_id;
        repo::messages::delete(tx, other.id)?;
    }
    tx.execute(
        "INSERT INTO private_sent_snapshots(message_id,verified) VALUES(?1,1)
         ON CONFLICT(message_id) DO UPDATE SET verified=1",
        [local],
    )?;
    repo::messages::set_uid_and_folder(tx, local, sent.id, Some(uid.into()))?;
    if let Some(thread) = old_thread {
        repo::threads::recompute(tx, thread)?;
    }
    Ok(())
}

pub(super) async fn file_sent(
    ctx: &SyncCtx,
    session: &mut Session,
    action: &repo::actions::PendingAction,
) -> Result<()> {
    let message_id = action.payload["messageId"]
        .as_str()
        .ok_or_else(|| CoreError::Other("Sent copy has no Message-ID".into()))?;
    let id = action.id;
    let account = action.account_id;
    let (sent, raw) = ctx
        .db
        .read(move |conn| {
            let sent = repo::folders::by_role(conn, account, roles::SENT)?.ok_or_else(|| {
                CoreError::Other("Waiting for discovery of the Sent mailbox".into())
            })?;
            let raw: Vec<u8> = conn.query_row(
                "SELECT mime FROM pending_sent_copies WHERE action_id=?1",
                [id],
                |r| r.get(0),
            )?;
            Ok((sent, raw))
        })
        .await?;
    let selected = imap::select(session, &sent.imap_name).await?;
    let validity = selected.uid_validity.filter(|v| *v > 0);
    let old: Option<AppendAttempt> = serde_json::from_value(action.payload["sentAppend"].clone())?;
    let mut attempt = AppendAttempt {
        folder: sent.id,
        validity,
        next_uid: selected.uid_next,
        ..Default::default()
    };
    // A receipt always belongs to one specific destination and UIDVALIDITY.
    let receipt = old
        .filter(|p| {
            p.accepted
                && p.folder == sent.id
                && p.receipt_validity
                    .map(i64::from)
                    .is_some_and(|v| Some(v) == validity)
        })
        .and_then(|p| p.receipt_uid);
    let uid = if let Some(uid) = receipt {
        Some(uid)
    } else {
        let matches = matching_uids(session, message_id, &raw).await?;
        match matches.as_slice() {
            [uid] => Some(*uid),
            [_, _, ..] => None, // Filing succeeded; an individual copy is ambiguous.
            [] if old.is_some_and(|p| p.accepted) => None, // An acknowledged server may normalize its copy.
            [] => {
                if old.is_some_and(|p| {
                    p.folder != sent.id
                        || validity.is_none()
                        || p.validity != validity
                        || p.next_uid.is_none()
                        || p.next_uid != selected.uid_next
                }) {
                    return Err(CoreError::ActionDeferred(
                        "Waiting to verify a previous Sent append".into(),
                    ));
                }
                remember(ctx, id, Some(attempt)).await?;
                let receipt = match imap::append_sent(session, &sent.imap_name, &raw).await {
                    Ok(receipt) => receipt,
                    Err(e @ CoreError::ActionRejected(_)) => {
                        remember(ctx, id, None).await?;
                        return Err(e);
                    }
                    Err(e) => return Err(e),
                };
                attempt.accepted = true;
                attempt.receipt_validity = receipt.map(|r| r.validity);
                attempt.receipt_uid = receipt.map(|r| r.uid);
                remember(ctx, id, Some(attempt)).await?;
                if let Some(receipt) = receipt.filter(|r| Some(i64::from(r.validity)) == validity) {
                    Some(receipt.uid)
                } else {
                    match matching_uids(session, message_id, &raw).await?.as_slice() {
                        [uid] => Some(*uid),
                        _ => None,
                    }
                }
            }
        }
    };
    if let (Some(uid), Some(validity)) = (uid, validity) {
        let latest = imap::select(session, &sent.imap_name).await?;
        if latest.uid_validity != Some(validity) {
            return Err(CoreError::ActionDeferred(
                "The Sent mailbox changed while verifying its copy".into(),
            ));
        }
        let message = action.message_id;
        ctx.db
            .write(move |conn| {
                let tx = conn.transaction()?;
                attach_proven_uid(&tx, &sent, message, validity, uid)?;
                repo::actions::set_state(&tx, id, "done", None)?;
                tx.commit()?;
                Ok(())
            })
            .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testutil;

    #[test]
    fn current_epoch_receipt_preserves_original_private_row_and_unrelated_mail() {
        let conn = testutil::conn();
        testutil::seed_account(&conn);
        conn.execute("INSERT INTO folders(id,account_id,imap_name,role,uidvalidity) VALUES(2,1,'Sent','sent',50)", []).unwrap();
        let sent = repo::folders::get(&conn, 2).unwrap().unwrap();
        let (_, local) = testutil::seed_message(&conn, "me@test.dev", "Private", false);
        let (_, copy) = testutil::seed_message(&conn, "me@test.dev", "Private", false);
        let (_, other) = testutil::seed_message(&conn, "me@test.dev", "Private", false);
        conn.execute("UPDATE messages SET uid=NULL,folder_id=NULL,is_outgoing=1,bcc_json='[{\"email\":\"blind@test.dev\"}]' WHERE id=?1",[local]).unwrap();
        conn.execute("INSERT INTO draft_attachments(draft_id,file_path,filename) VALUES(?1,'/test/staged','original')",[local]).unwrap();
        conn.execute("UPDATE messages SET message_id='same@test.dev'", [])
            .unwrap();
        repo::messages::set_uid_and_folder(&conn, copy, 2, Some(9)).unwrap();
        repo::messages::set_uid_and_folder(&conn, other, 2, Some(8)).unwrap();
        assert!(attach_proven_uid(&conn, &sent, Some(local), 49, 9).is_err());
        assert!(repo::messages::get_row(&conn, copy).unwrap().is_some());
        attach_proven_uid(&conn, &sent, Some(local), 50, 9).unwrap();
        let proof:(String,i64,String)=conn.query_row("SELECT m.bcc_json,p.verified,d.filename FROM messages m JOIN private_sent_snapshots p ON p.message_id=m.id JOIN draft_attachments d ON d.draft_id=m.id WHERE m.id=?1 AND m.folder_id=2 AND m.uid=9",[local],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
        assert!(proof.0.contains("blind@test.dev"));
        assert_eq!((proof.1, proof.2), (1, "original".into()));
        assert!(repo::messages::get_row(&conn, copy).unwrap().is_none());
        assert_eq!(
            repo::messages::get_row(&conn, other).unwrap().unwrap().uid,
            Some(8)
        );
    }
}
