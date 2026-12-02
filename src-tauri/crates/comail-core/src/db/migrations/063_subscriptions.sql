-- Senders the user unsubscribed from, one row per mailbox and lowercased
-- From address, so the Subscriptions page can show who was let go and who
-- kept mailing anyway. Unsubscribing again replaces the row.
CREATE TABLE unsubscribes (
  account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  sender TEXT NOT NULL,
  method TEXT NOT NULL CHECK (method IN ('oneClick','mailto','browser')),
  unsubscribed_at INTEGER NOT NULL,
  PRIMARY KEY (account_id, sender)
);

-- Groups bulk mail by sender without visiting the rest of the mailbox.
CREATE INDEX idx_messages_list_sender
    ON messages(account_id, LOWER(from_addr)) WHERE list_unsubscribe IS NOT NULL;
