-- New mail a server tells its owner's phones about (see announce.rs). Not shared.
-- What the host hasn't stored yet. AUTOINCREMENT: a number is never used again.
CREATE TABLE announcements (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    -- The message that is new. NULL: messages that are gone.
    message_id INTEGER,
    what TEXT NOT NULL,
    handed_out INTEGER NOT NULL DEFAULT 0,
    added_at INTEGER NOT NULL
);
-- Announced and, as far as we know, still shown on the phones. No foreign key:
-- a message that was deleted has to be noticed.
CREATE TABLE announced_messages (
    message_id INTEGER PRIMARY KEY,
    -- The inbox tab it was announced in.
    tab TEXT NOT NULL,
    announced_at INTEGER NOT NULL
);
-- When all mail of an account's inbox had last been seen. What comes after it
-- while the server is stopped or offline is still announced.
CREATE TABLE inbox_checks (
    account_id INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    checked_at INTEGER NOT NULL
);
-- Came while nobody was looking, so there may be many at once.
ALTER TABLE notification_outbox ADD COLUMN missed INTEGER NOT NULL DEFAULT 0;
