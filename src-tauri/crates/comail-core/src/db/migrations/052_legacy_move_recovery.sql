-- An unreadable action has no safe source or destination. Revisit the
-- affected account's folders and leave the saved payload available for review.
UPDATE folders SET backfill_cursor=NULL, backfill_done=0
WHERE account_id IN (
    SELECT account_id FROM pending_actions WHERE state IN ('pending','inflight')
      AND kind IN ('move','trash','archive','unarchive','spam','not_spam') AND NOT json_valid(payload)
);
UPDATE pending_actions SET state='failed', finished_at=CAST(strftime('%s','now') AS INTEGER)*1000,
    last_error='Unreadable saved move'
WHERE state IN ('pending','inflight') AND kind IN ('move','trash','archive','unarchive','spam','not_spam')
  AND NOT json_valid(payload);

-- Older versions did not journal the command boundary. Never repeat a COPY
-- that might already have succeeded before this database was upgraded.
UPDATE pending_actions
SET payload=json_set(payload,'$.movePhase','legacy')
WHERE kind IN ('move','trash','archive','unarchive','spam','not_spam')
  AND CASE WHEN json_valid(payload) THEN
      state='inflight' OR (state='pending' AND (attempts>0 OR json_extract(payload,'$.deferrals')>0))
  ELSE 0 END;

-- Version 27 saved neither the source mailbox epoch nor the dispatch boundary.
-- Its startup recovery could turn an interrupted move into an untried-looking
-- pending item. A terminal failure could also leave the cached row in the target.
-- These old records get a read-only reconciliation, never another MOVE or COPY.
UPDATE pending_actions
SET payload=json_set(payload,'$.movePhase','legacy'),
    not_before=CASE WHEN state='failed' THEN NULL ELSE not_before END,
    finished_at=CASE WHEN state='failed' THEN NULL ELSE finished_at END,
    state=CASE WHEN state='failed' THEN 'pending' ELSE state END
WHERE kind IN ('move','trash','archive','unarchive','spam','not_spam')
  AND CASE WHEN json_valid(payload) THEN
      json_type(payload,'$.srcFolderId')='integer' AND json_type(payload,'$.targetFolderId')='integer'
      AND json_type(payload,'$.srcUid') IS NOT NULL AND json_type(payload,'$.srcUidValidity') IS NULL
      AND json_type(payload,'$.movePhase') IS NULL
      AND (state IN ('pending','inflight') OR (state='failed' AND EXISTS (
          SELECT 1 FROM messages m WHERE m.id=pending_actions.message_id
            AND m.account_id=pending_actions.account_id AND m.uid IS NULL
            AND m.folder_id=json_extract(pending_actions.payload,'$.targetFolderId'))))
  ELSE 0 END;

-- A previous failure may have restored a source row after the destination
-- scan had already passed the moved UID. Re-read affected folder histories.
UPDATE folders SET backfill_cursor=NULL, backfill_done=0
WHERE EXISTS (
    SELECT 1 FROM pending_actions p
    WHERE p.kind IN ('move','trash','archive','unarchive','spam','not_spam')
      AND p.state='failed' AND p.account_id=folders.account_id
      AND CASE WHEN json_valid(p.payload) THEN
          folders.id IN (json_extract(p.payload,'$.srcFolderId'),json_extract(p.payload,'$.targetFolderId'))
      ELSE 0 END
);
