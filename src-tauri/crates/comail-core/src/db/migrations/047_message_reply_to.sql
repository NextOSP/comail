-- NULL marks legacy messages whose Reply-To header has not been read.
ALTER TABLE messages ADD COLUMN reply_to_json TEXT;
