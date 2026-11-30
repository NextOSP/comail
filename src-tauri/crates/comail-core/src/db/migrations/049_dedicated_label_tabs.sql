-- Earlier versions created label tabs with exactly one label condition, no
-- AI check, and the label's name. Leave ambiguous or customized rules alone.
WITH candidates AS (
    SELECT s.id, l.id AS label_id, count(*) OVER (PARTITION BY l.id) AS matches
    FROM split_rules s
    JOIN labels l ON l.name = s.name
    WHERE s.target IS NULL AND s.ai_json IS NULL AND s.count_all = 0
      AND s.query_json = '{}' AND l.is_auto = 0
      AND s.condition_json = json_object('kind', 'label', 'id', l.id)
)
UPDATE split_rules
SET query_json = json_object('labelTabId', candidates.label_id)
FROM candidates
WHERE split_rules.id = candidates.id AND candidates.matches = 1;

CREATE UNIQUE INDEX idx_split_label_tab ON split_rules(json_extract(query_json, '$.labelTabId'))
WHERE json_valid(query_json) AND json_type(query_json, '$.labelTabId') = 'integer';
