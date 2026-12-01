ALTER TABLE pending_actions ADD COLUMN send_phase TEXT
  CHECK (send_phase IN ('dispatching', 'accepted'));

-- Older builds could retry after SMTP acceptance. Keep any potentially
-- dispatched action ahead of untouched duplicates.
UPDATE pending_actions
SET send_phase = 'dispatching', state = 'failed',
    last_error = 'Delivery could not be confirmed.'
WHERE kind = 'send' AND (state IN ('inflight', 'failed')
  OR (state = 'pending' AND (attempts > 0
    OR COALESCE(not_before, 0) <= CAST(unixepoch('subsec') * 1000 AS INTEGER))));

WITH ranked AS MATERIALIZED (
  SELECT id, ROW_NUMBER() OVER (
    PARTITION BY message_id ORDER BY send_phase IS NULL, id
  ) AS position
  FROM pending_actions
  WHERE kind = 'send' AND message_id IS NOT NULL
    AND (state = 'pending' OR send_phase IS NOT NULL)
)
UPDATE pending_actions
SET state = 'cancelled', send_phase = NULL,
    finished_at = CAST(strftime('%s', 'now') AS INTEGER) * 1000
WHERE id IN (SELECT id FROM ranked WHERE position > 1);

CREATE UNIQUE INDEX idx_actions_one_send ON pending_actions(message_id)
WHERE kind = 'send' AND (state IN ('pending','inflight') OR send_phase IS NOT NULL);
