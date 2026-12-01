-- A display name or address-book nickname can differ between mailboxes.
-- Derive existing names from their own headers, never from the global contact.
ALTER TABLE contact_accounts ADD COLUMN name TEXT;
ALTER TABLE contact_accounts ADD COLUMN folded TEXT;
ALTER TABLE contact_cards ADD COLUMN folded TEXT;

WITH headers(account_id, email, name, stamp) AS (
    SELECT account_id, lower(from_addr), from_name, date
    FROM messages WHERE is_draft = 0 AND is_outgoing = 0 AND from_name <> ''
    UNION ALL
    SELECT m.account_id, lower(j.value ->> '$.email'), j.value ->> '$.name', m.date
    FROM messages m, json_each(CASE WHEN json_valid(m.to_json) THEN m.to_json ELSE '[]' END) j
    WHERE m.is_draft = 0 AND m.is_outgoing = 1 AND j.type = 'object' AND j.value ->> '$.name' <> ''
    UNION ALL
    SELECT m.account_id, lower(j.value ->> '$.email'), j.value ->> '$.name', m.date
    FROM messages m, json_each(CASE WHEN json_valid(m.cc_json) THEN m.cc_json ELSE '[]' END) j
    WHERE m.is_draft = 0 AND m.is_outgoing = 1 AND j.type = 'object' AND j.value ->> '$.name' <> ''
    UNION ALL
    SELECT m.account_id, lower(j.value ->> '$.email'), j.value ->> '$.name', m.date
    FROM messages m, json_each(CASE WHEN json_valid(m.bcc_json) THEN m.bcc_json ELSE '[]' END) j
    WHERE m.is_draft = 0 AND m.is_outgoing = 1 AND j.type = 'object' AND j.value ->> '$.name' <> ''
), ranked AS (
    SELECT account_id, email, name,
           ROW_NUMBER() OVER (PARTITION BY account_id, email ORDER BY stamp DESC, name) AS position
    FROM headers
)
UPDATE contact_accounts AS ca SET name = r.name, folded = comail_fold(r.name || ' ' || c.email)
FROM ranked r JOIN contacts c ON c.email = r.email
WHERE ca.account_id = r.account_id AND ca.contact_id = c.id AND r.position = 1;

UPDATE contact_cards SET folded = comail_fold(coalesce(full_name, '') || ' ' || coalesce(nickname, ''));
