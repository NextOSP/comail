-- One-time repair for threads that the old one-sided subject window merged
-- during history backfill (issue #131). The work is done in Rust right after
-- this file runs: crate::sync::threading::split_subject_merges.
SELECT 1;
