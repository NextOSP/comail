-- A send time kept on a draft without scheduling it (#218): set ahead while
-- still writing, or kept when a scheduled email is reopened to edit.
ALTER TABLE drafts_meta ADD COLUMN planned_send_at INTEGER;
ALTER TABLE drafts_meta ADD COLUMN planned_done INTEGER NOT NULL DEFAULT 0;
