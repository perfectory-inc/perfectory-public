-- Places each row on a served parcel: the provider's code first, carried
-- old -> current and kept only when the served edition holds it (or holds it under an earlier form of
-- its code); then, for what that leaves, the address. It was `place_identity_resolver.resolve` +
-- `held_forms`, `address_pnu.resolve` and `data_go_kr_onbid.placed_items` (Spark joins).
--
-- Input: place_rows, place_offers (offers.sql), place_remap, place_ambiguous, place_forms
-- (reference.sql), place_parcels(pnu): the served parcels among place_asked, place_titles(pnu,
-- road_address_raw, served): the building register's current titles on the roads place_roads names,
-- place_official(pnu, served, road_name, road_main_no, road_sub_no): the lot the official road address
-- base gives each address on them; `served`: whether the served edition holds the lot.
-- Output: place_result(_row, pnu, pnu_basis, pnu_unresolved_reason, register_pnu).

-- held_forms: for each asked PNU whose current form is not served, the served parcel an earlier form of
-- its code names, the lowest rank first; ambiguous when that rank holds more than one.
CREATE OR REPLACE MACRO place_held_forms(asked_table) AS TABLE
SELECT asked, CASE WHEN n = 1 THEN form END AS served_form, n > 1 AS served_ambiguous
FROM (
  SELECT asked, arg_min(form, (rank, n, form)) AS form, arg_min(n, (rank, n, form)) AS n
  FROM (
    SELECT a.asked, f.rank, count(*) AS n, min(f.form10 || substr(a.asked, 11)) AS form
    FROM (SELECT DISTINCT asked FROM query_table(asked_table) WHERE asked IS NOT NULL) a
    JOIN place_forms f ON f.code10 = left(a.asked, 10)
    WHERE f.form10 || substr(a.asked, 11) IN (SELECT pnu FROM place_parcels)
    GROUP BY a.asked, f.rank
  )
  GROUP BY asked
);

-- The code path (resolve).
CREATE OR REPLACE TEMP TABLE place_by_code AS
SELECT r._row, r.pnu AS source_pnu,
       r.pnu IS NOT NULL AND left(r.pnu, 10) IN (SELECT code FROM place_ambiguous) AS ambiguous,
       m.current_code IS NOT NULL AS superseded,
       CASE WHEN r.pnu IS NOT NULL AND left(r.pnu, 10) NOT IN (SELECT code FROM place_ambiguous)
            THEN coalesce(m.current_code, left(r.pnu, 10)) || substr(r.pnu, 11) END AS candidate
FROM place_rows r LEFT JOIN place_remap m ON m.old_code = left(r.pnu, 10);

CREATE OR REPLACE TEMP TABLE place_code_asked AS
SELECT b.source_pnu AS asked FROM place_by_code b
WHERE NOT b.ambiguous AND (b.candidate IS NULL OR b.candidate NOT IN (SELECT pnu FROM place_parcels));

CREATE OR REPLACE TEMP TABLE place_code_forms AS SELECT * FROM place_held_forms('place_code_asked');

CREATE OR REPLACE TEMP TABLE place_code_result AS
SELECT b._row,
       CASE WHEN b.held THEN b.candidate WHEN x.served THEN f.served_form END AS pnu,
       CASE WHEN x.served THEN 'code_served_edition'
            WHEN NOT b.held AND b.superseded AND NOT b.ambiguous THEN 'code_superseded_parcel_absent'
            WHEN b.held AND b.superseded THEN 'code_superseded'
            WHEN b.held THEN 'code_exact'
            ELSE 'unresolved' END AS grade,
       CASE WHEN b.held OR x.served THEN NULL
            WHEN b.source_pnu IS NULL THEN 'no_source_code'
            WHEN b.ambiguous OR coalesce(f.served_ambiguous, false) THEN 'code_subdivision_ambiguous'
            ELSE 'parcel_absent' END AS pnu_unresolved_reason
FROM (
  SELECT b.*, coalesce(b.candidate IN (SELECT pnu FROM place_parcels), false) AS held FROM place_by_code b
) b
LEFT JOIN place_code_forms f ON f.asked = CASE WHEN NOT b.held AND NOT b.ambiguous THEN b.source_pnu END,
LATERAL (SELECT NOT b.held AND f.served_form IS NOT NULL AS served) x;

-- The address path (address_pnu.resolve), for the rows the code path left.
CREATE OR REPLACE TEMP TABLE place_jibun AS
SELECT _row, jibun_pnu, jibun_pnu IN (SELECT pnu FROM place_parcels) AS held
FROM (SELECT o._row, coalesce(o.jibun_pnu, o.road_lot) AS jibun_pnu
      FROM place_offers o JOIN place_code_result c ON c._row = o._row AND c.pnu IS NULL)
WHERE jibun_pnu IS NOT NULL;

CREATE OR REPLACE TEMP TABLE place_jibun_asked AS SELECT jibun_pnu AS asked FROM place_jibun WHERE NOT held;
CREATE OR REPLACE TEMP TABLE place_jibun_forms AS SELECT * FROM place_held_forms('place_jibun_asked');

CREATE OR REPLACE TEMP TABLE place_road_titles AS
SELECT DISTINCT coalesce(m.current_code, left(t.pnu, 10)) AS code, t.road.road_name AS road_name,
       TRY_CAST(t.road.main_no AS INTEGER) AS road_main_no, coalesce(TRY_CAST(t.road.sub_no AS INTEGER), 0) AS road_sub_no,
       t.pnu, t.served
FROM (SELECT pnu, served, place_register_road(road_address_raw) AS road FROM place_titles WHERE pnu IS NOT NULL) t
LEFT JOIN place_remap m ON m.old_code = left(t.pnu, 10)
WHERE t.road.road_name <> '';

-- Each road address with the 법정동 its 시군구 holds.
CREATE OR REPLACE TEMP TABLE place_road_asked AS
SELECT o.*, g.code
FROM (SELECT DISTINCT road_sido, road_sigungu, road_name, road_main_no, road_sub_no FROM place_offers WHERE road_name IS NOT NULL) o
JOIN place_regions g ON g.sido = o.road_sido AND g.sigungu = o.road_sigungu;

-- The lots the register's titles give it. One parcel under its old and its new code is one lot.
CREATE OR REPLACE TEMP TABLE place_road_lots AS
SELECT o.* EXCLUDE (code), list(DISTINCT t.code || substr(t.pnu, 11)) AS lots, min(t.pnu) AS road_pnu,
       bool_or(t.served) AS served
FROM place_road_asked o
JOIN place_road_titles t ON t.code = o.code AND t.road_name = o.road_name
 AND t.road_main_no = o.road_main_no AND t.road_sub_no = o.road_sub_no
GROUP BY ALL;

-- Each the official base knows, with the one lot it gives it when the served edition holds that lot: that of the
-- addresses there are now, and only where there is none, the last one of those that ended.
CREATE OR REPLACE TEMP TABLE place_road_official AS
SELECT road_sido, road_sigungu, road_name, road_main_no, road_sub_no,
       CASE WHEN count(DISTINCT lot) = 1 AND bool_and(served) THEN min(lot) END AS lot, min(pnu) AS official_pnu
FROM (SELECT o.*, t.pnu, t.served, t.ended, t.code || substr(t.pnu, 11) AS lot,
             bool_and(t.ended) OVER (PARTITION BY o.road_sido, o.road_sigungu, o.road_name, o.road_main_no, o.road_sub_no) AS all_ended
      FROM place_road_asked o
      JOIN (SELECT p.*, coalesce(m.current_code, left(p.pnu, 10)) AS code
            FROM place_official p LEFT JOIN place_remap m ON m.old_code = left(p.pnu, 10)) t
        ON t.code = o.code AND t.road_name = o.road_name
       AND t.road_main_no = o.road_main_no AND t.road_sub_no = o.road_sub_no)
WHERE ended = all_ended
GROUP BY ALL;

CREATE OR REPLACE TEMP TABLE place_address_result AS
SELECT o._row,
       CASE WHEN x.jibun_ok THEN x.jibun WHEN x.road_ok THEN t.road_pnu WHEN x.official_basis IS NOT NULL THEN r.official_pnu END AS pnu,
       CASE WHEN x.jibun_ok THEN 'jibun_address' WHEN x.road_ok THEN 'road_address' ELSE x.official_basis END AS pnu_basis,
       CASE WHEN x.jibun_ok OR x.road_ok OR x.official_basis IS NOT NULL THEN NULL
            WHEN o.reason IS NOT NULL THEN o.reason
            WHEN x.jibun IS NOT NULL THEN 'parcel_absent'
            WHEN len(t.lots) > 1 OR x.two_parcels THEN 'road_ambiguous'
            ELSE 'road_not_found' END AS reason,
       -- pnu_candidate_count: one for a lot found; for a road address, the lots its titles name, or the
       -- official one where they name none.
       CASE WHEN x.jibun_ok THEN 1
            WHEN x.two_parcels THEN 2
            WHEN o.road_name IS NOT NULL THEN CAST(coalesce(len(t.lots), CASE WHEN x.official_basis IS NOT NULL THEN 1 ELSE 0 END) AS INTEGER) END AS candidate_count,
       CASE WHEN x.official_basis = 'road_address_official' THEN t.road_pnu END AS register_pnu
FROM place_offers o
JOIN place_code_result c ON c._row = o._row AND c.pnu IS NULL
LEFT JOIN place_jibun j ON j._row = o._row
LEFT JOIN place_jibun_forms f ON f.asked = CASE WHEN NOT j.held THEN j.jibun_pnu END
LEFT JOIN place_road_lots t
  ON o.road_name IS NOT NULL AND t.road_sido = o.road_sido AND t.road_sigungu = o.road_sigungu
 AND t.road_name = o.road_name AND t.road_main_no = o.road_main_no AND t.road_sub_no = o.road_sub_no
LEFT JOIN place_road_official r
  ON o.road_name IS NOT NULL AND r.road_sido = o.road_sido AND r.road_sigungu = o.road_sigungu
 AND r.road_name = o.road_name AND r.road_main_no = o.road_main_no AND r.road_sub_no = o.road_sub_no,
LATERAL (SELECT coalesce(j.held, false) OR f.served_form IS NOT NULL AS lot_held,
                -- The words of a road address name a lot only where no building ever had that address.
                CASE WHEN o.jibun_pnu IS NOT NULL OR (t.lots IS NULL AND r.road_name IS NULL)
                     THEN coalesce(f.served_form, j.jibun_pnu) END AS jibun,
                jibun IS NOT NULL AND lot_held AS jibun_ok,
                -- Second to the titles: where they name no lot or one the served edition no longer holds, and
                -- where they name several and the official one is among them. Otherwise two sources that
                -- disagree place nothing.
                CASE WHEN r.lot IS NULL OR o.jibun_pnu IS NOT NULL THEN NULL
                     WHEN t.lots IS NULL OR (len(t.lots) = 1 AND NOT t.served) THEN 'road_address_official'
                     WHEN len(t.lots) > 1 AND list_contains(t.lots, r.lot) THEN 'road_address_representative' END AS official,
                -- Words that are a road address and a lot alike and name a parcel each: which is meant is not told.
                coalesce(lot_held AND o.road_lot <> CASE WHEN official IS NOT NULL THEN r.lot WHEN len(t.lots) = 1 THEN t.lots[1] END, false) AS two_parcels,
                CASE WHEN NOT two_parcels THEN official END AS official_basis,
                coalesce(len(t.lots) = 1, false) AND official IS NULL AND NOT two_parcels AS road_ok) x;

-- placed_items: the code path's grade names its basis; the address's reason replaces the code path's
-- only where the provider gave no code and the address said something (not "no address", "unparsed").
CREATE OR REPLACE TEMP TABLE place_result AS
SELECT c._row,
       coalesce(c.pnu, a.pnu) AS pnu,
       coalesce(CASE WHEN c.pnu IS NOT NULL THEN
                  CASE c.grade WHEN 'code_exact' THEN 'legal_dong_code'
                               WHEN 'code_superseded' THEN 'legal_dong_code_superseded'
                               WHEN 'code_served_edition' THEN 'legal_dong_code_served_edition' END END,
                a.pnu_basis) AS pnu_basis,
       CASE WHEN coalesce(c.pnu, a.pnu) IS NOT NULL THEN NULL
            WHEN a.reason IS NOT NULL AND a.reason NOT IN ('no_address', 'unparsed')
                 AND c.pnu_unresolved_reason = 'no_source_code' THEN a.reason
            ELSE c.pnu_unresolved_reason END AS pnu_unresolved_reason,
       a.register_pnu
FROM place_code_result c LEFT JOIN place_address_result a ON a._row = c._row;
