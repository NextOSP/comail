-- Older pulls could advance past omitted resources. Recheck each collection on
-- its next sync. Keep the local content and event etags used by pending writes.
UPDATE calendars SET ctag = NULL, sync_token = NULL, last_synced_at = NULL;
UPDATE address_books SET ctag = NULL, sync_token = NULL;
-- Old cards could also have a current etag attached to a partial vCard.
UPDATE contact_cards SET etag = NULL WHERE etag IS NOT NULL;
