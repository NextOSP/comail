-- The original UID is invalid from the first moment of a mailbox rebuild.
-- Keep read-only cache entries separate from messages eligible for writes.
CREATE VIEW unverified_remote_mutations(message_id) AS
    SELECT message_id FROM unverified_move_messages
    UNION ALL SELECT message_id FROM reset_message_rows;

DROP TRIGGER prevent_unverified_move_mutation;
CREATE TRIGGER prevent_unverified_mail_mutation BEFORE INSERT ON pending_actions
WHEN NEW.kind NOT IN ('send','file_sent') AND EXISTS (
    SELECT 1 FROM unverified_remote_mutations WHERE message_id=NEW.message_id
)
BEGIN
    SELECT RAISE(ABORT, 'This saved message has no verified server location');
END;

DROP TRIGGER clear_relinked_reset_row;
CREATE TRIGGER clear_relinked_reset_row AFTER UPDATE OF uid ON messages
WHEN NEW.uid IS NOT NULL
BEGIN
    DELETE FROM reset_message_rows WHERE message_id=NEW.id;
END;

-- A move changes folder_id before it queues a command. Without this guard it
-- could make the original reset marker disappear before the enqueue check.
CREATE TRIGGER prevent_unverified_folder_change BEFORE UPDATE OF folder_id ON messages
WHEN NEW.folder_id IS NOT OLD.folder_id AND NEW.folder_id IS NOT NULL AND NEW.uid IS NULL
    AND EXISTS (SELECT 1 FROM unverified_remote_mutations WHERE message_id=NEW.id)
BEGIN
    SELECT RAISE(ABORT, 'This saved message has no verified server location');
END;
