-- Gmail INBOX copies that arrived after their All Mail copy used to be
-- dropped as duplicates, so that mail never showed in the inbox (#189).
-- Re-check every Gmail inbox's listing once: the missing UIDs are fetched
-- again and now move their message into the inbox.
UPDATE folders SET header_repair_after=0
 WHERE role='inbox' AND last_seen_uid>0
   AND account_id IN (SELECT id FROM accounts WHERE provider='gmail');
