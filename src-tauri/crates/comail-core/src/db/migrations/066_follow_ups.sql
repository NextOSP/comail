-- "Remind me if no reply" (#188). One reminder per sent message (the draft row
-- becomes the sent message, so the id survives the send). While `fired_at` is
-- NULL the reminder waits; once it fires, the thread shows in the inbox until
-- it's archived or answered. A reply from anyone drops the reminder.
CREATE TABLE follow_ups (
  message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
  account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  remind_at  INTEGER NOT NULL,
  fired_at   INTEGER
);
CREATE INDEX idx_follow_ups_remind ON follow_ups(remind_at) WHERE fired_at IS NULL;
