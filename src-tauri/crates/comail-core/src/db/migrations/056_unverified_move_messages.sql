-- A disconnected move can lose the only proof of where its original went.
-- Keep its cache and drafts readable while sync imports real copies normally.
CREATE TABLE unverified_move_messages (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE
);

-- Protect all producers, including legacy queued work and background rules.
CREATE TRIGGER prevent_unverified_move_mutation BEFORE INSERT ON pending_actions
WHEN NEW.kind NOT IN ('send','file_sent') AND (
    EXISTS(SELECT 1 FROM unverified_move_messages WHERE message_id=NEW.message_id) OR
    EXISTS(SELECT 1 FROM reset_message_rows WHERE message_id=NEW.message_id AND retired=1)
)
BEGIN
    SELECT RAISE(ABORT, 'This saved message has no verified server location');
END;
