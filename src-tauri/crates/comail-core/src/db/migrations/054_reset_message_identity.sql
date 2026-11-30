-- A UID-less row can also be a local draft, a sent message or a pending move.
-- Track only cache rows whose server mapping a mailbox reset actually invalidated.
CREATE TABLE reset_message_rows (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    folder_id INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE
);
CREATE INDEX idx_reset_message_folder ON reset_message_rows(folder_id);

CREATE TRIGGER clear_relinked_reset_row AFTER UPDATE OF uid, folder_id ON messages
WHEN NEW.uid IS NOT NULL OR NEW.folder_id IS NOT OLD.folder_id
BEGIN
    DELETE FROM reset_message_rows WHERE message_id=NEW.id;
END;
