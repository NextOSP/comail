-- Each (account, automation rule, Message-ID) a rule has acted on, so the rule
-- doesn't fire again when the same email comes back to the same account as a
-- new row (synced again, or its copy in All Mail). Accounts never share a row:
-- each account's copy fires on its own. Mail without a Message-ID has no row.
-- Claimed in the transaction that runs the rule's actions; see
-- automation_ledger.rs.
CREATE TABLE automation_rule_deliveries (
  account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  rule_id TEXT NOT NULL,
  message_id_key TEXT NOT NULL,  -- RFC Message-ID, trimmed, without <>, case kept
  PRIMARY KEY (account_id, rule_id, message_id_key)
) WITHOUT ROWID;
