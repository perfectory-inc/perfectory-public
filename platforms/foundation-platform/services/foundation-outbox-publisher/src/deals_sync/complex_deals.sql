-- The deals of placed_deals by the complexes that take in a parcel each may be on, a row for each of those complexes.
--
-- Inputs: placed_deals (placed.sql), point_complexes (lat, lon, complexes: the complexes that take in each parcel's point).
--
-- Output: complex_deals. `nth` tells a deal from the others of its kind, 법정동 and day, so one of two complexes asked for
-- together counts once. `within` is what must be so for it to be inside the complexes asked for: of every set, which a
-- blank parts from the next, one of the complexes in it is among them. None when no complexes take in every parcel it
-- may be on.

CREATE OR REPLACE TEMP TABLE complex_deals AS
WITH numbered AS (
  SELECT *, row_number() OVER (PARTITION BY kind, legal_dong_code, deal_date ORDER BY rowid) AS nth, rowid AS deal
  FROM placed_deals
), spots AS (
  SELECT deal, unnest(spots, recursive := true) FROM numbered
), held AS (
  SELECT deal, candidate, lots, official, complexes FROM spots JOIN point_complexes USING (lat, lon)
), places AS (
  SELECT deal, count(*) = any_value(lots) AS whole FROM held GROUP BY deal, candidate
), whole AS (
  SELECT deal, count(*) FILTER (WHERE whole) AS places FROM places GROUP BY deal
), sets AS (
  SELECT deal, bool_and(official) AS official, string_agg(DISTINCT array_to_string(complexes, ','), ' '
           ORDER BY array_to_string(complexes, ',')) AS within
  FROM held GROUP BY deal
), touched AS (
  SELECT DISTINCT deal, unnest(complexes) AS complex_id FROM held
)
SELECT t.complex_id || '/' || @letter@ || strftime(d.deal_date, '%Y%m%d') AS key, d.legal_dong_code AS code, d.nth,
       s.official, CASE WHEN w.places = d.candidates THEN s.within END AS within,
       @told@
FROM touched t JOIN numbered d USING (deal) JOIN whole w USING (deal) JOIN sets s USING (deal);
