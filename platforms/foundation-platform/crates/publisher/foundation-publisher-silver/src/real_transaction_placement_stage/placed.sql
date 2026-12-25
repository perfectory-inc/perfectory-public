-- Every deal with the PNU it is placed on (NULL for none), the rules of `placed_deals` in
-- `real_transaction_silver_to_gold.py` and `placed` / `servable` in `onbid_public_auction_silver_to_gold.py`:
--
-- - a masked lot takes the scoring's rows (`inferred`): a linked deal its one parcel (a
--   bundle's every parcel), a deal no candidate links each listed candidate's, every row with its tier,
--   the accuracy its probability band measured (or that the band is unmeasured), a bundle's parcels, the days its area and zone are of,
--   the deal's candidates and its probability;
-- - an apartment deal no parcel takes keeps the 주택인허가 project an exact key linked it to
--   (`complex_links`: place_complex_key, place_complex_via), evidence only;
-- - a deal on a current parcel stays there (`attached_via` NULL); one on a retired parcel follows the
--   lineage (`carry`: successor_pnu, source_pnu, hop, path, walked by `lineage_carry` over the official
--   1:1 links only; a split or merge carries nothing) to every current successor; one
--   no path leaves (`lineage_missing`) is not servable and stays unplaced, as does a deal with no PNU at all.
CREATE OR REPLACE TABLE placed AS
WITH linked AS (
  SELECT r.* EXCLUDE (pnu, place_identity_grade),
         coalesce(r.pnu, i.pnu) AS pnu,
         coalesce(i.place_identity_grade, r.place_identity_grade) AS place_identity_grade,
         i.place_tier, i.place_accuracy, i.place_accuracy_state, i.place_lots, i.place_area_as_of, i.place_zone_as_of,
         i.place_candidate_count, i.place_probability,
         c.place_complex_key, c.place_complex_via
  FROM resolved r LEFT JOIN inferred i ON i.row_id = r.row_id
  LEFT JOIN complex_links c ON c.row_id = r.row_id
),
sales AS (
  SELECT * EXCLUDE (pnu, pnu_candidate), coalesce(pnu, pnu_candidate) AS source_pnu FROM linked
),
current AS (SELECT DISTINCT pnu FROM parcels),
known AS (
  SELECT s.*, c.pnu IS NOT NULL AS _current
  FROM sales s LEFT JOIN current c ON c.pnu = s.source_pnu
  WHERE s.source_pnu IS NOT NULL
),
own AS (
  SELECT * EXCLUDE (_current), source_pnu AS pnu, NULL::VARCHAR AS attached_via FROM known WHERE _current
),
retired AS (SELECT * EXCLUDE (_current) FROM known WHERE NOT _current),
followed AS (
  SELECT r.*, c.successor_pnu AS pnu, c.path AS attached_via
  FROM retired r
  JOIN carry c ON c.source_pnu = r.source_pnu
  SEMI JOIN current p ON p.pnu = c.successor_pnu
),
servable AS (
  SELECT * FROM own
  UNION ALL BY NAME SELECT * FROM followed
)
SELECT * EXCLUDE (source_pnu) FROM servable
UNION ALL BY NAME
SELECT * EXCLUDE (source_pnu), NULL::VARCHAR AS pnu, NULL::VARCHAR AS attached_via
FROM sales ANTI JOIN (SELECT DISTINCT row_id FROM servable) p USING (row_id);
