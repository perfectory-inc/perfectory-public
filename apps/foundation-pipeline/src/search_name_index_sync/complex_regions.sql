-- The 법정동 whose deals are shown for each industrial complex: those its drawn boundary takes in, else those its official
-- address names. Which parcels are the complex's is said nowhere here, and nothing else may read it from here.
--
-- Inputs: inside (complex_id, code, parcels: how many of the 법정동's parcels stand inside the complex's boundary,
--   dong_parcels: how many it has), complexes (complex_id, address_text: the location ILIS lists, official_complex_code,
--   parent_official_complex_code: the complex it is a part of), and place_named, which reads an address.
-- Output: target (complex_id, code, partial, drawn), each complex's codes: with a boundary, the 법정동 with the most of its
-- parcels first (drawn); without one, those of its parts' boundaries; else in the order the address says them, a 읍 or 면
-- only where it names no 리 of it, then those of its parts. partial: more of the complex is known to be somewhere no row
-- says, a part no one places or a 시군구 its address names and no code is in.
CREATE TABLE @target@ AS
WITH complex AS (SELECT * FROM (@complexes@)), drawn AS (
  -- Not a 법정동 the boundary only brushes: less than 2 % of the complex and less than a fifth of the 법정동. Against the
  -- factories registered in 152 complexes, 1 % brought in more 법정동 without one and 3 % lost those of whole complexes.
  SELECT complex_id, code, row_number() OVER (PARTITION BY complex_id ORDER BY parcels DESC, code) AS pos
  FROM (SELECT *, sum(parcels) OVER (PARTITION BY complex_id) AS inside FROM (@inside@))
  WHERE parcels >= 0.02 * inside OR parcels >= 0.2 * dong_parcels
), named AS (
  SELECT c.complex_id, n.pos, n.code, n.place
  FROM complex c JOIN place_named((SELECT list(address_text) FROM complex)) n ON n.address = c.address_text
), said AS (
  SELECT complex_id, code, place, min(pos) AS pos FROM named n
  WHERE right(code, 5) <> '00000' AND (right(code, 2) <> '00' OR NOT EXISTS (
    SELECT 1 FROM named o WHERE o.complex_id = n.complex_id AND left(o.code, 8) = left(n.code, 8) AND o.code <> n.code))
  GROUP BY ALL
), parts AS (
  SELECT c.complex_id, p.complex_id AS part
  FROM complex c JOIN complex p ON p.parent_official_complex_code = c.official_complex_code
), bounded AS (
  -- Its own boundary, or its parts': the words of its address, often another year's plan, are not read.
  SELECT complex_id FROM drawn UNION SELECT p.complex_id FROM parts p JOIN drawn d ON d.complex_id = p.part
), own AS (
  SELECT complex_id, code, NULL AS place, pos, true AS drawn FROM drawn
  UNION ALL SELECT complex_id, code, place, pos, false FROM said WHERE complex_id NOT IN (SELECT complex_id FROM bounded)
), every AS (
  SELECT complex_id, code, any_value(place) AS place, min(pos) AS pos, bool_or(drawn) AS drawn FROM (
    SELECT * FROM own
    -- A complex's own words say more of a 읍 or 면 than its part's, and its own boundary says it all.
    UNION ALL SELECT p.complex_id, o.code, o.place, 1000 + o.pos, o.drawn FROM parts p JOIN own o ON o.complex_id = p.part
    WHERE p.complex_id NOT IN (SELECT complex_id FROM drawn)
      AND NOT EXISTS (SELECT 1 FROM own w WHERE w.complex_id = p.complex_id AND left(w.code, 8) = left(o.code, 8)))
  GROUP BY complex_id, code
), unplaced AS (
  SELECT complex_id FROM parts WHERE part NOT IN (SELECT complex_id FROM own)
    AND complex_id NOT IN (SELECT complex_id FROM drawn)
  UNION SELECT complex_id FROM named n
  WHERE right(code, 5) = '00000' AND complex_id NOT IN (SELECT complex_id FROM bounded) AND NOT EXISTS (
    SELECT 1 FROM every e WHERE e.complex_id = n.complex_id AND left(e.code, 2) = left(n.code, 2)
      AND starts_with(e.place, ltrim(n.place || ' ')))
)
SELECT complex_id, code, complex_id IN (SELECT complex_id FROM unplaced) AS partial, drawn FROM every e
-- One part's 리 is in the 읍 another part has whole.
WHERE right(code, 2) = '00' OR NOT EXISTS (
  SELECT 1 FROM every w WHERE w.complex_id = e.complex_id AND w.code = left(e.code, 8) || '00')
ORDER BY complex_id, pos, code;
