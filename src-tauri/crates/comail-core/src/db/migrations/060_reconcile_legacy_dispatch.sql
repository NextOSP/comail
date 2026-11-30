-- Old workers could recover an interrupted first attempt as pending with no counters.
UPDATE pending_actions
SET state = CASE WHEN kind = 'send' THEN 'failed' ELSE state END,
    send_phase = CASE WHEN kind = 'send' THEN 'dispatching' ELSE send_phase END,
    last_error = CASE WHEN kind = 'send' THEN 'Delivery could not be confirmed.' ELSE last_error END,
    payload = CASE WHEN kind = 'send' THEN payload ELSE json_set(payload, '$.movePhase', 'legacy') END
WHERE state = 'pending' AND (
    (?1 < 41 AND kind = 'send' AND send_phase IS NULL AND COALESCE(not_before, 0) <= ?2)
    OR (?1 < 52 AND kind IN ('move','trash','archive','unarchive','spam','not_spam')
        AND CASE WHEN json_valid(payload) THEN
            json_type(payload, '$.srcFolderId') = 'integer'
            AND json_type(payload, '$.targetFolderId') = 'integer'
            AND json_type(payload, '$.srcUidValidity') = 'integer'
            AND json_type(payload, '$.movePhase') IS NULL
        ELSE 0 END)
);
