-- Lets accounts.provider be 'emayler'. The CHECK is widened in place by
-- allow_emayler_provider in migrations.rs: rebuilding the table would cascade
-- deletes through every account's mail, since foreign keys stay on here.
SELECT 1;
