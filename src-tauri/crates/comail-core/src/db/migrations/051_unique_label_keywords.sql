-- Keep the oldest manual label on the original IMAP flag. The old flag alone
-- cannot distinguish the labels, so preserve the memberships already stored
-- locally and queue the new flag for each affected message.
CREATE TEMP TABLE renamed_keywords(label_id INTEGER PRIMARY KEY, keeper INTEGER NOT NULL, keyword TEXT NOT NULL);
WITH RECURSIVE candidates(id, candidate) AS (
    SELECT l.id, 'ComailLabel' || l.id FROM labels l WHERE l.is_auto = 0 AND EXISTS (
        SELECT 1 FROM labels older WHERE older.is_auto = 0 AND older.id < l.id
        AND older.keyword = l.keyword COLLATE NOCASE)
    UNION ALL
    SELECT id, candidate || '_' FROM candidates WHERE EXISTS (
        SELECT 1 FROM labels WHERE keyword = candidate COLLATE NOCASE)
)
INSERT INTO renamed_keywords
SELECT c.id, (
    SELECT MIN(older.id) FROM labels older JOIN labels l ON l.id = c.id
    WHERE older.is_auto = 0 AND older.keyword = l.keyword COLLATE NOCASE
), candidate FROM candidates c WHERE NOT EXISTS (
    SELECT 1 FROM labels WHERE keyword = candidate COLLATE NOCASE);

UPDATE labels SET keyword = r.keyword FROM renamed_keywords r WHERE labels.id = r.label_id;
-- A broken pending intent cannot identify a flag to send. Keep its bytes and
-- expose the failure instead of guessing or preventing the database upgrade.
UPDATE pending_actions
SET state='failed', finished_at=CAST(strftime('%s','now') AS INTEGER)*1000,
    last_error='Unreadable saved label action'
WHERE kind IN ('add_label','remove_label') AND state IN ('pending','inflight')
  AND NOT json_valid(payload);

CREATE TEMP TABLE live_label_actions AS
SELECT id, message_id, kind,
       CASE WHEN json_valid(payload) THEN json_extract(payload, '$.labelId') END AS label_id
FROM pending_actions WHERE kind IN ('add_label','remove_label') AND state IN ('pending','inflight');
CREATE INDEX temp.idx_live_label_membership ON live_label_actions(message_id, label_id, id);
UPDATE pending_actions SET payload = json_set(payload, '$.keyword', r.keyword)
FROM live_label_actions a JOIN renamed_keywords r ON r.label_id = a.label_id
WHERE pending_actions.id = a.id;

-- Reassert both sides of a split. A message carrying only the renamed
-- label must lose the old shared flag or sync would restore the other label.
-- A pending removal can be the last local reference to a former membership.
WITH affected(mid, label_id, keeper) AS (
    SELECT ml.message_id, r.label_id, r.keeper FROM renamed_keywords r
    JOIN message_labels ml ON ml.label_id = r.label_id
    UNION
    SELECT a.message_id, r.label_id, r.keeper FROM renamed_keywords r
    JOIN live_label_actions a ON a.label_id = r.label_id
), flags(mid, label_id) AS (
    SELECT mid, label_id FROM affected UNION SELECT mid, keeper FROM affected
), desired AS (
    SELECT m.*, l.id AS label_id, l.keyword, f.uidvalidity,
           CASE WHEN ml.message_id IS NULL THEN 'remove_label' ELSE 'add_label' END AS kind
    FROM flags JOIN messages m ON m.id = flags.mid JOIN labels l ON l.id = flags.label_id
    LEFT JOIN folders f ON f.id = m.folder_id
    LEFT JOIN message_labels ml ON ml.message_id = m.id AND ml.label_id = l.id
    WHERE m.is_draft = 0
)
INSERT INTO pending_actions(account_id, kind, message_id, thread_id, payload, created_at)
SELECT d.account_id, d.kind, d.id, d.thread_id,
       json_object('folderId', d.folder_id, 'uid', d.uid, 'uidValidity', d.uidvalidity,
                   'labelId', d.label_id, 'keyword', d.keyword),
       0 -- migration work is outside the user undo window
FROM desired d WHERE d.kind IS NOT (
    SELECT a.kind FROM live_label_actions a WHERE a.message_id = d.id AND a.label_id = d.label_id
    ORDER BY a.id DESC LIMIT 1);

DROP TABLE live_label_actions;
DROP TABLE renamed_keywords;
CREATE UNIQUE INDEX idx_labels_server_keyword ON labels(keyword COLLATE NOCASE) WHERE is_auto = 0;
