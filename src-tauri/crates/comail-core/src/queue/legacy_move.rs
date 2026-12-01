//! Version 27 stored a folder and UID but did not record which generation of
//! that mailbox issued the UID. Even an existing UID can now be someone else's.
use super::*;

pub(super) async fn mark_for_recovery(ctx: &SyncCtx, action_id: i64) -> Result<()> {
    ctx.db
        .write(move |conn| {
            let claimed = conn.execute(
                "UPDATE pending_actions SET payload=json_set(payload,'$.movePhase','legacy')
             WHERE id=?1 AND state='inflight'
             AND CASE WHEN json_valid(payload) THEN json_type(payload,'$.srcUidValidity') IS NULL
                AND json_type(payload,'$.movePhase') IS NULL ELSE 0 END",
                [action_id],
            )?;
            if claimed == 0 {
                return Err(CoreError::ActionDeferred(
                    "Move is no longer claimed for legacy recovery".into(),
                ));
            }
            Ok(())
        })
        .await
}

/// A matching Message-ID and envelope can describe two independent deliveries.
/// Only a provider object identity can identify this cached row across epochs.
pub(super) async fn reconcile(
    ctx: &SyncCtx,
    remote: &mut impl MoveRemote,
    action: &repo::actions::PendingAction,
    identity: &MoveIdentity,
) -> Result<(Option<u32>, Option<i64>)> {
    let Some(key) = identity.key.as_ref().filter(|key| key.is_stable()) else {
        return Err(unverified_move_location(ctx, action).await?);
    };
    let source_epoch = remote.select_source(&identity.source.imap_name).await?;
    let source = remote.search_key(key).await?;
    let target_epoch = remote.select_source(&identity.target.imap_name).await?;
    let target = remote.search_key(key).await?;
    // An older transfer could have copied the item without removing its source.
    // Keep a confirmed original in that case; no remote mutation is needed.
    if let ([uid], Some(validity)) = (source.as_slice(), epoch(source_epoch))
        && *uid != 0
        && retain_original(ctx, action, identity, *uid, validity).await?
    {
        return Err(retained_move_source_error());
    }
    if let ([], [uid], Some(validity)) = (source.as_slice(), target.as_slice(), epoch(target_epoch))
        && *uid != 0
    {
        return Ok((Some(*uid), Some(i64::from(validity))));
    }
    Err(unverified_move_location(ctx, action).await?)
}

fn epoch(value: Option<i64>) -> Option<u32> {
    value
        .and_then(|v| u32::try_from(v).ok())
        .filter(|v| *v != 0)
}

async fn retain_original(
    ctx: &SyncCtx,
    action: &repo::actions::PendingAction,
    identity: &MoveIdentity,
    uid: u32,
    validity: u32,
) -> Result<bool> {
    let Some(mid) = action.message_id else {
        return Ok(false);
    };
    let id = action.id;
    let source = identity.source.id;
    let target = identity.target.id;
    ctx.db.write(move |conn| {
        let tx = conn.transaction()?;
        // Sync may have claimed this UID, reset the mailbox, or adopted a
        // later move. Check and save the location in the same transaction.
        let available: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM folders WHERE id=?1 AND uidvalidity=?2)
             AND EXISTS(SELECT 1 FROM messages WHERE id=?4 AND folder_id=?5 AND uid IS NULL)
             AND NOT EXISTS(SELECT 1 FROM messages WHERE folder_id=?1 AND uid=?3 AND id<>?4)",
            rusqlite::params![source, validity, uid, mid, target], |r| r.get(0),
        )?;
        if !available {
            return Ok(false);
        }
        let claimed = tx.execute(
            "UPDATE pending_actions SET payload=json_set(payload,'$.movePhase','source_retained',
                   '$.srcUid',?2,'$.srcUidValidity',?3) WHERE id=?1 AND state='inflight' AND message_id=?4",
            rusqlite::params![id, uid, validity, mid],
        )?;
        if claimed == 0 {
            return Err(CoreError::ActionDeferred("Move is no longer claimed".into()));
        }
        rollback_failed_move(&tx, id)?;
        tx.commit()?;
        Ok(true)
    }).await
}
