-- The 실거래 by-PNU kind's Gold rows: a parcel's own deals and nothing else, so a deal moves the
-- documents of the parcels it is placed on and no other. A factory or warehouse lot without a deal
-- says so in an empty document (it had one before: all of them leaving at once is what the row loss gate
-- refuses). Any other parcel without a deal has no document.
--
-- Inputs: `priced` (every deal of real_transaction_placement_stage's `placed`, its PNU or NULL, with its price),
-- `factory_lots(pnu)` and `place_ids(pnu, place_id)`. The stage fills the document bound less its envelope, a deal's JSON
-- object over `priced`'s columns and the digest of every content column (`row_digest_sql`).
--
-- The JSON is text built field by field: every key, a missing value null, a double as `json_double`
-- writes it. `DuckDB`'s own `to_json` is used for strings and string lists only. The bound counts
-- characters, as `length` does.
CREATE OR REPLACE TABLE gold_rows AS
WITH own AS (
  SELECT pnu, row_id, deal_date, {transaction} AS _entry FROM priced WHERE pnu IS NOT NULL
),
-- Past the document bound the oldest deals are left out: a deal is kept while the characters of
-- the newest ones up to it fit.
cumulative AS (
  SELECT *, sum(length(_entry) + 1) OVER (PARTITION BY pnu ORDER BY deal_date DESC NULLS LAST, row_id
                                          ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS _cum
  FROM own
),
documents AS (
  SELECT pnu,
         '{"transactions":[' || coalesce(string_agg(_entry, ',' ORDER BY _cum) FILTER (WHERE _cum <= {budget}), '')
           || '],"transactions_omitted":' || count(*) FILTER (WHERE _cum > {budget}) || '}' AS real_transaction_json,
         count(*)::BIGINT AS transaction_total
  FROM cumulative GROUP BY pnu
  UNION ALL
  SELECT pnu, '{"transactions":[],"transactions_omitted":0}', 0::BIGINT
  FROM factory_lots ANTI JOIN own USING (pnu)
)
SELECT *, {row_digest} AS row_digest
FROM (
  SELECT d.pnu, d.real_transaction_json, d.transaction_total, CAST(NULL AS VARCHAR) AS attached_via,
         i.place_id
  FROM documents d
  LEFT JOIN place_ids i USING (pnu)
);
