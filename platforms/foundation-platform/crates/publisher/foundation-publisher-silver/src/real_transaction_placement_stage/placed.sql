-- Every deal with the place it is on (`place_id`, NULL for none):
--
-- - an unmasked lot is on the parcel its address names (`resolved`);
-- - a masked lot takes the scoring's rows (`inferred`): a linked deal its one parcel (a bundle's every parcel), a deal no
--   candidate links each listed candidate's, every row with its tier, the accuracy its probability band measured (or that
--   the band is unmeasured), a bundle's parcels, the days its area and zone are of, the deal's candidates and its
--   probability; a candidate that is a parcel gone since is counted and is no place to put the deal;
-- - an apartment deal no parcel takes keeps the 주택인허가 project an exact key linked it to
--   (`complex_links`: place_complex_key, place_complex_via), evidence only.
--
-- `place_lots` names a bundle's parcels by the numbers they show: a reader prints them and joins nothing by them. One gone
-- since keeps the number it had.
CREATE OR REPLACE TABLE placed AS
WITH shown AS (SELECT DISTINCT place_id, shown_pnu FROM place_numbers),
bundles AS (
  SELECT m.row_id, m.lot,
         list(coalesce(s.shown_pnu, m.member) ORDER BY coalesce(s.shown_pnu, m.member)) AS place_lots
  FROM (SELECT row_id, lot, unnest(lots) AS member FROM inferred WHERE len(lots) > 1) m
  LEFT JOIN shown s ON s.place_id = m.member
  GROUP BY m.row_id, m.lot
),
estimated AS (
  SELECT i.*, b.place_lots
  FROM inferred i SEMI JOIN shown s ON s.place_id = i.lot
  LEFT JOIN bundles b ON b.row_id = i.row_id AND b.lot = i.lot
)
SELECT r.* REPLACE (coalesce(r.place_id, e.lot) AS place_id,
                    coalesce(e.place_identity_grade, r.place_identity_grade) AS place_identity_grade),
       e.place_tier, e.place_accuracy, e.place_accuracy_state, e.place_lots, e.place_area_as_of, e.place_zone_as_of,
       e.place_candidate_count, e.place_probability, c.place_complex_key, c.place_complex_via
FROM resolved r LEFT JOIN estimated e ON e.row_id = r.row_id LEFT JOIN complex_links c ON c.row_id = r.row_id;
