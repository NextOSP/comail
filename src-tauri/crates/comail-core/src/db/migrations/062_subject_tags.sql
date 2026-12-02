-- Subject keys now keep a leading [tag] ("[Day 1 - ACME] Kickoff" and
-- "[Day 1 - Globex] Kickoff" are different conversations). The work is done in
-- Rust right after this file runs: split threads whose messages only shared a
-- subject once the tag was stripped, then recompute every thread's subject key.
SELECT 1;
