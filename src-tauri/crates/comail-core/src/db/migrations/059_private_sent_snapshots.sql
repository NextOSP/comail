-- An SMTP acceptance proves the private copy belongs to this account. It
-- never proves that a particular remote UID contains those bytes.
CREATE TABLE private_sent_snapshots (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    verified INTEGER NOT NULL DEFAULT 0,
    awaiting_uid INTEGER NOT NULL DEFAULT 1
);
CREATE TRIGGER remember_private_sent_snapshot AFTER UPDATE OF state ON pending_actions
WHEN NEW.kind='send' AND NEW.state='done' AND NEW.message_id IS NOT NULL
BEGIN
    INSERT OR IGNORE INTO private_sent_snapshots(message_id,awaiting_uid)
    SELECT id,uid IS NULL FROM messages WHERE id=NEW.message_id AND is_outgoing=1 AND is_draft=0;
END;

-- Older releases discarded completed send history. Preserve cached outgoing
-- copies in Sent when their origin is no longer recorded, as well as drafts
-- already accepted while folder discovery was offline.
INSERT OR IGNORE INTO private_sent_snapshots(message_id,awaiting_uid)
SELECT m.id,m.uid IS NULL FROM messages m LEFT JOIN folders f ON f.id=m.folder_id
WHERE m.is_outgoing=1 AND m.is_draft=0 AND (
    EXISTS(SELECT 1 FROM pending_actions a WHERE a.message_id=m.id AND a.kind='send' AND a.state='done')
    OR EXISTS(SELECT 1 FROM draft_attachments d WHERE d.draft_id=m.id)
    OR (f.role='sent' AND (m.uid IS NULL OR m.body_state='cached'))
    OR (m.folder_id IS NULL AND m.uid IS NULL AND m.body_state='cached'
        AND NOT EXISTS(SELECT 1 FROM unverified_move_messages u WHERE u.message_id=m.id))
);

-- An optimistic move also clears the UID. Only block a snapshot that
-- never acquired a known location. Later namespace resets have their own marker.
CREATE TRIGGER locate_private_sent_snapshot AFTER UPDATE OF uid ON messages
WHEN NEW.uid IS NOT NULL
BEGIN
    UPDATE private_sent_snapshots SET awaiting_uid=0 WHERE message_id=NEW.id AND awaiting_uid=1;
END;

DROP VIEW unverified_remote_mutations;
CREATE VIEW unverified_remote_mutations(message_id) AS
    SELECT message_id FROM unverified_move_messages
    UNION ALL SELECT message_id FROM reset_message_rows
    UNION ALL SELECT s.message_id FROM private_sent_snapshots s
        WHERE s.awaiting_uid=1;
