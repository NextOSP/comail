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
UPDATE pending_actions SET payload = json_set(payload, '$.keyword', r.keyword)
FROM renamed_keywords r WHERE kind IN ('add_label', 'remove_label')
AND json_extract(payload, '$.labelId') = r.label_id;

-- Reassert both sides of a split. A message carrying only the renamed
-- label must lose the old shared flag or sync would restore the other label.
-- A pending removal can be the last local reference to a former membership.
WITH affected(mid, label_id, keeper) AS (
    SELECT ml.message_id, r.label_id, r.keeper FROM renamed_keywords r
    JOIN message_labels ml ON ml.label_id = r.label_id
    UNION
    SELECT a.message_id, r.label_id, r.keeper FROM renamed_keywords r
    JOIN pending_actions a ON json_extract(a.payload, '$.labelId') = r.label_id
    WHERE a.kind IN ('add_label','remove_label') AND a.state IN ('pending','inflight')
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
    SELECT a.kind FROM pending_actions a WHERE a.message_id = d.id AND a.state IN ('pending','inflight')
    AND a.kind IN ('add_label','remove_label') AND json_extract(a.payload, '$.labelId') = d.label_id
    ORDER BY a.id DESC LIMIT 1);

DROP TABLE renamed_keywords;
CREATE UNIQUE INDEX idx_labels_server_keyword ON labels(keyword COLLATE NOCASE) WHERE is_auto = 0;
