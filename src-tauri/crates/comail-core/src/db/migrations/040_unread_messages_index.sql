-- Unread badges are recounted after every mail update, including each batch a
-- sync saves. Without an index on is_read every count scanned all saved mail,
-- which kept the CPU busy for minutes while a large mailbox synced (#117).
-- Partial, so it only holds unread mail; covers what the counts read.
CREATE INDEX IF NOT EXISTS idx_messages_unread
    ON messages(folder_id, thread_id, account_id) WHERE is_read = 0;
