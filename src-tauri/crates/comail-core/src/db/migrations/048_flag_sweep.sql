ALTER TABLE folders ADD COLUMN flag_cursor INTEGER NOT NULL DEFAULT 0;

-- Check previously scanned UIDs against the server listing once, recovering
-- old skipped headers and copies without downloading the entire mailbox.
ALTER TABLE folders ADD COLUMN header_repair_after INTEGER;
UPDATE folders SET header_repair_after=0 WHERE last_seen_uid>0;
