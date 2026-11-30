-- A local send already owns a snapshot of each outgoing file. Give it the
-- same attachment identity used to open, save or forward a received file.
ALTER TABLE attachments ADD COLUMN staged_id INTEGER REFERENCES draft_attachments(id) ON DELETE SET NULL;
CREATE UNIQUE INDEX idx_attachments_staged ON attachments(staged_id) WHERE staged_id IS NOT NULL;

-- An older Sent copy may already have IMAP attachment rows. Pair equal
-- filenames in their stored order so two different files called report.pdf
-- keep their identities, and an already filed copy does not gain duplicates.
WITH staged AS (
  SELECT d.id, d.draft_id AS message_id, d.filename,
         row_number() OVER (PARTITION BY d.draft_id, d.filename ORDER BY d.id) AS ordinal
  FROM draft_attachments d JOIN messages m ON m.id = d.draft_id
  WHERE m.is_outgoing = 1 AND m.is_draft = 0
), filed AS (
  SELECT a.id, a.message_id, a.filename,
         row_number() OVER (PARTITION BY a.message_id, a.filename ORDER BY a.id) AS ordinal
  FROM attachments a
  WHERE a.is_inline = 0 AND a.message_id IN (SELECT message_id FROM staged)
)
UPDATE attachments SET staged_id = staged.id
FROM filed JOIN staged USING (message_id, filename, ordinal)
WHERE attachments.id = filed.id;

INSERT INTO attachments(message_id, filename, mime_type, staged_id)
SELECT d.draft_id, d.filename, d.mime_type, d.id
FROM draft_attachments d JOIN messages m ON m.id = d.draft_id
WHERE m.is_outgoing = 1 AND m.is_draft = 0
  AND NOT EXISTS (SELECT 1 FROM attachments a WHERE a.staged_id = d.id)
ORDER BY d.id;

CREATE TRIGGER publish_sent_attachments AFTER UPDATE OF is_draft ON messages
WHEN OLD.is_draft = 1 AND NEW.is_draft = 0 AND NEW.is_outgoing = 1
BEGIN
  INSERT INTO attachments(message_id, filename, mime_type, staged_id)
  SELECT d.draft_id, d.filename, d.mime_type, d.id
  FROM draft_attachments d WHERE d.draft_id = NEW.id
    AND NOT EXISTS (SELECT 1 FROM attachments a WHERE a.staged_id = d.id)
  ORDER BY d.id;
END;
