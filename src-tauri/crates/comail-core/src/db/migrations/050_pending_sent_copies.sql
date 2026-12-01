-- Retain the exact private MIME copy until the server's Sent mailbox has it.
CREATE TABLE pending_sent_copies (
    action_id INTEGER PRIMARY KEY REFERENCES pending_actions(id) ON DELETE CASCADE,
    mime BLOB NOT NULL
);
CREATE TRIGGER release_filed_sent_copy AFTER UPDATE OF state ON pending_actions
WHEN NEW.kind = 'file_sent' AND NEW.state = 'done'
BEGIN
    DELETE FROM pending_sent_copies WHERE action_id = NEW.id;
END;
