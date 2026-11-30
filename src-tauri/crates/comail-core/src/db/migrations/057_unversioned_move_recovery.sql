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
