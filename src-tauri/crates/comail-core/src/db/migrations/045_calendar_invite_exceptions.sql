-- A detached invitation can arrive before its master during mailbox backfill.
CREATE TABLE calendar_invite_exceptions (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    ical_uid TEXT NOT NULL,
    original_at INTEGER NOT NULL,
    starts_at INTEGER NOT NULL,
    ends_at INTEGER,
    sequence INTEGER NOT NULL,
    cancelled INTEGER NOT NULL,
    PRIMARY KEY (account_id, ical_uid, original_at)
) WITHOUT ROWID;

-- Providers such as Microsoft do not expose the invitation's SEQUENCE on
-- calendar reads. Keep its ordering separate from the provider's edit state.
ALTER TABLE calendar_events ADD COLUMN last_invite_sequence INTEGER;
ALTER TABLE calendar_events ADD COLUMN last_invite_cancelled INTEGER NOT NULL DEFAULT 0;
UPDATE calendar_events
SET last_invite_sequence = sequence,
    last_invite_cancelled = (COALESCE(method, '') = 'CANCEL' OR COALESCE(status, '') = 'CANCELLED')
WHERE message_id IS NOT NULL;
