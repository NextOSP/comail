-- Older resets cleared UIDs without recording which rows belonged to the
-- previous mailbox. Only retire these candidates after a matching server
-- copy is present in the same folder and the current listing is complete.
ALTER TABLE reset_message_rows ADD COLUMN require_matching_copy INTEGER NOT NULL DEFAULT 0;
ALTER TABLE reset_message_rows ADD COLUMN retired INTEGER NOT NULL DEFAULT 0;
INSERT OR IGNORE INTO reset_message_rows(message_id,folder_id,require_matching_copy)
SELECT m.id,m.folder_id,1 FROM messages m
WHERE m.uid IS NULL AND m.folder_id IS NOT NULL AND m.is_draft=0 AND m.is_outgoing=0
  AND (length(m.gm_msgid)>0 OR length(m.message_id)>0)
  AND NOT EXISTS (SELECT 1 FROM drafts_meta WHERE message_id=m.id)
  AND NOT EXISTS (SELECT 1 FROM pending_actions WHERE message_id=m.id AND
      (state IN ('pending','inflight','failed') OR kind IN ('move','archive','unarchive','trash','spam','not_spam','send')));

CREATE INDEX IF NOT EXISTS idx_drafts_reply_parent ON drafts_meta(in_reply_to_message_id)
WHERE in_reply_to_message_id IS NOT NULL;

DROP VIEW visible_messages;
CREATE VIEW visible_messages AS
SELECT m.* FROM messages m WHERE NOT EXISTS (
    SELECT 1 FROM pending_actions p
    WHERE p.kind='delete_permanently' AND p.state IN ('pending','inflight')
      AND p.account_id=m.account_id AND p.message_id=m.id
) AND NOT EXISTS (
    SELECT 1 FROM reset_message_rows r WHERE r.message_id=m.id AND r.retired=1
);
