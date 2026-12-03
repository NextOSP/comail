-- Conversations with comail's built-in assistant. A chat keeps the emails it
-- has numbered for citations (source_ids, in citation order) so [n] means the
-- same email on every turn. Each turn stores what the UI shows (steps,
-- answer, approvals) and the raw model messages it added, which later turns
-- replay as context.
CREATE TABLE assistant_chats (
  id TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  account_id INTEGER,
  source_ids TEXT NOT NULL DEFAULT '[]',
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE INDEX idx_assistant_chats_updated ON assistant_chats(updated_at DESC);

CREATE TABLE assistant_turns (
  id TEXT PRIMARY KEY,
  chat_id TEXT NOT NULL REFERENCES assistant_chats(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL,
  data TEXT NOT NULL,
  messages TEXT NOT NULL DEFAULT '[]',
  created_at INTEGER NOT NULL
);

CREATE INDEX idx_assistant_turns_chat ON assistant_turns(chat_id, seq);
