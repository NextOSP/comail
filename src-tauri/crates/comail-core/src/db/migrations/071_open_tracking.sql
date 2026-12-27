-- Open tracking (see open_tracking.rs). Off until the owner turns it on.
-- NULL: the draft follows the setting.
ALTER TABLE drafts_meta ADD COLUMN track_opens INTEGER;
-- The name of a message's image. Only the one who sends has these.
CREATE TABLE open_tokens (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    token TEXT NOT NULL UNIQUE
);
-- A row means the message carries an image. Shared. Never who, where or with
-- what: only when and how often.
CREATE TABLE message_opens (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    first_at INTEGER,
    last_at INTEGER,
    count INTEGER NOT NULL DEFAULT 0
);
-- Every address images were ever served from, so that our own copies of mail
-- never load one. At most one is in use. Shared.
CREATE TABLE open_addresses (
    base TEXT PRIMARY KEY,
    current INTEGER NOT NULL
) WITHOUT ROWID;
-- A copy older than its server skipped these tables, so it pulls everything
-- once more (as replication::copy::reset).
DELETE FROM sync_seen WHERE EXISTS (SELECT 1 FROM sync_state WHERE role = 'replica');
UPDATE sync_outbox SET state = 'queued', seq = NULL WHERE state IN ('answered', 'kept');
UPDATE sync_state SET epoch = NULL, seq = 0, full_pull = 1 WHERE role = 'replica';
