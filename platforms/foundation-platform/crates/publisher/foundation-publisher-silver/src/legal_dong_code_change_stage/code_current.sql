-- Each code the code change table moves, resolved to the code in force today (SSOT item 1): the one
-- resolution every stage reads, built once (silver.legal_dong_code_current) instead of each stage
-- walking the pairs itself. Root ADR-0145, ADR-0329.
--
-- Input: {pairs}, the pairs in force (pair_rows.sql's columns), and {today} as YYYYMMDD. A pair whose
-- effective date is after {today} is not in force yet; an undated pair is. A code recorded as
-- changing to itself is no change.
-- Output: code_current(code, level, current_code, status, hops, last_hop_effective):
--   status 'current': the chain ends in current_code after hops steps (0: the code is in force);
--   'split': a step has more than one successor; 'cycle': the chain returns to a code it passed.
--   current_code is NULL unless current; last_hop_effective is the last step's day (YYYYMMDD), NULL
--   for an undated step or none.
CREATE OR REPLACE TEMP TABLE code_current_pairs AS
SELECT old_code, new_code,
       min(nullif(replace(CAST(effective_date AS VARCHAR), '-', ''), '')) AS effective,
       min(nullif(level, '')) AS level
FROM {pairs}
WHERE old_code <> new_code
  AND coalesce(nullif(replace(CAST(effective_date AS VARCHAR), '-', ''), ''), '00000000') <= '{today}'
GROUP BY old_code, new_code;

CREATE OR REPLACE TEMP TABLE code_current_next AS
SELECT old_code AS node, count(*) AS successors, min(new_code) AS successor,
       arg_min(effective, new_code) AS effective
FROM code_current_pairs GROUP BY old_code;

CREATE OR REPLACE TEMP TABLE code_current_walk AS
WITH RECURSIVE walk(start, node, path, outcome, last_effective) AS (
  SELECT node, node, [node], NULL::VARCHAR, NULL::VARCHAR FROM code_current_next
  UNION ALL
  SELECT w.start,
         CASE WHEN n.successors = 1 AND NOT list_contains(w.path, n.successor) THEN n.successor ELSE w.node END,
         CASE WHEN n.successors = 1 AND NOT list_contains(w.path, n.successor)
              THEN list_append(w.path, n.successor) ELSE w.path END,
         CASE WHEN n.node IS NULL THEN 'current'
              WHEN n.successors > 1 THEN 'split'
              WHEN list_contains(w.path, n.successor) THEN 'cycle' END,
         CASE WHEN n.successors = 1 AND NOT list_contains(w.path, n.successor) THEN n.effective
              ELSE w.last_effective END
  FROM walk w LEFT JOIN code_current_next n ON n.node = w.node
  WHERE w.outcome IS NULL
)
SELECT start, node, path, outcome, last_effective FROM walk WHERE outcome IS NOT NULL;

CREATE OR REPLACE TEMP TABLE code_current AS
SELECT w.start AS code,
       (SELECT min(p.level) FROM code_current_pairs p WHERE p.old_code = w.start) AS level,
       CASE WHEN w.outcome = 'current' THEN w.node END AS current_code,
       w.outcome AS status,
       len(w.path) - 1 AS hops,
       w.last_effective AS last_hop_effective
FROM code_current_walk w
UNION ALL
-- A code a step leads to and that moves no further is in force.
SELECT DISTINCT p.new_code, p.level, p.new_code, 'current', 0, NULL
FROM code_current_pairs p
WHERE NOT EXISTS (SELECT 1 FROM code_current_next n WHERE n.node = p.new_code);
