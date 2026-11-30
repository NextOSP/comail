-- Older versions did not journal the command boundary. Never repeat a COPY
-- that might already have succeeded before this database was upgraded.
UPDATE pending_actions
SET payload=json_set(payload,'$.movePhase','legacy')
WHERE json_valid(payload) AND kind IN ('move','trash','archive','unarchive','spam','not_spam')
  AND (state='inflight' OR (state='pending' AND (attempts>0 OR json_extract(payload,'$.deferrals')>0)));

-- A previous failure may have restored a source row after the destination
-- scan had already passed the moved UID. Re-read affected folder histories.
UPDATE folders SET backfill_cursor=NULL, backfill_done=0
WHERE EXISTS (
    SELECT 1 FROM pending_actions p
    WHERE json_valid(p.payload) AND p.kind IN ('move','trash','archive','unarchive','spam','not_spam')
      AND p.state='failed' AND p.account_id=folders.account_id
      AND folders.id IN (json_extract(p.payload,'$.srcFolderId'),json_extract(p.payload,'$.targetFolderId'))
);
