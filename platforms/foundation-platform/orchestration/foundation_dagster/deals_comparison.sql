-- 실거래 한 시도를 옛 규칙과 새 규칙으로 놓아 보고, 달라진 거래를 까닭별로 세는 물음들(deals_comparison.py). 답을 읽은 뒤 함께 지운다.
-- `--!` 다음은 걸음이나 조각의 이름, `--=` 다음은 그 걸음의 답이다. 답에는 수와 까닭만 있다. `@이름@` 은 묻는 쪽이 채운다.
--! names
CREATE OR REPLACE MACRO rt_address_key(a) AS trim(regexp_replace(regexp_replace(regexp_replace( replace(replace(coalesce(a, ''), '（', '('), '）', ')'), '[\s\pZ]*\([\s\pZ]*', '(', 'g'), '[\s\pZ]+\)', ')', 'g'), '[\s\pZ]+', ' ', 'g'));
CREATE TABLE code_names AS SELECT region_cd, full_name, status FROM lakehouse.silver.legal_dong_code
  WHERE snapshot_date = (SELECT max(snapshot_date) FROM lakehouse.silver.legal_dong_code);
CREATE TABLE code_current AS SELECT * FROM lakehouse.silver.legal_dong_code_current;
CREATE TABLE crosswalk AS SELECT code AS old_code, current_code FROM code_current WHERE status = 'current' AND hops > 0;
CREATE TABLE ambiguous AS SELECT code AS amb_code FROM code_current WHERE status IN ('split', 'cycle');
CREATE TABLE served_forms AS
WITH codes AS (SELECT old_code AS code FROM crosswalk UNION SELECT current_code FROM crosswalk),
currents AS (SELECT c.code, coalesce(r.current_code, c.code) AS current_code FROM codes c LEFT JOIN crosswalk r ON r.old_code = c.code)
SELECT code AS _code10, code AS _form10, 1 AS _rank FROM currents WHERE current_code <> code
UNION ALL SELECT c.code, r.old_code, 2 FROM currents c JOIN crosswalk r ON r.current_code = c.current_code WHERE r.old_code <> c.code;
CREATE TABLE address_codes AS
WITH named AS (
  SELECT region_cd AS code, rt_address_key(full_name) AS name, coalesce(status, '') <> '존재' AS ended
  FROM code_names WHERE regexp_full_match(region_cd, '[0-9]{10}')
),
leaves AS (
  SELECT * FROM named WHERE substr(code, 6) <> '00000'
    AND NOT (substr(code, 9) = '00' AND substr(code, 1, 8) IN (SELECT substr(code, 1, 8) FROM named WHERE substr(code, 9) <> '00'))
),
best AS (
  SELECT name, min(code) AS code, count(DISTINCT code) AS codes FROM leaves GROUP BY name, ended
  QUALIFY row_number() OVER (PARTITION BY name ORDER BY ended) = 1
)
SELECT name AS _address, code AS source_legal_dong, CASE WHEN amb_code IS NULL THEN coalesce(current_code, code) END AS legal_dong
FROM best LEFT JOIN crosswalk ON old_code = code LEFT JOIN ambiguous ON amb_code = code WHERE codes = 1;
CREATE TABLE dongs AS
WITH RECURSIVE links AS (
  SELECT DISTINCT substr(pnu, 1, 10) AS a, substr(place_unit, 1, 10) AS b FROM lakehouse.gold.place_number
  WHERE substr(pnu, 1, 10) <> substr(place_unit, 1, 10)
  UNION SELECT old_code, current_code FROM crosswalk
),
ways AS MATERIALIZED (SELECT a, b FROM links UNION SELECT b, a FROM links),
reached(code) AS (
  SELECT DISTINCT region_cd FROM code_names WHERE starts_with(region_cd, '@sido@')
  UNION SELECT b FROM reached JOIN ways ON a = code
)
SELECT code FROM reached;
--=
SELECT code FROM dongs ORDER BY code

--! inputs
CREATE TABLE numbers AS SELECT pnu, place_id, place_unit FROM (SELECT *, rank() OVER (PARTITION BY pnu ORDER BY version_seq DESC NULLS LAST) AS foundation_current_rank
  FROM lakehouse.gold.place_number WHERE @pnu@)
  WHERE foundation_current_rank = 1 AND (row_state IS NULL OR row_state <> 'removed');
CREATE TABLE places AS SELECT place_id, current_code AS pnu FROM (SELECT place_id, status, current_code FROM (SELECT *, rank() OVER (PARTITION BY unit, scope, place_id ORDER BY version_seq DESC NULLS LAST) AS foundation_current_rank
  FROM lakehouse.gold.place_id_registry WHERE unit = 'parcel' AND scope IN @scopes@)
  WHERE foundation_current_rank = 1 AND (row_state IS NULL OR row_state <> 'removed'))
  WHERE status = 'current' AND current_code IS NOT NULL AND place_id IN (SELECT place_id FROM numbers);
CREATE TEMP TABLE addresses AS SELECT a.address_raw FROM (SELECT DISTINCT address_raw FROM lakehouse.silver.real_transaction) a
  JOIN address_codes c ON c._address = rt_address_key(a.address_raw) WHERE c.source_legal_dong IN @dongs@ OR c.legal_dong IN @dongs@;
CREATE TABLE deals_raw AS SELECT dataset_slug, deal_ym, row_key, deal_date, deal_amount_10k_krw, deposit_10k_krw, monthly_rent_10k_krw, rent_kind, address_raw, jibun_raw, bonbun, bubun, building_type, building_use, building_name, building_area_m2, building_area_kind, land_area_m2, land_area_kind, floor, build_year, land_use, jimok, share_dealing_type, dealing_gbn, cancelled, cancel_date FROM (SELECT *, rank() OVER (PARTITION BY dataset_slug, deal_ym, row_key ORDER BY source_snapshot_id DESC NULLS LAST, ingested_at_utc DESC NULLS LAST) AS foundation_current_rank
  FROM lakehouse.silver.real_transaction WHERE address_raw IN (SELECT address_raw FROM addresses))
  WHERE foundation_current_rank = 1 AND (row_state IS NULL OR row_state <> 'removed');
CREATE TABLE land AS SELECT pnu, land_category, area_m2, zone_name_1, data_reference_date FROM (SELECT *, rank() OVER (PARTITION BY pnu ORDER BY source_snapshot_id DESC NULLS LAST, ingested_at_utc DESC NULLS LAST) AS foundation_current_rank
  FROM lakehouse.silver.land_characteristic WHERE @pnu@)
  WHERE foundation_current_rank = 1 AND (row_state IS NULL OR row_state <> 'removed');
CREATE TABLE titles AS SELECT pnu, approval_year, approval_date_raw, floor_area_m2 FROM (SELECT pnu, approval_year, approval_date_raw, floor_area_m2, main_or_annex_kind FROM (SELECT *, rank() OVER (PARTITION BY mgm_bldrgst_pk ORDER BY valid_from_utc DESC NULLS LAST, ingested_at_utc DESC NULLS LAST) AS foundation_current_rank
  FROM lakehouse.silver.building_register_title WHERE @pnu@)
  WHERE foundation_current_rank = 1 AND (row_state IS NULL OR row_state <> 'removed'))
  WHERE main_or_annex_kind = 'main';
CREATE TABLE land_history AS SELECT pnu, land_category, area_m2, moved_at, erased_at FROM (SELECT *, rank() OVER (PARTITION BY pnu, transfer_history_seq ORDER BY source_snapshot_id DESC NULLS LAST, ingested_at_utc DESC NULLS LAST) AS foundation_current_rank
  FROM lakehouse.silver.land_transfer_history WHERE @pnu@)
  WHERE foundation_current_rank = 1 AND (row_state IS NULL OR row_state <> 'removed');
CREATE TABLE sub_parcels AS SELECT mgmt_key, pnu, sub_pnu FROM (SELECT *, rank() OVER (PARTITION BY mgmt_key ORDER BY vintage DESC NULLS LAST, ingested_at_utc DESC NULLS LAST) AS foundation_current_rank
  FROM lakehouse.silver.building_register_sub_parcel WHERE @pnu@)
  WHERE foundation_current_rank = 1 AND (row_state IS NULL OR row_state <> 'removed');
CREATE TABLE permits AS SELECT mgmt_key, pnu, cmplx_nm FROM (SELECT *, rank() OVER (PARTITION BY mgmt_key ORDER BY vintage DESC NULLS LAST, ingested_at_utc DESC NULLS LAST) AS foundation_current_rank
  FROM lakehouse.silver.housing_permit_act_outline WHERE @pnu@)
  WHERE foundation_current_rank = 1 AND (row_state IS NULL OR row_state <> 'removed');
CREATE TABLE ownership AS SELECT pnu, ownership_changed_on, ownership_change_reason, max(data_reference_date) AS data_reference_date
  FROM lakehouse.silver.land_ownership WHERE ownership_changed_on IS NOT NULL AND @pnu@ GROUP BY ALL;
CREATE TABLE lineage AS SELECT predecessor_pnu, successor_pnu, relation, grade, evidence_kind, evidence_ref FROM lakehouse.silver.parcel_lineage l LEFT JOIN (
SELECT m.from_snapshot_id, m.to_snapshot_id, m.sido, m.derivation_run_id AS run_id FROM lakehouse.silver.parcel_lineage_run m LEFT JOIN (
SELECT from_snapshot_id, to_snapshot_id, substr(successor_pnu, 1, 2) AS sido, derivation_run_id, count(*) AS held_rows FROM lakehouse.silver.parcel_lineage GROUP BY ALL) h
ON h.from_snapshot_id = m.from_snapshot_id AND h.to_snapshot_id = m.to_snapshot_id AND h.sido = m.sido AND h.derivation_run_id = m.derivation_run_id
WHERE coalesce(h.held_rows, 0) >= m.row_count
QUALIFY row_number() OVER (PARTITION BY m.from_snapshot_id, m.to_snapshot_id, m.sido ORDER BY m.derived_at_utc DESC, m.marker_id DESC) = 1) latest
ON latest.from_snapshot_id = l.from_snapshot_id AND latest.to_snapshot_id = l.to_snapshot_id AND latest.sido = substr(l.successor_pnu, 1, 2)
WHERE (coalesce(l.evidence_kind, '') = 'steward' OR l.derivation_run_id = latest.run_id)
AND (substr(l.predecessor_pnu, 1, 10) IN @dongs@ OR substr(l.successor_pnu, 1, 10) IN @dongs@);
CREATE TABLE by_code AS
        WITH forms AS (SELECT coalesce(x.current_code, c.code) AS now, c.code FROM (SELECT DISTINCT substr(pnu, 1, 10) AS code FROM places UNION SELECT old_code FROM crosswalk UNION SELECT current_code FROM crosswalk) c
                       LEFT JOIN crosswalk x ON x.old_code = c.code),
        other AS (SELECT f.code || substr(p.pnu, 11) AS pnu, p.place_id, p.pnu AS shown_pnu FROM places p JOIN forms o ON o.code = substr(p.pnu, 1, 10) JOIN forms f ON f.now = o.now AND f.code <> o.code)
        SELECT place_id, pnu, pnu AS shown_pnu FROM places
        UNION ALL SELECT any_value(place_id), pnu, any_value(shown_pnu) FROM other WHERE pnu NOT IN (SELECT pnu FROM places) GROUP BY pnu HAVING count(DISTINCT place_id) = 1;
CREATE OR REPLACE TEMP TABLE other_codes AS WITH former AS (SELECT code AS old_code, current_code, hops FROM code_current WHERE status = 'current' AND hops > 0 QUALIFY count(*) OVER (PARTITION BY current_code ORDER BY hops) = hops), dong AS (SELECT old_code AS code, current_code, hops FROM former UNION ALL SELECT DISTINCT current_code, current_code, 0 FROM former), known AS (SELECT code AS held, current_code, hops AS held_hops FROM dong WHERE code IN (SELECT DISTINCT substr(pnu, 1, 10) FROM numbers)) SELECT code, held FROM dong JOIN known USING (current_code) WHERE hops > held_hops OR code NOT IN (SELECT held FROM known); CREATE OR REPLACE TEMP VIEW other_numbers AS SELECT o.pnu, o.place_id, o.place_unit FROM (SELECT c.code || substr(n.pnu, 11, 9) AS pnu, n.place_id, n.place_unit FROM numbers n JOIN (SELECT code, held FROM other_codes QUALIFY count(*) OVER (PARTITION BY code) = 1) c ON c.held = substr(n.pnu, 1, 10)) o ANTI JOIN (SELECT pnu FROM numbers WHERE substr(pnu, 1, 10) IN (SELECT code FROM (SELECT code, held FROM other_codes QUALIFY count(*) OVER (PARTITION BY code) = 1))) own ON own.pnu = o.pnu UNION ALL SELECT pnu, min(place_id), min(place_unit) FROM (SELECT o.pnu, o.place_id, o.place_unit FROM (SELECT c.code || substr(n.pnu, 11, 9) AS pnu, n.place_id, n.place_unit FROM numbers n JOIN (SELECT code, held FROM other_codes QUALIFY count(*) OVER (PARTITION BY code) > 1) c ON c.held = substr(n.pnu, 1, 10)) o ANTI JOIN (SELECT pnu FROM numbers WHERE substr(pnu, 1, 10) IN (SELECT code FROM (SELECT code, held FROM other_codes QUALIFY count(*) OVER (PARTITION BY code) > 1))) own ON own.pnu = o.pnu) GROUP BY pnu HAVING min(place_id) = max(place_id);
CREATE OR REPLACE TEMP VIEW door AS SELECT n.pnu, n.place_id, n.place_unit, s.pnu AS shown_pnu FROM (FROM numbers UNION ALL FROM other_numbers) n JOIN places s USING (place_id);
CREATE TABLE doored AS SELECT pnu, place_id, shown_pnu FROM door;
CREATE TABLE whole_dongs AS SELECT DISTINCT code FROM other_codes;
CREATE TABLE served AS SELECT place_id, substr(pnu, 1, 10) AS place_unit, pnu FROM places;
CREATE TEMP TABLE other_names AS SELECT n.pnu, n.place_id FROM numbers n JOIN places p USING (place_id) WHERE n.pnu <> p.pnu
  UNION SELECT x.old_code || substr(p.pnu, 11), p.place_id FROM places p JOIN crosswalk x ON x.current_code = substr(p.pnu, 1, 10);
CREATE TABLE twice_written AS
WITH both_numbers AS (SELECT DISTINCT place_id FROM other_names JOIN (
  SELECT pnu FROM land_history UNION SELECT pnu FROM land UNION SELECT pnu FROM ownership UNION SELECT pnu FROM titles
  UNION SELECT pnu FROM sub_parcels UNION SELECT sub_pnu FROM sub_parcels) USING (pnu))
SELECT place_id AS lot FROM both_numbers UNION SELECT p.pnu FROM both_numbers JOIN places p USING (place_id)
UNION SELECT n.pnu FROM both_numbers JOIN numbers n USING (place_id) UNION SELECT o.pnu FROM both_numbers JOIN other_names o USING (place_id);
--=
SELECT (SELECT count(*) FROM numbers) AS numbers, (SELECT count(*) FROM places) AS places, (SELECT count(*) FROM deals_raw) AS deals_raw, (SELECT count(*) FROM land) AS land, (SELECT count(*) FROM titles) AS titles, (SELECT count(*) FROM land_history) AS land_history, (SELECT count(*) FROM sub_parcels) AS sub_parcels, (SELECT count(*) FROM permits) AS permits, (SELECT count(*) FROM ownership) AS ownership, (SELECT count(*) FROM lineage) AS lineage,
  (SELECT count(*) FROM lineage WHERE evidence_kind = 'steward') AS steward, (SELECT count(*) FROM deals_raw WHERE contains(coalesce(jibun_raw, ''), '*')) AS masked

--! lots old
CREATE SCHEMA kept.@side@;
SET search_path = 'kept.@side@,kept.main';
CREATE TABLE parcels AS SELECT DISTINCT pnu FROM places;
CREATE TABLE land AS FROM kept.main.land;
CREATE TABLE titles AS FROM kept.main.titles;
CREATE TABLE ownership AS FROM kept.main.ownership;
CREATE TABLE land_history AS FROM kept.main.land_history;
CREATE OR REPLACE TEMP TABLE rt_served_pnus AS SELECT DISTINCT pnu FROM parcels WHERE pnu IS NOT NULL;
CREATE OR REPLACE TEMP TABLE rt_carried AS
SELECT t.pnu AS src, min(f._form10 || substr(t.pnu, 11)) AS dst
FROM (SELECT DISTINCT pnu FROM land WHERE pnu IS NOT NULL) t
JOIN served_forms f ON f._code10 = substr(t.pnu, 1, 10)
JOIN rt_served_pnus s ON s.pnu = f._form10 || substr(t.pnu, 11)
WHERE t.pnu NOT IN (SELECT pnu FROM rt_served_pnus)
GROUP BY t.pnu HAVING count(DISTINCT f._form10) = 1;
DELETE FROM rt_carried WHERE dst IN (SELECT pnu FROM land WHERE pnu IS NOT NULL)
  OR dst IN (SELECT dst FROM rt_carried GROUP BY dst HAVING count(*) > 1);
UPDATE land SET pnu = c.dst FROM rt_carried c WHERE land.pnu = c.src;
CREATE OR REPLACE TEMP TABLE rt_served_pnus AS SELECT DISTINCT pnu FROM parcels WHERE pnu IS NOT NULL;
CREATE OR REPLACE TEMP TABLE rt_carried AS
SELECT t.pnu AS src, min(f._form10 || substr(t.pnu, 11)) AS dst
FROM (SELECT DISTINCT pnu FROM titles WHERE pnu IS NOT NULL) t
JOIN served_forms f ON f._code10 = substr(t.pnu, 1, 10)
JOIN rt_served_pnus s ON s.pnu = f._form10 || substr(t.pnu, 11)
WHERE t.pnu NOT IN (SELECT pnu FROM rt_served_pnus)
GROUP BY t.pnu HAVING count(DISTINCT f._form10) = 1;
DELETE FROM rt_carried WHERE dst IN (SELECT pnu FROM titles WHERE pnu IS NOT NULL)
  OR dst IN (SELECT dst FROM rt_carried GROUP BY dst HAVING count(*) > 1);
UPDATE titles SET pnu = c.dst FROM rt_carried c WHERE titles.pnu = c.src;
CREATE OR REPLACE TEMP TABLE rt_served_pnus AS SELECT DISTINCT pnu FROM parcels WHERE pnu IS NOT NULL;
CREATE OR REPLACE TEMP TABLE rt_carried AS
SELECT t.pnu AS src, min(f._form10 || substr(t.pnu, 11)) AS dst
FROM (SELECT DISTINCT pnu FROM ownership WHERE pnu IS NOT NULL) t
JOIN served_forms f ON f._code10 = substr(t.pnu, 1, 10)
JOIN rt_served_pnus s ON s.pnu = f._form10 || substr(t.pnu, 11)
WHERE t.pnu NOT IN (SELECT pnu FROM rt_served_pnus)
GROUP BY t.pnu HAVING count(DISTINCT f._form10) = 1;
DELETE FROM rt_carried WHERE dst IN (SELECT pnu FROM ownership WHERE pnu IS NOT NULL)
  OR dst IN (SELECT dst FROM rt_carried GROUP BY dst HAVING count(*) > 1);
UPDATE ownership SET pnu = c.dst FROM rt_carried c WHERE ownership.pnu = c.src;
CREATE OR REPLACE TEMP TABLE rt_served_pnus AS SELECT DISTINCT pnu FROM parcels WHERE pnu IS NOT NULL;
CREATE OR REPLACE TEMP TABLE rt_carried AS
SELECT t.pnu AS src, min(f._form10 || substr(t.pnu, 11)) AS dst
FROM (SELECT DISTINCT pnu FROM land_history WHERE pnu IS NOT NULL) t
JOIN served_forms f ON f._code10 = substr(t.pnu, 1, 10)
JOIN rt_served_pnus s ON s.pnu = f._form10 || substr(t.pnu, 11)
WHERE t.pnu NOT IN (SELECT pnu FROM rt_served_pnus)
GROUP BY t.pnu HAVING count(DISTINCT f._form10) = 1;
DELETE FROM rt_carried WHERE dst IN (SELECT pnu FROM land_history WHERE pnu IS NOT NULL)
  OR dst IN (SELECT dst FROM rt_carried GROUP BY dst HAVING count(*) > 1);
UPDATE land_history SET pnu = c.dst FROM rt_carried c WHERE land_history.pnu = c.src;
CREATE TABLE reached AS
WITH RECURSIVE said AS (
  SELECT DISTINCT coalesce(predecessor_pnu, '') AS p, successor_pnu AS s, coalesce(relation, '') AS relation,
         list_position(['official', 'inferred', 'code_derived', 'evidence_strong', 'evidence_weak', 'needs_review', 'pending'], coalesce(grade, '')) AS grade,
         coalesce(evidence_kind, '') = 'same_lot_paired_dong' AND coalesce(predecessor_pnu, '') <> '' AS paired,
         CASE WHEN starts_with(coalesce(evidence_ref, ''), 'steward:') THEN 0 WHEN starts_with(coalesce(evidence_ref, ''), 'official:') THEN 1 WHEN starts_with(coalesce(evidence_ref, ''), 'derived:code-go-kr:date+name:') THEN 2 WHEN starts_with(coalesce(evidence_ref, ''), 'derived:parcel-jibun:') THEN 3 WHEN starts_with(coalesce(evidence_ref, ''), 'derived:children') THEN 4 ELSE 5 END AS rank
  FROM lineage
),
ranked AS (SELECT * FROM said QUALIFY NOT paired OR rank = min(rank) FILTER (WHERE paired) OVER (PARTITION BY p)),
links AS (
  SELECT p, s, min(grade) AS grade, arg_min(relation, (grade, relation)) AS relation
  FROM ranked WHERE p <> '' AND p <> s GROUP BY p, s
),
own_line AS (
  SELECT * FROM links
  QUALIFY NOT bool_or(relation = 'code_change' AND grade <= 2) OVER (PARTITION BY s) OR (relation = 'code_change' AND grade <= 2)
),
back AS MATERIALIZED (
  SELECT s, min(p) AS p, min(grade) AS grade FROM own_line GROUP BY s
  HAVING count(*) = 1 AND bool_and(relation IN ('code_change', 'registration_conversion', 'jibun_change', 'parcel_number_change') AND grade <= 5)
),
walked AS (
  SELECT s AS successor_pnu, p AS source_pnu, 1 AS hop, grade AS weakest, [s, p] AS seen FROM back
  UNION ALL
  SELECT w.successor_pnu, b.p, w.hop + 1, greatest(w.weakest, b.grade), list_append(w.seen, b.p)
  FROM walked w JOIN back b ON b.s = w.source_pnu WHERE w.hop < 8 AND NOT list_contains(w.seen, b.p)
)
SELECT successor_pnu, source_pnu, hop, 'lineage:' || ['official', 'inferred', 'code_derived', 'evidence_strong', 'evidence_weak', 'needs_review', 'pending'][weakest] AS path FROM walked;
CREATE OR REPLACE TABLE score_versions AS
WITH hist AS (
  SELECT pnu, land_category, area_m2, TRY_CAST(moved_at AS DATE) AS valid_from,
         coalesce(TRY_CAST(nullif(erased_at, '9999-12-31') AS DATE), DATE '9999-12-31') AS valid_to,
         true AS from_history
  FROM land_history WHERE pnu IS NOT NULL AND area_m2 IS NOT NULL AND TRY_CAST(moved_at AS DATE) IS NOT NULL
),
bare AS (
  SELECT pnu, land_category, area_m2, DATE '0001-01-01' AS valid_from, DATE '9999-12-31' AS valid_to,
         false AS from_history
  FROM land WHERE pnu IS NOT NULL AND pnu NOT IN (SELECT pnu FROM hist)
)
SELECT v.pnu, v.land_category AS jimok, TRY_CAST(v.area_m2 AS @area@) AS area, v.valid_from, v.valid_to, v.from_history,
       z.zone_name_1 AS zone, TRY_CAST(z.data_reference_date AS DATE) AS zone_as_of,
       coalesce(x.current_code, substr(v.pnu, 1, 10)) AS dong, substr(v.pnu, 11, 1) AS mtn,
       TRY_CAST(substr(v.pnu, 12, 4) AS INTEGER) AS bon
FROM (
  SELECT pnu, land_category, area_m2, valid_from, from_history,
         least(valid_to, coalesce(lead(valid_from) OVER (PARTITION BY pnu ORDER BY valid_from),
                                  DATE '9999-12-31')) AS valid_to
  FROM (SELECT * FROM hist UNION ALL BY NAME SELECT * FROM bare)
  QUALIFY row_number() OVER (PARTITION BY pnu, valid_from ORDER BY valid_to DESC, area_m2, land_category) = 1
) v
LEFT JOIN (SELECT pnu, any_value(zone_name_1) AS zone_name_1, max(data_reference_date) AS data_reference_date
           FROM land GROUP BY pnu) z ON z.pnu = v.pnu
LEFT JOIN crosswalk x ON x.old_code = substr(v.pnu, 1, 10)
WHERE v.valid_from < v.valid_to;
CREATE OR REPLACE TABLE score_sold AS
  SELECT pnu, list(DISTINCT TRY_CAST(ownership_changed_on AS DATE)) AS sold_on FROM ownership
  WHERE ownership_change_reason IN ('소유권이전') AND TRY_CAST(ownership_changed_on AS DATE) IS NOT NULL
  GROUP BY pnu;
CREATE OR REPLACE TABLE score_owner_changed AS
  SELECT pnu, max(TRY_CAST(ownership_changed_on AS DATE)) AS last_change,
         max(TRY_CAST(data_reference_date AS DATE)) AS known_until
  FROM ownership GROUP BY pnu;
CREATE OR REPLACE TABLE score_titles AS
  SELECT pnu, list(DISTINCT TRY_CAST(approval_year AS INTEGER)) AS years, list(TRY_CAST(floor_area_m2 AS @area@)) AS floors,
         sum(TRY_CAST(floor_area_m2 AS @area@)) AS floor_sum
  FROM titles WHERE pnu IS NOT NULL GROUP BY pnu;
CREATE OR REPLACE TEMP TABLE score_days AS
  SELECT * FROM (
    SELECT DISTINCT s.pnu, v.dong, v.mtn, unnest(s.sold_on) AS day
    FROM score_sold s JOIN (SELECT DISTINCT pnu, dong, mtn FROM score_versions) v USING (pnu))
  QUALIFY count(*) OVER (PARTITION BY dong, mtn, day) BETWEEN 2 AND 6;
CREATE OR REPLACE TEMP TABLE score_sites AS
WITH members AS (
  SELECT mgmt_key, pnu AS member FROM sub_parcels WHERE pnu IS NOT NULL
  UNION SELECT mgmt_key, sub_pnu FROM sub_parcels WHERE sub_pnu IS NOT NULL
)
SELECT DISTINCT list_sort(list(DISTINCT member)) AS lots FROM members GROUP BY mgmt_key
HAVING count(DISTINCT member) >= 2 AND count(DISTINCT substr(member, 1, 11)) = 1;
CREATE OR REPLACE TABLE score_candidates AS
WITH singles AS (
  SELECT v.pnu || '#' || CAST(v.valid_from AS VARCHAR) AS candidate, [v.pnu] AS lots, v.dong, v.mtn,
         v.bon, v.bon AS bon_max, v.area, v.zone, v.jimok, s.sold_on, v.valid_from, v.valid_to,
         CASE WHEN v.from_history THEN v.valid_from END AS area_as_of, v.zone_as_of,
         t.years, t.floors, t.floor_sum
  FROM score_versions v LEFT JOIN score_sold s USING (pnu) LEFT JOIN score_titles t USING (pnu)
),
sets AS (
  SELECT a.dong, a.mtn, a.day, [a.pnu, b.pnu] AS lots FROM score_days a JOIN score_days b
    ON a.dong = b.dong AND a.mtn = b.mtn AND a.day = b.day AND a.pnu < b.pnu
  UNION ALL
  SELECT a.dong, a.mtn, a.day, [a.pnu, b.pnu, c.pnu] FROM score_days a
    JOIN score_days b ON a.dong = b.dong AND a.mtn = b.mtn AND a.day = b.day AND a.pnu < b.pnu
    JOIN score_days c ON a.dong = c.dong AND a.mtn = c.mtn AND a.day = c.day AND b.pnu < c.pnu
),
members AS (SELECT s.*, unnest(s.lots) AS pnu FROM sets s),
dated AS (
  SELECT m.*, v.area, v.zone, v.jimok, v.bon, v.zone_as_of, v.from_history, v.valid_from AS _from,
         t.years, t.floors, t.floor_sum
  FROM members m JOIN score_versions v ON v.pnu = m.pnu AND v.valid_from <= m.day AND m.day < v.valid_to
  LEFT JOIN score_titles t ON t.pnu = m.pnu
),
bundles AS (
  SELECT array_to_string(lots, '+') || '@' || CAST(day AS VARCHAR) AS candidate, lots, dong, mtn,
         min(bon) AS bon, max(bon) AS bon_max, sum(area) AS area,
         CASE WHEN count(DISTINCT zone) = 1 THEN min(zone) END AS zone,
         CASE WHEN count(DISTINCT jimok) = 1 THEN min(jimok) END AS jimok, [day] AS sold_on,
         CAST(day - INTERVAL 365 DAY AS DATE) AS valid_from, CAST(day + INTERVAL 1 DAY AS DATE) AS valid_to,
         max(_from) FILTER (WHERE from_history) AS area_as_of, min(zone_as_of) AS zone_as_of,
         flatten(list(coalesce(years, []))) AS years, flatten(list(coalesce(floors, []))) AS floors,
         sum(floor_sum) AS floor_sum
  FROM dated GROUP BY dong, mtn, day, lots HAVING count(*) = len(lots)
),
site_members AS (SELECT lots, unnest(lots) AS pnu FROM score_sites),
site_spans AS (
  SELECT lots, b, coalesce(lead(b) OVER (PARTITION BY lots ORDER BY b), DATE '9999-12-31') AS e
  FROM (SELECT DISTINCT m.lots, v.valid_from AS b FROM site_members m JOIN score_versions v USING (pnu))
),
site_held AS (
  SELECT s.lots, s.b, s.e, v.dong, v.mtn, v.bon, v.area, v.zone, v.jimok, v.zone_as_of, v.from_history,
         v.valid_from AS _from, t.years, t.floors, t.floor_sum
  FROM site_spans s JOIN site_members m ON m.lots = s.lots
  JOIN score_versions v ON v.pnu = m.pnu AND v.valid_from <= s.b AND s.b < v.valid_to
  LEFT JOIN score_titles t ON t.pnu = m.pnu
),
site_sold AS (
  SELECT lots, list(day ORDER BY day) AS sold_on FROM (
    SELECT m.lots, d.day FROM site_members m
    JOIN (SELECT pnu, unnest(sold_on) AS day FROM score_sold) d USING (pnu)
    GROUP BY m.lots, d.day HAVING count(DISTINCT m.pnu) = len(m.lots))
  GROUP BY lots
),
sites AS (
  SELECT array_to_string(h.lots, '+') || '@s' || CAST(h.b AS VARCHAR) AS candidate, h.lots,
         min(h.dong) AS dong, min(h.mtn) AS mtn, min(h.bon) AS bon, max(h.bon) AS bon_max, sum(h.area) AS area,
         CASE WHEN count(DISTINCT h.zone) = 1 THEN min(h.zone) END AS zone,
         CASE WHEN count(DISTINCT h.jimok) = 1 THEN min(h.jimok) END AS jimok,
         any_value(o.sold_on) AS sold_on, h.b AS valid_from, h.e AS valid_to,
         max(h._from) FILTER (WHERE h.from_history) AS area_as_of, min(h.zone_as_of) AS zone_as_of,
         flatten(list(coalesce(h.years, []))) AS years, flatten(list(coalesce(h.floors, []))) AS floors,
         sum(h.floor_sum) AS floor_sum
  FROM site_held h LEFT JOIN site_sold o ON o.lots = h.lots
  GROUP BY h.lots, h.b, h.e HAVING count(*) = len(h.lots) AND count(DISTINCT h.dong) = 1
)
SELECT *, (SELECT max(d) FROM (SELECT unnest(sold_on) AS d FROM score_sold)) AS owner_file_end,
       CAST(floor(bon / 10) AS INTEGER) AS _bin
FROM (SELECT * FROM singles
      UNION ALL BY NAME SELECT b.* FROM bundles b ANTI JOIN score_sites s ON s.lots = b.lots
      UNION ALL BY NAME SELECT * FROM sites)
WHERE bon IS NOT NULL;
--=
SELECT (SELECT count(*) FROM score_versions) AS score_versions, (SELECT count(*) FROM score_candidates) AS score_candidates

--! lots day
CREATE SCHEMA kept.@side@;
SET search_path = '@path@';
CREATE OR REPLACE TABLE score_versions AS
WITH hist AS (
  SELECT pnu, land_category, area_m2, TRY_CAST(moved_at AS DATE) AS valid_from,
         coalesce(TRY_CAST(nullif(erased_at, '9999-12-31') AS DATE), DATE '9999-12-31') AS valid_to,
         true AS from_history
  FROM land_history WHERE pnu IS NOT NULL AND area_m2 IS NOT NULL AND TRY_CAST(moved_at AS DATE) IS NOT NULL
),
bare AS (
  SELECT pnu, land_category, area_m2, DATE '0001-01-01' AS valid_from, DATE '9999-12-31' AS valid_to,
         false AS from_history
  FROM land WHERE pnu IS NOT NULL AND pnu NOT IN (SELECT pnu FROM hist)
)
SELECT v.pnu, v.land_category AS jimok, TRY_CAST(v.area_m2 AS @area@) AS area, v.valid_from, v.valid_to, v.from_history,
       z.zone_name_1 AS zone, TRY_CAST(z.data_reference_date AS DATE) AS zone_as_of,
       coalesce(x.current_code, substr(v.pnu, 1, 10)) AS dong, substr(v.pnu, 11, 1) AS mtn,
       TRY_CAST(substr(v.pnu, 12, 4) AS INTEGER) AS bon
FROM (
  SELECT pnu, land_category, area_m2, valid_from, from_history,
         least(valid_to, coalesce(lead(valid_from) OVER (PARTITION BY pnu ORDER BY valid_from),
                                  DATE '9999-12-31')) AS valid_to
  FROM (SELECT * FROM (SELECT * FROM hist UNION ALL BY NAME SELECT * FROM bare)
        QUALIFY row_number() OVER (PARTITION BY pnu, valid_from ORDER BY valid_to DESC, area_m2, land_category) = 1)
) v
LEFT JOIN (SELECT pnu, any_value(zone_name_1) AS zone_name_1, max(data_reference_date) AS data_reference_date
           FROM land GROUP BY pnu) z ON z.pnu = v.pnu
LEFT JOIN crosswalk x ON x.old_code = substr(v.pnu, 1, 10)
WHERE v.valid_from < v.valid_to;
CREATE OR REPLACE TABLE score_sold AS
  SELECT pnu, list(DISTINCT TRY_CAST(ownership_changed_on AS DATE)) AS sold_on FROM ownership
  WHERE ownership_change_reason IN ('소유권이전') AND TRY_CAST(ownership_changed_on AS DATE) IS NOT NULL
  GROUP BY pnu;
CREATE OR REPLACE TABLE score_owner_changed AS
  SELECT pnu, max(TRY_CAST(ownership_changed_on AS DATE)) AS last_change,
         max(TRY_CAST(data_reference_date AS DATE)) AS known_until
  FROM ownership GROUP BY pnu;
CREATE OR REPLACE TABLE score_titles AS
  SELECT pnu, list(DISTINCT TRY_CAST(approval_year AS INTEGER)) AS years, list(TRY_CAST(floor_area_m2 AS @area@)) AS floors,
         sum(TRY_CAST(floor_area_m2 AS @area@)) AS floor_sum
  FROM titles WHERE pnu IS NOT NULL GROUP BY pnu;
CREATE OR REPLACE TEMP TABLE score_days AS
  SELECT * FROM (
    SELECT DISTINCT s.pnu, v.dong, v.mtn, unnest(s.sold_on) AS day
    FROM score_sold s JOIN (SELECT DISTINCT pnu, dong, mtn FROM score_versions) v USING (pnu))
  QUALIFY count(*) OVER (PARTITION BY dong, mtn, day) BETWEEN 2 AND 6;
CREATE OR REPLACE TEMP TABLE score_sites AS
WITH members AS (
  SELECT mgmt_key, pnu AS member FROM sub_parcels WHERE pnu IS NOT NULL
  UNION SELECT mgmt_key, sub_pnu FROM sub_parcels WHERE sub_pnu IS NOT NULL
)
SELECT DISTINCT list_sort(list(DISTINCT member)) AS lots FROM members GROUP BY mgmt_key
HAVING count(DISTINCT member) >= 2 AND count(DISTINCT substr(member, 1, 11)) = 1;
CREATE OR REPLACE TABLE score_candidates AS
WITH singles AS (
  SELECT v.pnu || '#' || CAST(v.valid_from AS VARCHAR) AS candidate, [v.pnu] AS lots, v.dong, v.mtn,
         v.bon, v.bon AS bon_max, v.area, v.zone, v.jimok, s.sold_on, v.valid_from, v.valid_to,
         CASE WHEN v.from_history THEN v.valid_from END AS area_as_of, v.zone_as_of,
         t.years, t.floors, t.floor_sum
  FROM score_versions v LEFT JOIN score_sold s USING (pnu) LEFT JOIN score_titles t USING (pnu)
),
sets AS (
  SELECT a.dong, a.mtn, a.day, [a.pnu, b.pnu] AS lots FROM score_days a JOIN score_days b
    ON a.dong = b.dong AND a.mtn = b.mtn AND a.day = b.day AND a.pnu < b.pnu
  UNION ALL
  SELECT a.dong, a.mtn, a.day, [a.pnu, b.pnu, c.pnu] FROM score_days a
    JOIN score_days b ON a.dong = b.dong AND a.mtn = b.mtn AND a.day = b.day AND a.pnu < b.pnu
    JOIN score_days c ON a.dong = c.dong AND a.mtn = c.mtn AND a.day = c.day AND b.pnu < c.pnu
),
members AS (SELECT s.*, unnest(s.lots) AS pnu FROM sets s),
dated AS (
  SELECT m.*, v.area, v.zone, v.jimok, v.bon, v.zone_as_of, v.from_history, v.valid_from AS _from,
         t.years, t.floors, t.floor_sum
  FROM members m JOIN score_versions v ON v.pnu = m.pnu AND v.valid_from <= m.day AND m.day < v.valid_to
  LEFT JOIN score_titles t ON t.pnu = m.pnu
),
bundles AS (
  SELECT array_to_string(lots, '+') || '@' || CAST(day AS VARCHAR) AS candidate, lots, dong, mtn,
         min(bon) AS bon, max(bon) AS bon_max, sum(area) AS area,
         CASE WHEN count(DISTINCT zone) = 1 THEN min(zone) END AS zone,
         CASE WHEN count(DISTINCT jimok) = 1 THEN min(jimok) END AS jimok, [day] AS sold_on,
         CAST(day - INTERVAL 365 DAY AS DATE) AS valid_from, CAST(day + INTERVAL 1 DAY AS DATE) AS valid_to,
         max(_from) FILTER (WHERE from_history) AS area_as_of, min(zone_as_of) AS zone_as_of,
         flatten(list(coalesce(years, []))) AS years, flatten(list(coalesce(floors, []))) AS floors,
         sum(floor_sum) AS floor_sum
  FROM dated GROUP BY dong, mtn, day, lots HAVING count(*) = len(lots)
),
site_members AS (SELECT lots, unnest(lots) AS pnu FROM score_sites),
site_spans AS (
  SELECT lots, b, coalesce(lead(b) OVER (PARTITION BY lots ORDER BY b), DATE '9999-12-31') AS e
  FROM (SELECT DISTINCT m.lots, v.valid_from AS b FROM site_members m JOIN score_versions v USING (pnu))
),
site_held AS (
  SELECT s.lots, s.b, s.e, v.dong, v.mtn, v.bon, v.area, v.zone, v.jimok, v.zone_as_of, v.from_history,
         v.valid_from AS _from, t.years, t.floors, t.floor_sum
  FROM site_spans s JOIN site_members m ON m.lots = s.lots
  JOIN score_versions v ON v.pnu = m.pnu AND v.valid_from <= s.b AND s.b < v.valid_to
  LEFT JOIN score_titles t ON t.pnu = m.pnu
),
site_sold AS (
  SELECT lots, list(day ORDER BY day) AS sold_on FROM (
    SELECT m.lots, d.day FROM site_members m
    JOIN (SELECT pnu, unnest(sold_on) AS day FROM score_sold) d USING (pnu)
    GROUP BY m.lots, d.day HAVING count(DISTINCT m.pnu) = len(m.lots))
  GROUP BY lots
),
sites AS (
  SELECT array_to_string(h.lots, '+') || '@s' || CAST(h.b AS VARCHAR) AS candidate, h.lots,
         min(h.dong) AS dong, min(h.mtn) AS mtn, min(h.bon) AS bon, max(h.bon) AS bon_max, sum(h.area) AS area,
         CASE WHEN count(DISTINCT h.zone) = 1 THEN min(h.zone) END AS zone,
         CASE WHEN count(DISTINCT h.jimok) = 1 THEN min(h.jimok) END AS jimok,
         any_value(o.sold_on) AS sold_on, h.b AS valid_from, h.e AS valid_to,
         max(h._from) FILTER (WHERE h.from_history) AS area_as_of, min(h.zone_as_of) AS zone_as_of,
         flatten(list(coalesce(h.years, []))) AS years, flatten(list(coalesce(h.floors, []))) AS floors,
         sum(h.floor_sum) AS floor_sum
  FROM site_held h LEFT JOIN site_sold o ON o.lots = h.lots
  GROUP BY h.lots, h.b, h.e HAVING count(*) = len(h.lots) AND count(DISTINCT h.dong) = 1
)
SELECT *, (SELECT max(d) FROM (SELECT unnest(sold_on) AS d FROM score_sold)) AS owner_file_end,
       CAST(floor(bon / 10) AS INTEGER) AS _bin
FROM (SELECT * FROM singles
      UNION ALL BY NAME SELECT b.* FROM bundles b ANTI JOIN score_sites s ON s.lots = b.lots
      UNION ALL BY NAME SELECT * FROM sites)
WHERE bon IS NOT NULL;
--=
SELECT (SELECT count(*) FROM score_versions) AS score_versions, (SELECT count(*) FROM score_candidates) AS score_candidates

--! lots new
CREATE SCHEMA kept.@side@;
SET search_path = 'kept.@side@,kept.main';
CREATE TABLE place_numbers AS @numbers@;
CREATE OR REPLACE TABLE land AS
SELECT t.*, coalesce(n.place_id, coalesce(x.current_code, substr(t.pnu, 1, 10)) || substr(t.pnu, 11)) AS lot
FROM land t LEFT JOIN place_numbers n ON n.pnu = t.pnu
LEFT JOIN crosswalk x ON x.old_code = substr(t.pnu, 1, 10);
CREATE OR REPLACE TABLE titles AS
SELECT t.*, coalesce(n.place_id, coalesce(x.current_code, substr(t.pnu, 1, 10)) || substr(t.pnu, 11)) AS lot
FROM titles t LEFT JOIN place_numbers n ON n.pnu = t.pnu
LEFT JOIN crosswalk x ON x.old_code = substr(t.pnu, 1, 10);
CREATE OR REPLACE TABLE ownership AS
SELECT t.*, coalesce(n.place_id, coalesce(x.current_code, substr(t.pnu, 1, 10)) || substr(t.pnu, 11)) AS lot
FROM ownership t LEFT JOIN place_numbers n ON n.pnu = t.pnu
LEFT JOIN crosswalk x ON x.old_code = substr(t.pnu, 1, 10);
CREATE OR REPLACE TABLE land_history AS
SELECT t.*, coalesce(n.place_id, coalesce(x.current_code, substr(t.pnu, 1, 10)) || substr(t.pnu, 11)) AS lot
FROM land_history t LEFT JOIN place_numbers n ON n.pnu = t.pnu
LEFT JOIN crosswalk x ON x.old_code = substr(t.pnu, 1, 10);
CREATE OR REPLACE TABLE sub_parcels AS
SELECT t.*, coalesce(n.place_id, coalesce(x.current_code, substr(t.pnu, 1, 10)) || substr(t.pnu, 11)) AS lot
FROM sub_parcels t LEFT JOIN place_numbers n ON n.pnu = t.pnu
LEFT JOIN crosswalk x ON x.old_code = substr(t.pnu, 1, 10);
CREATE OR REPLACE TABLE sub_parcels AS
SELECT t.*, coalesce(n.place_id, coalesce(x.current_code, substr(t.sub_pnu, 1, 10)) || substr(t.sub_pnu, 11)) AS sub_lot
FROM sub_parcels t LEFT JOIN place_numbers n ON n.pnu = t.sub_pnu
LEFT JOIN crosswalk x ON x.old_code = substr(t.sub_pnu, 1, 10);
CREATE OR REPLACE TABLE score_versions AS
WITH hist AS (
  SELECT lot, pnu, land_category, area_m2, TRY_CAST(moved_at AS DATE) AS valid_from,
         coalesce(TRY_CAST(nullif(erased_at, '9999-12-31') AS DATE), DATE '9999-12-31') AS valid_to,
         true AS from_history
  FROM land_history WHERE lot IS NOT NULL AND area_m2 IS NOT NULL AND TRY_CAST(moved_at AS DATE) IS NOT NULL
),
bare AS (
  SELECT lot, pnu, land_category, area_m2, DATE '0001-01-01' AS valid_from, DATE '9999-12-31' AS valid_to,
         false AS from_history
  FROM land WHERE lot IS NOT NULL AND lot NOT IN (SELECT lot FROM hist)
),
said AS (
  SELECT r.*, coalesce(x.current_code, substr(r.pnu, 1, 10)) AS dong
  FROM (SELECT * FROM hist UNION ALL BY NAME SELECT * FROM bare) r
  LEFT JOIN crosswalk x ON x.old_code = substr(r.pnu, 1, 10)
),
states AS (
  SELECT * FROM said
  QUALIFY row_number() OVER (PARTITION BY lot, valid_from ORDER BY valid_to DESC, area_m2, land_category, pnu) = 1
),
turns AS (
  SELECT * REPLACE (least(valid_to, coalesce(lead(valid_from) OVER (PARTITION BY lot ORDER BY valid_from),
                                             DATE '9999-12-31')) AS valid_to)
  FROM states
)
SELECT v.lot, v.pnu, v.land_category AS jimok, TRY_CAST(v.area_m2 AS @area@) AS area, v.valid_from, v.valid_to,
       v.from_history, z.zone_name_1 AS zone, TRY_CAST(z.data_reference_date AS DATE) AS zone_as_of,
       v.dong, substr(v.pnu, 11, 1) AS mtn, TRY_CAST(substr(v.pnu, 12, 4) AS INTEGER) AS bon
FROM turns v
LEFT JOIN (SELECT lot, any_value(zone_name_1 ORDER BY data_reference_date DESC NULLS LAST, pnu) AS zone_name_1,
                  max(data_reference_date) AS data_reference_date
           FROM land GROUP BY lot) z ON z.lot = v.lot
WHERE v.valid_from < v.valid_to;
CREATE OR REPLACE TABLE score_numbers AS
WITH hist AS (
  SELECT lot, pnu, land_category, area_m2, TRY_CAST(moved_at AS DATE) AS valid_from,
         coalesce(TRY_CAST(nullif(erased_at, '9999-12-31') AS DATE), DATE '9999-12-31') AS valid_to,
         true AS from_history
  FROM land_history WHERE lot IS NOT NULL AND area_m2 IS NOT NULL AND TRY_CAST(moved_at AS DATE) IS NOT NULL
),
bare AS (
  SELECT lot, pnu, land_category, area_m2, DATE '0001-01-01' AS valid_from, DATE '9999-12-31' AS valid_to,
         false AS from_history
  FROM land WHERE lot IS NOT NULL AND lot NOT IN (SELECT lot FROM hist)
),
said AS (
  SELECT r.*, coalesce(x.current_code, substr(r.pnu, 1, 10)) AS dong
  FROM (SELECT * FROM hist UNION ALL BY NAME SELECT * FROM bare) r
  LEFT JOIN crosswalk x ON x.old_code = substr(r.pnu, 1, 10)
),
states AS (
  SELECT * FROM said
  QUALIFY row_number() OVER (PARTITION BY lot, dong, substr(pnu, 11), valid_from ORDER BY valid_to DESC, area_m2, land_category, pnu) = 1
),
turns AS (
  SELECT * REPLACE (least(valid_to, coalesce(lead(valid_from) OVER (PARTITION BY lot, dong, substr(pnu, 11) ORDER BY valid_from),
                                             DATE '9999-12-31')) AS valid_to)
  FROM states
)
SELECT v.lot, v.pnu, v.land_category AS jimok, TRY_CAST(v.area_m2 AS @area@) AS area, v.valid_from, v.valid_to,
       v.from_history, z.zone_name_1 AS zone, TRY_CAST(z.data_reference_date AS DATE) AS zone_as_of,
       v.dong, substr(v.pnu, 11, 1) AS mtn, TRY_CAST(substr(v.pnu, 12, 4) AS INTEGER) AS bon
FROM turns v
LEFT JOIN (SELECT lot, any_value(zone_name_1 ORDER BY data_reference_date DESC NULLS LAST, pnu) AS zone_name_1,
                  max(data_reference_date) AS data_reference_date
           FROM land GROUP BY lot) z ON z.lot = v.lot
WHERE v.valid_from < v.valid_to;
INSERT INTO score_numbers
SELECT v.* REPLACE (n.pnu AS pnu, n.dong AS dong, substr(n.pnu, 11, 1) AS mtn,
                    TRY_CAST(substr(n.pnu, 12, 4) AS INTEGER) AS bon)
FROM score_versions v JOIN (
  SELECT p.place_id AS lot, coalesce(x.current_code, substr(p.pnu, 1, 10)) AS dong, min(p.pnu) AS pnu
  FROM place_numbers p LEFT JOIN crosswalk x ON x.old_code = substr(p.pnu, 1, 10)
  GROUP BY 1, 2, substr(p.pnu, 11)
) n USING (lot)
ANTI JOIN score_numbers s ON s.lot = n.lot AND s.dong = n.dong AND substr(s.pnu, 11) = substr(n.pnu, 11);
CREATE OR REPLACE TABLE score_sold AS
  SELECT lot, list(DISTINCT TRY_CAST(ownership_changed_on AS DATE)) AS sold_on FROM ownership
  WHERE ownership_change_reason IN ('소유권이전') AND TRY_CAST(ownership_changed_on AS DATE) IS NOT NULL
  GROUP BY lot;
CREATE OR REPLACE TABLE score_owner_changed AS
  SELECT lot, max(TRY_CAST(ownership_changed_on AS DATE)) AS last_change,
         max(TRY_CAST(data_reference_date AS DATE)) AS known_until
  FROM ownership GROUP BY lot;
CREATE OR REPLACE TABLE score_titles AS
  SELECT lot, list(DISTINCT TRY_CAST(approval_year AS INTEGER)) AS years,
         list(TRY_CAST(floor_area_m2 AS @area@)) AS floors, sum(TRY_CAST(floor_area_m2 AS @area@)) AS floor_sum
  FROM titles WHERE lot IS NOT NULL GROUP BY lot;
CREATE OR REPLACE TEMP TABLE score_days AS
  SELECT * FROM (
    SELECT DISTINCT s.lot, v.dong, v.mtn, unnest(s.sold_on) AS day
    FROM score_sold s JOIN (SELECT DISTINCT lot, dong, mtn FROM score_versions) v USING (lot))
  QUALIFY count(*) OVER (PARTITION BY dong, mtn, day) BETWEEN 2 AND 6;
CREATE OR REPLACE TEMP TABLE score_sites AS
WITH members AS (
  SELECT mgmt_key, pnu, lot FROM sub_parcels WHERE pnu IS NOT NULL
  UNION SELECT mgmt_key, sub_pnu, sub_lot FROM sub_parcels WHERE sub_pnu IS NOT NULL
)
SELECT DISTINCT list_sort(list(DISTINCT m.lot)) AS lots
FROM members m LEFT JOIN crosswalk x ON x.old_code = substr(m.pnu, 1, 10) GROUP BY m.mgmt_key
HAVING count(DISTINCT m.lot) >= 2
   AND count(DISTINCT coalesce(x.current_code, substr(m.pnu, 1, 10)) || substr(m.pnu, 11, 1)) = 1;
CREATE OR REPLACE TABLE score_candidates AS
WITH singles AS (
  SELECT v.pnu || '#' || CAST(v.valid_from AS VARCHAR) AS candidate, [v.lot] AS lots, v.dong, v.mtn,
         v.bon, v.bon AS bon_max, v.area, v.zone, v.jimok, s.sold_on, v.valid_from, v.valid_to,
         CASE WHEN v.from_history THEN v.valid_from END AS area_as_of, v.zone_as_of,
         t.years, t.floors, t.floor_sum
  FROM score_numbers v LEFT JOIN score_sold s USING (lot) LEFT JOIN score_titles t USING (lot)
),
sets AS (
  SELECT a.dong, a.mtn, a.day, [a.lot, b.lot] AS lots FROM score_days a JOIN score_days b
    ON a.dong = b.dong AND a.mtn = b.mtn AND a.day = b.day AND a.lot < b.lot
  UNION ALL
  SELECT a.dong, a.mtn, a.day, [a.lot, b.lot, c.lot] FROM score_days a
    JOIN score_days b ON a.dong = b.dong AND a.mtn = b.mtn AND a.day = b.day AND a.lot < b.lot
    JOIN score_days c ON a.dong = c.dong AND a.mtn = c.mtn AND a.day = c.day AND b.lot < c.lot
),
members AS (SELECT s.*, unnest(s.lots) AS lot FROM sets s),
dated AS (
  SELECT m.*, v.pnu, v.area, v.zone, v.jimok, v.bon, v.zone_as_of, v.from_history, v.valid_from AS _from,
         t.years, t.floors, t.floor_sum
  FROM members m JOIN score_versions v ON v.lot = m.lot AND v.valid_from <= m.day AND m.day < v.valid_to
                                      AND v.dong = m.dong AND v.mtn = m.mtn
  LEFT JOIN score_titles t ON t.lot = m.lot
),
bundles AS (
  SELECT string_agg(pnu, '+' ORDER BY pnu) || '@' || CAST(day AS VARCHAR) AS candidate, lots, dong, mtn,
         min(bon) AS bon, max(bon) AS bon_max, sum(area) AS area,
         CASE WHEN count(DISTINCT zone) = 1 THEN min(zone) END AS zone,
         CASE WHEN count(DISTINCT jimok) = 1 THEN min(jimok) END AS jimok, [day] AS sold_on,
         CAST(day - INTERVAL 365 DAY AS DATE) AS valid_from, CAST(day + INTERVAL 1 DAY AS DATE) AS valid_to,
         max(_from) FILTER (WHERE from_history) AS area_as_of, min(zone_as_of) AS zone_as_of,
         flatten(list(coalesce(years, []))) AS years, flatten(list(coalesce(floors, []))) AS floors,
         sum(floor_sum) AS floor_sum
  FROM dated GROUP BY dong, mtn, day, lots HAVING count(*) = len(lots)
),
site_members AS (SELECT lots, unnest(lots) AS lot FROM score_sites),
site_spans AS (
  SELECT lots, b, coalesce(lead(b) OVER (PARTITION BY lots ORDER BY b), DATE '9999-12-31') AS e
  FROM (SELECT DISTINCT m.lots, v.valid_from AS b FROM site_members m JOIN score_versions v USING (lot))
),
site_held AS (
  SELECT s.lots, s.b, s.e, v.pnu, v.dong, v.mtn, v.bon, v.area, v.zone, v.jimok, v.zone_as_of, v.from_history,
         v.valid_from AS _from, t.years, t.floors, t.floor_sum
  FROM site_spans s JOIN site_members m ON m.lots = s.lots
  JOIN score_versions v ON v.lot = m.lot AND v.valid_from <= s.b AND s.b < v.valid_to
  LEFT JOIN score_titles t ON t.lot = m.lot
),
site_sold AS (
  SELECT lots, list(day ORDER BY day) AS sold_on FROM (
    SELECT m.lots, d.day FROM site_members m
    JOIN (SELECT lot, unnest(sold_on) AS day FROM score_sold) d USING (lot)
    GROUP BY m.lots, d.day HAVING count(DISTINCT m.lot) = len(m.lots))
  GROUP BY lots
),
sites AS (
  SELECT string_agg(h.pnu, '+' ORDER BY h.pnu) || '@s' || CAST(h.b AS VARCHAR) AS candidate, h.lots,
         min(h.dong) AS dong, min(h.mtn) AS mtn, min(h.bon) AS bon, max(h.bon) AS bon_max, sum(h.area) AS area,
         CASE WHEN count(DISTINCT h.zone) = 1 THEN min(h.zone) END AS zone,
         CASE WHEN count(DISTINCT h.jimok) = 1 THEN min(h.jimok) END AS jimok,
         any_value(o.sold_on) AS sold_on, h.b AS valid_from, h.e AS valid_to,
         max(h._from) FILTER (WHERE h.from_history) AS area_as_of, min(h.zone_as_of) AS zone_as_of,
         flatten(list(coalesce(h.years, []))) AS years, flatten(list(coalesce(h.floors, []))) AS floors,
         sum(h.floor_sum) AS floor_sum
  FROM site_held h LEFT JOIN site_sold o ON o.lots = h.lots
  GROUP BY h.lots, h.b, h.e HAVING count(*) = len(h.lots) AND count(DISTINCT h.dong || h.mtn) = 1
)
SELECT *, (SELECT max(d) FROM (SELECT unnest(sold_on) AS d FROM score_sold)) AS owner_file_end,
       CAST(floor(bon / 10) AS INTEGER) AS _bin
FROM (SELECT * FROM singles
      UNION ALL BY NAME SELECT b.* FROM bundles b ANTI JOIN score_sites s ON s.lots = b.lots
      UNION ALL BY NAME SELECT * FROM sites)
WHERE bon IS NOT NULL;
--=
SELECT (SELECT count(*) FROM score_versions) AS score_versions, (SELECT count(*) FROM score_numbers) AS score_numbers, (SELECT count(*) FROM score_candidates) AS score_candidates,
  (SELECT count(*) FROM (SELECT DISTINCT lot, dong, substr(pnu, 11) AS rest FROM score_numbers WHERE lot IN (SELECT lot FROM land_history)) ANTI JOIN (
    SELECT DISTINCT lot, coalesce(x.current_code, substr(pnu, 1, 10)) AS dong, substr(pnu, 11) AS rest FROM land_history LEFT JOIN crosswalk x ON x.old_code = substr(pnu, 1, 10)) USING (lot, dong, rest)) AS numbers_no_history_tells,
  (SELECT count(*) FROM (SELECT lot FROM titles GROUP BY lot HAVING count(DISTINCT pnu) > 1)) AS lands_of_titles_under_two_numbers,
  (SELECT count(DISTINCT lot) FROM (SELECT lot FROM titles WHERE floor_area_m2 IS NOT NULL GROUP BY lot, floor_area_m2, approval_year HAVING count(DISTINCT pnu) > 1)) AS lands_of_one_title_under_two_numbers,
  (SELECT count(DISTINCT h.lot) FROM land_history h JOIN places p ON p.place_id = h.lot AND p.pnu <> h.pnu WHERE h.lot IN (SELECT lot FROM land_history SEMI JOIN places USING (pnu))) AS lands_of_a_history_under_two_numbers,
  (SELECT count(DISTINCT h.lot) FROM land_history h JOIN places p ON p.place_id = h.lot AND p.pnu <> h.pnu WHERE h.lot IN (SELECT lot FROM land_history SEMI JOIN places USING (pnu))
    AND NOT EXISTS (FROM land_history s WHERE s.lot = h.lot AND s.pnu = p.pnu AND s.moved_at = h.moved_at)) AS lands_of_an_older_history_under_a_former_number

--! numbers new
SELECT * FROM doored

--! numbers code
SELECT pnu, place_id, shown_pnu FROM by_code

--! numbers full
SELECT * FROM doored UNION ALL SELECT pnu, place_id, shown_pnu FROM by_code WHERE pnu NOT IN (SELECT pnu FROM doored)

--! once
once AS (
  SELECT * FROM weighed QUALIFY row_number() OVER (PARTITION BY row_id, lots ORDER BY _w DESC, candidate) = 1
),


--! scored
CREATE OR REPLACE TEMP VIEW masked AS SELECT * FROM masked_all WHERE dataset_slug = 'real_transaction_commercial_trade';
INSERT INTO inferred WITH l AS (
  SELECT row_id, legal_dong_code AS dong, CASE WHEN lot_mountain THEN '2' ELSE '1' END AS mtn, lot_low, lot_high,
         TRY_CAST(land_area_m2 AS @area@) AS area_l, zone AS zone_l, jimok AS jimok_l, deal_date AS deal_date_l,
         TRY_CAST(building_year AS INTEGER) AS building_year_l, TRY_CAST(floor_area_m2 AS @area@) AS floor_area_l
  FROM masked WHERE deal_date IS NOT NULL AND lot_low IS NOT NULL
),
binned AS (
  SELECT l.*, unnest(range(CAST(floor(lot_low / 10) AS INTEGER), CAST(floor(lot_high / 10) AS INTEGER) + 1)) AS _bin
  FROM l
),
pairs AS (
  SELECT b.row_id, c.candidate, c.lots, c.area_as_of, c.zone_as_of, b.area_l, b.zone_l, b.jimok_l, b.deal_date_l,
         b.building_year_l, b.floor_area_l, c.area AS area_r, c.zone AS zone_r, c.jimok AS jimok_r,
         c.sold_on AS sold_on_r, c.owner_file_end AS owner_file_end_r, c.years AS years_r, c.floors AS floors_r,
         c.floor_sum AS floor_sum_r
  FROM binned b JOIN score_candidates c
    ON c.dong = b.dong AND c.mtn = b.mtn AND c._bin = b._bin AND c.bon >= b.lot_low AND c.bon_max <= b.lot_high
   AND c.valid_from <= b.deal_date_l AND b.deal_date_l < c.valid_to
),
weighed AS (
  SELECT row_id, candidate, lots, area_as_of, zone_as_of,
       abs(area_l - area_r) < 0.05 AS _area_fits, deal_date_l AS _deal,
       CASE WHEN area_l IS NULL OR area_r IS NULL THEN 0.0 WHEN abs(area_l - area_r) < 0.05 THEN 11.465338866209803 WHEN abs(area_l - area_r) <= 0.01 * area_r THEN -0.6926631297768687 WHEN abs(area_l - area_r) <= 0.05 * area_r THEN -1.090218766122784 ELSE -3.527234973989713 END
       + CASE WHEN zone_l IS NULL OR zone_r IS NULL THEN 0.0 WHEN zone_l = zone_r THEN 3.419822162560791 WHEN zone_l = '관리지역' AND zone_r IN ('계획관리지역', '생산관리지역', '보전관리지역') THEN 0.5114526590015263 ELSE -5.160455560406319 END
       + CASE WHEN deal_date_l > owner_file_end_r THEN 0.0 WHEN len(list_filter(coalesce(sold_on_r, []), lambda x: date_diff('day', deal_date_l, x) BETWEEN 0 AND 120)) > 0 THEN 6.178052440681865 WHEN len(list_filter(coalesce(sold_on_r, []), lambda x: date_diff('day', deal_date_l, x) BETWEEN -60 AND 400)) > 0 THEN 0.6520837897720876 WHEN len(list_filter(coalesce(sold_on_r, []), lambda x: x > deal_date_l + 120)) > 0 THEN -0.1606230788911769 ELSE -1.7897828364448727 END
       + CASE WHEN building_year_l IS NULL THEN 0.0 WHEN list_contains(coalesce(years_r, []), building_year_l) THEN 7.427389677925726 WHEN len(coalesce(years_r, [])) = 0 THEN -4.819028687413532 ELSE -1.0161723543554373 END
       + CASE WHEN floor_area_l IS NULL THEN 0.0 WHEN abs(floor_sum_r - floor_area_l) < 0.05 OR len(list_filter(coalesce(floors_r, []), lambda f: abs(f - floor_area_l) < 0.05)) > 0 THEN 12.424227276862958 WHEN abs(floor_sum_r - floor_area_l) <= 0.02 * floor_area_l THEN 2.9409308037824093 ELSE -2.853894712617405 END AS _w
  FROM pairs
),
@once@summed AS (
  SELECT *, count(*) OVER (PARTITION BY row_id) AS _n,
         coalesce(sum(pow(2, _w)) FILTER (WHERE _w >= -6.0) OVER (PARTITION BY row_id), 0) AS _sum,
         row_number() OVER (PARTITION BY row_id ORDER BY _w DESC, candidate) AS _rank
  FROM @weighed@
),
probable AS (
  SELECT *, (0.95 / _n) * pow(2, _w) / ((0.95 / _n) * _sum + (1 - 0.95)) AS _p
  FROM summed
),
scored AS (SELECT s.*, CASE WHEN s._p >= 0.05 AND s._p < 0.2 THEN 0.2105 WHEN s._p >= 0.2 AND s._p < 0.5 THEN 0.5833 WHEN s._p >= 0.5 AND s._p < 0.9 THEN 0.5641 WHEN s._p >= 0.9 AND s._p < 0.95 THEN 0.625 WHEN s._p >= 0.95 AND s._p < 0.99 THEN NULL::DOUBLE WHEN s._p >= 0.99 AND s._p < 0.995 THEN 0.8182 WHEN s._p >= 0.995 AND s._p < 0.999 THEN 0.9706 WHEN s._p >= 0.999 AND s._p <= 1.0 THEN 0.997 END AS _accuracy, CASE WHEN s._p >= 0.05 AND s._p < 0.2 THEN 0.0851 WHEN s._p >= 0.2 AND s._p < 0.5 THEN 0.3195 WHEN s._p >= 0.5 AND s._p < 0.9 THEN 0.4098 WHEN s._p >= 0.9 AND s._p < 0.95 THEN 0.3057 WHEN s._p >= 0.95 AND s._p < 0.99 THEN NULL::DOUBLE WHEN s._p >= 0.99 AND s._p < 0.995 THEN 0.523 WHEN s._p >= 0.995 AND s._p < 0.999 THEN 0.8508 WHEN s._p >= 0.999 AND s._p <= 1.0 THEN 0.9942 END AS _wilson_low FROM probable s),
best AS (
  SELECT row_id, coalesce(max(_wilson_low) FILTER (WHERE _rank = 1), 0) >= 0.99 AS _linked
  FROM scored GROUP BY row_id
),
kept AS (
  SELECT s.*, b._linked FROM scored s JOIN best b USING (row_id)
  WHERE (b._linked AND s._rank = 1)
     OR (NOT b._linked AND s._p >= 0.05 AND coalesce(s._area_fits, true))
),
changed AS (
  SELECT k.* FROM (SELECT *, unnest(lots) AS @lot@ FROM kept) k LEFT JOIN score_owner_changed o USING (@lot@)
  QUALIFY _linked OR NOT bool_and(coalesce(
    o.last_change < _deal - 60 AND _deal + 400 <= o.known_until, false))
    OVER (PARTITION BY row_id, candidate)
),
counted AS (
  SELECT *, count(DISTINCT candidate) OVER (PARTITION BY row_id) AS _candidates,
         dense_rank() OVER (PARTITION BY row_id ORDER BY _rank) AS _place
  FROM changed
)
SELECT row_id, @lot@, CASE WHEN len(lots) > 1 THEN lots END AS @lots@,
       'inferred_score' AS place_identity_grade,
       CASE WHEN _linked THEN 'linked'
            WHEN _candidates = 1 AND _area_fits AND _p >= 0.5 THEN 'sole' ELSE 'candidate' END AS place_tier,
       _accuracy AS place_accuracy,
       CASE WHEN _accuracy IS NULL THEN 'unmeasured' ELSE 'measured' END AS place_accuracy_state,
       area_as_of AS place_area_as_of, zone_as_of AS place_zone_as_of,
       _candidates AS place_candidate_count, round(_p, 4) AS place_probability
FROM counted WHERE _place <= @most@
QUALIFY row_number() OVER (PARTITION BY row_id, @lot@ ORDER BY _p DESC, candidate) = 1;
CREATE OR REPLACE TEMP VIEW masked AS SELECT * FROM masked_all WHERE dataset_slug = 'real_transaction_detached_house_trade';
INSERT INTO inferred WITH l AS (
  SELECT row_id, legal_dong_code AS dong, CASE WHEN lot_mountain THEN '2' ELSE '1' END AS mtn, lot_low, lot_high,
         TRY_CAST(land_area_m2 AS @area@) AS area_l, zone AS zone_l, jimok AS jimok_l, deal_date AS deal_date_l,
         TRY_CAST(building_year AS INTEGER) AS building_year_l, TRY_CAST(floor_area_m2 AS @area@) AS floor_area_l
  FROM masked WHERE deal_date IS NOT NULL AND lot_low IS NOT NULL
),
binned AS (
  SELECT l.*, unnest(range(CAST(floor(lot_low / 10) AS INTEGER), CAST(floor(lot_high / 10) AS INTEGER) + 1)) AS _bin
  FROM l
),
pairs AS (
  SELECT b.row_id, c.candidate, c.lots, c.area_as_of, c.zone_as_of, b.area_l, b.zone_l, b.jimok_l, b.deal_date_l,
         b.building_year_l, b.floor_area_l, c.area AS area_r, c.zone AS zone_r, c.jimok AS jimok_r,
         c.sold_on AS sold_on_r, c.owner_file_end AS owner_file_end_r, c.years AS years_r, c.floors AS floors_r,
         c.floor_sum AS floor_sum_r
  FROM binned b JOIN score_candidates c
    ON c.dong = b.dong AND c.mtn = b.mtn AND c._bin = b._bin AND c.bon >= b.lot_low AND c.bon_max <= b.lot_high
   AND c.valid_from <= b.deal_date_l AND b.deal_date_l < c.valid_to
),
weighed AS (
  SELECT row_id, candidate, lots, area_as_of, zone_as_of,
       abs(area_l - area_r) < 0.05 AS _area_fits, deal_date_l AS _deal,
       CASE WHEN area_l IS NULL OR area_r IS NULL THEN 0.0 WHEN abs(area_l - area_r) < 0.05 THEN 10.58243996817296 WHEN abs(area_l - area_r) <= 0.01 * area_r THEN -0.5485572464986673 WHEN abs(area_l - area_r) <= 0.05 * area_r THEN -1.4429519228870147 ELSE -4.0402677547149475 END
       + CASE WHEN zone_l IS NULL OR zone_r IS NULL THEN 0.0 WHEN zone_l = zone_r THEN 10.000000583152639 WHEN zone_l = '관리지역' AND zone_r IN ('계획관리지역', '생산관리지역', '보전관리지역') THEN 3.0 ELSE -5.0 END
       + CASE WHEN deal_date_l > owner_file_end_r THEN 0.0 WHEN len(list_filter(coalesce(sold_on_r, []), lambda x: date_diff('day', deal_date_l, x) BETWEEN 0 AND 120)) > 0 THEN 6.57360896913777 WHEN len(list_filter(coalesce(sold_on_r, []), lambda x: date_diff('day', deal_date_l, x) BETWEEN -60 AND 400)) > 0 THEN 1.9039476348866393 WHEN len(list_filter(coalesce(sold_on_r, []), lambda x: x > deal_date_l + 120)) > 0 THEN -0.18010780926730674 ELSE -2.1189866167119162 END
       + CASE WHEN building_year_l IS NULL THEN 0.0 WHEN list_contains(coalesce(years_r, []), building_year_l) THEN 7.537182854252819 WHEN len(coalesce(years_r, [])) = 0 THEN -3.953964923583235 ELSE 0.1359346694854108 END
       + CASE WHEN floor_area_l IS NULL THEN 0.0 WHEN abs(floor_sum_r - floor_area_l) < 0.05 OR len(list_filter(coalesce(floors_r, []), lambda f: abs(f - floor_area_l) < 0.05)) > 0 THEN 12.565217156808815 WHEN abs(floor_sum_r - floor_area_l) <= 0.02 * floor_area_l THEN 0.6116855601428559 ELSE -3.1985256227402155 END AS _w
  FROM pairs
),
@once@summed AS (
  SELECT *, count(*) OVER (PARTITION BY row_id) AS _n,
         coalesce(sum(pow(2, _w)) FILTER (WHERE _w >= -6.0) OVER (PARTITION BY row_id), 0) AS _sum,
         row_number() OVER (PARTITION BY row_id ORDER BY _w DESC, candidate) AS _rank
  FROM @weighed@
),
probable AS (
  SELECT *, (0.95 / _n) * pow(2, _w) / ((0.95 / _n) * _sum + (1 - 0.95)) AS _p
  FROM summed
),
scored AS (SELECT s.*, CASE WHEN s._p >= 0.05 AND s._p < 0.2 THEN NULL::DOUBLE WHEN s._p >= 0.2 AND s._p < 0.5 THEN 0.4458 WHEN s._p >= 0.5 AND s._p < 0.9 THEN NULL::DOUBLE WHEN s._p >= 0.9 AND s._p < 0.95 THEN 0.6667 WHEN s._p >= 0.95 AND s._p < 0.99 THEN 0.8421 WHEN s._p >= 0.99 AND s._p < 0.995 THEN 0.7222 WHEN s._p >= 0.995 AND s._p < 0.999 THEN 0.875 WHEN s._p >= 0.999 AND s._p <= 1.0 THEN 0.9967 END AS _accuracy, CASE WHEN s._p >= 0.05 AND s._p < 0.2 THEN NULL::DOUBLE WHEN s._p >= 0.2 AND s._p < 0.5 THEN 0.3436 WHEN s._p >= 0.5 AND s._p < 0.9 THEN NULL::DOUBLE WHEN s._p >= 0.9 AND s._p < 0.95 THEN 0.3 WHEN s._p >= 0.95 AND s._p < 0.99 THEN 0.6243 WHEN s._p >= 0.99 AND s._p < 0.995 THEN 0.4913 WHEN s._p >= 0.995 AND s._p < 0.999 THEN 0.69 WHEN s._p >= 0.999 AND s._p <= 1.0 THEN 0.9947 END AS _wilson_low FROM probable s),
best AS (
  SELECT row_id, coalesce(max(_wilson_low) FILTER (WHERE _rank = 1), 0) >= 0.99 AS _linked
  FROM scored GROUP BY row_id
),
kept AS (
  SELECT s.*, b._linked FROM scored s JOIN best b USING (row_id)
  WHERE (b._linked AND s._rank = 1)
     OR (NOT b._linked AND s._p >= 0.05 AND coalesce(s._area_fits, true))
),
changed AS (
  SELECT k.* FROM (SELECT *, unnest(lots) AS @lot@ FROM kept) k LEFT JOIN score_owner_changed o USING (@lot@)
  QUALIFY _linked OR NOT bool_and(coalesce(
    o.last_change < _deal - 60 AND _deal + 400 <= o.known_until, false))
    OVER (PARTITION BY row_id, candidate)
),
counted AS (
  SELECT *, count(DISTINCT candidate) OVER (PARTITION BY row_id) AS _candidates,
         dense_rank() OVER (PARTITION BY row_id ORDER BY _rank) AS _place
  FROM changed
)
SELECT row_id, @lot@, CASE WHEN len(lots) > 1 THEN lots END AS @lots@,
       'inferred_score' AS place_identity_grade,
       CASE WHEN _linked THEN 'linked'
            WHEN _candidates = 1 AND _area_fits AND _p >= 0.5 THEN 'sole' ELSE 'candidate' END AS place_tier,
       _accuracy AS place_accuracy,
       CASE WHEN _accuracy IS NULL THEN 'unmeasured' ELSE 'measured' END AS place_accuracy_state,
       area_as_of AS place_area_as_of, zone_as_of AS place_zone_as_of,
       _candidates AS place_candidate_count, round(_p, 4) AS place_probability
FROM counted WHERE _place <= @most@
QUALIFY row_number() OVER (PARTITION BY row_id, @lot@ ORDER BY _p DESC, candidate) = 1;
CREATE OR REPLACE TEMP VIEW masked AS SELECT * FROM masked_all WHERE dataset_slug = 'real_transaction_industrial_trade';
INSERT INTO inferred WITH l AS (
  SELECT row_id, legal_dong_code AS dong, CASE WHEN lot_mountain THEN '2' ELSE '1' END AS mtn, lot_low, lot_high,
         TRY_CAST(land_area_m2 AS @area@) AS area_l, zone AS zone_l, jimok AS jimok_l, deal_date AS deal_date_l,
         TRY_CAST(building_year AS INTEGER) AS building_year_l, TRY_CAST(floor_area_m2 AS @area@) AS floor_area_l
  FROM masked WHERE deal_date IS NOT NULL AND lot_low IS NOT NULL
),
binned AS (
  SELECT l.*, unnest(range(CAST(floor(lot_low / 10) AS INTEGER), CAST(floor(lot_high / 10) AS INTEGER) + 1)) AS _bin
  FROM l
),
pairs AS (
  SELECT b.row_id, c.candidate, c.lots, c.area_as_of, c.zone_as_of, b.area_l, b.zone_l, b.jimok_l, b.deal_date_l,
         b.building_year_l, b.floor_area_l, c.area AS area_r, c.zone AS zone_r, c.jimok AS jimok_r,
         c.sold_on AS sold_on_r, c.owner_file_end AS owner_file_end_r, c.years AS years_r, c.floors AS floors_r,
         c.floor_sum AS floor_sum_r
  FROM binned b JOIN score_candidates c
    ON c.dong = b.dong AND c.mtn = b.mtn AND c._bin = b._bin AND c.bon >= b.lot_low AND c.bon_max <= b.lot_high
   AND c.valid_from <= b.deal_date_l AND b.deal_date_l < c.valid_to
),
weighed AS (
  SELECT row_id, candidate, lots, area_as_of, zone_as_of,
       abs(area_l - area_r) < 0.05 AS _area_fits, deal_date_l AS _deal,
       CASE WHEN area_l IS NULL OR area_r IS NULL THEN 0.0 WHEN abs(area_l - area_r) < 0.05 THEN 11.508074354450766 WHEN abs(area_l - area_r) <= 0.01 * area_r THEN 2.4819730047356936 WHEN abs(area_l - area_r) <= 0.05 * area_r THEN 0.27038967462442015 ELSE -2.703313992724131 END
       + CASE WHEN zone_l IS NULL OR zone_r IS NULL THEN 0.0 WHEN zone_l = zone_r THEN 2.4001881524826825 WHEN zone_l = '관리지역' AND zone_r IN ('계획관리지역', '생산관리지역', '보전관리지역') THEN 2.3586300158979783 ELSE -5.018589667805939 END
       + CASE WHEN deal_date_l > owner_file_end_r THEN 0.0 WHEN len(list_filter(coalesce(sold_on_r, []), lambda x: date_diff('day', deal_date_l, x) BETWEEN 0 AND 120)) > 0 THEN 5.911110677915056 WHEN len(list_filter(coalesce(sold_on_r, []), lambda x: date_diff('day', deal_date_l, x) BETWEEN -60 AND 400)) > 0 THEN 0.5390910975708467 WHEN len(list_filter(coalesce(sold_on_r, []), lambda x: x > deal_date_l + 120)) > 0 THEN -0.17808657043944537 ELSE -1.5826996251071654 END
       + CASE WHEN building_year_l IS NULL THEN 0.0 WHEN list_contains(coalesce(years_r, []), building_year_l) THEN 7.163334396165469 WHEN len(coalesce(years_r, [])) = 0 THEN -4.209921033122071 ELSE -1.5072479795366818 END
       + CASE WHEN floor_area_l IS NULL THEN 0.0 WHEN abs(floor_sum_r - floor_area_l) < 0.05 OR len(list_filter(coalesce(floors_r, []), lambda f: abs(f - floor_area_l) < 0.05)) > 0 THEN 12.683212663129018 WHEN abs(floor_sum_r - floor_area_l) <= 0.02 * floor_area_l THEN 3.258305926106112 ELSE -2.1108314596628146 END AS _w
  FROM pairs
),
@once@summed AS (
  SELECT *, count(*) OVER (PARTITION BY row_id) AS _n,
         coalesce(sum(pow(2, _w)) FILTER (WHERE _w >= -6.0) OVER (PARTITION BY row_id), 0) AS _sum,
         row_number() OVER (PARTITION BY row_id ORDER BY _w DESC, candidate) AS _rank
  FROM @weighed@
),
probable AS (
  SELECT *, (0.95 / _n) * pow(2, _w) / ((0.95 / _n) * _sum + (1 - 0.95)) AS _p
  FROM summed
),
scored AS (SELECT s.*, CASE WHEN s._p >= 0.05 AND s._p < 0.2 THEN 0.375 WHEN s._p >= 0.2 AND s._p < 0.5 THEN 0.5652 WHEN s._p >= 0.5 AND s._p < 0.9 THEN 0.5 WHEN s._p >= 0.9 AND s._p < 0.95 THEN 0.6667 WHEN s._p >= 0.95 AND s._p < 0.99 THEN 0.5 WHEN s._p >= 0.99 AND s._p < 0.995 THEN 1.0 WHEN s._p >= 0.995 AND s._p < 0.999 THEN 1.0 WHEN s._p >= 0.999 AND s._p <= 1.0 THEN 0.9968 END AS _accuracy, CASE WHEN s._p >= 0.05 AND s._p < 0.2 THEN 0.1368 WHEN s._p >= 0.2 AND s._p < 0.5 THEN 0.3681 WHEN s._p >= 0.5 AND s._p < 0.9 THEN 0.2993 WHEN s._p >= 0.9 AND s._p < 0.95 THEN 0.2077 WHEN s._p >= 0.95 AND s._p < 0.99 THEN 0.15 WHEN s._p >= 0.99 AND s._p < 0.995 THEN 0.5655 WHEN s._p >= 0.995 AND s._p < 0.999 THEN 0.8713 WHEN s._p >= 0.999 AND s._p <= 1.0 THEN 0.9906 END AS _wilson_low FROM probable s),
best AS (
  SELECT row_id, coalesce(max(_wilson_low) FILTER (WHERE _rank = 1), 0) >= 0.99 AS _linked
  FROM scored GROUP BY row_id
),
kept AS (
  SELECT s.*, b._linked FROM scored s JOIN best b USING (row_id)
  WHERE (b._linked AND s._rank = 1)
     OR (NOT b._linked AND s._p >= 0.05 AND coalesce(s._area_fits, true))
),
changed AS (
  SELECT k.* FROM (SELECT *, unnest(lots) AS @lot@ FROM kept) k LEFT JOIN score_owner_changed o USING (@lot@)
  QUALIFY _linked OR NOT bool_and(coalesce(
    o.last_change < _deal - 60 AND _deal + 400 <= o.known_until, false))
    OVER (PARTITION BY row_id, candidate)
),
counted AS (
  SELECT *, count(DISTINCT candidate) OVER (PARTITION BY row_id) AS _candidates,
         dense_rank() OVER (PARTITION BY row_id ORDER BY _rank) AS _place
  FROM changed
)
SELECT row_id, @lot@, CASE WHEN len(lots) > 1 THEN lots END AS @lots@,
       'inferred_score' AS place_identity_grade,
       CASE WHEN _linked THEN 'linked'
            WHEN _candidates = 1 AND _area_fits AND _p >= 0.5 THEN 'sole' ELSE 'candidate' END AS place_tier,
       _accuracy AS place_accuracy,
       CASE WHEN _accuracy IS NULL THEN 'unmeasured' ELSE 'measured' END AS place_accuracy_state,
       area_as_of AS place_area_as_of, zone_as_of AS place_zone_as_of,
       _candidates AS place_candidate_count, round(_p, 4) AS place_probability
FROM counted WHERE _place <= @most@
QUALIFY row_number() OVER (PARTITION BY row_id, @lot@ ORDER BY _p DESC, candidate) = 1;
CREATE OR REPLACE TEMP VIEW masked AS SELECT * FROM masked_all WHERE dataset_slug = 'real_transaction_land_trade';
INSERT INTO inferred WITH l AS (
  SELECT row_id, legal_dong_code AS dong, CASE WHEN lot_mountain THEN '2' ELSE '1' END AS mtn, lot_low, lot_high,
         TRY_CAST(land_area_m2 AS @area@) AS area_l, zone AS zone_l, jimok AS jimok_l, deal_date AS deal_date_l,
         TRY_CAST(building_year AS INTEGER) AS building_year_l, TRY_CAST(floor_area_m2 AS @area@) AS floor_area_l
  FROM masked WHERE deal_date IS NOT NULL AND lot_low IS NOT NULL
),
binned AS (
  SELECT l.*, unnest(range(CAST(floor(lot_low / 10) AS INTEGER), CAST(floor(lot_high / 10) AS INTEGER) + 1)) AS _bin
  FROM l
),
pairs AS (
  SELECT b.row_id, c.candidate, c.lots, c.area_as_of, c.zone_as_of, b.area_l, b.zone_l, b.jimok_l, b.deal_date_l,
         b.building_year_l, b.floor_area_l, c.area AS area_r, c.zone AS zone_r, c.jimok AS jimok_r,
         c.sold_on AS sold_on_r, c.owner_file_end AS owner_file_end_r, c.years AS years_r, c.floors AS floors_r,
         c.floor_sum AS floor_sum_r
  FROM binned b JOIN score_candidates c
    ON c.dong = b.dong AND c.mtn = b.mtn AND c._bin = b._bin AND c.bon >= b.lot_low AND c.bon_max <= b.lot_high
   AND c.valid_from <= b.deal_date_l AND b.deal_date_l < c.valid_to
),
weighed AS (
  SELECT row_id, candidate, lots, area_as_of, zone_as_of,
       abs(area_l - area_r) < 0.05 AS _area_fits, deal_date_l AS _deal,
       CASE WHEN area_l IS NULL OR area_r IS NULL THEN 0.0 WHEN abs(area_l - area_r) < 0.05 THEN 10.597474815239588 WHEN abs(area_l - area_r) <= 0.01 * area_r THEN -1.5950433448308714 WHEN abs(area_l - area_r) <= 0.05 * area_r THEN -1.214654857124545 ELSE -2.5286618858389294 END
       + CASE WHEN zone_l IS NULL OR zone_r IS NULL THEN 0.0 WHEN zone_l = zone_r THEN 2.480841146390933 WHEN zone_l = '관리지역' AND zone_r IN ('계획관리지역', '생산관리지역', '보전관리지역') THEN 3.0 ELSE -3.1874766904889587 END
       + CASE WHEN jimok_l IS NULL OR jimok_r IS NULL THEN 0.0 WHEN jimok_l = jimok_r THEN 2.412858123141089 ELSE -3.148821613871487 END
       + CASE WHEN deal_date_l > owner_file_end_r THEN 0.0 WHEN len(list_filter(coalesce(sold_on_r, []), lambda x: date_diff('day', deal_date_l, x) BETWEEN 0 AND 120)) > 0 THEN 7.422055642720413 WHEN len(list_filter(coalesce(sold_on_r, []), lambda x: date_diff('day', deal_date_l, x) BETWEEN -60 AND 400)) > 0 THEN 1.5142799824413071 WHEN len(list_filter(coalesce(sold_on_r, []), lambda x: x > deal_date_l + 120)) > 0 THEN -0.44407761631338244 ELSE -1.8669249069052571 END AS _w
  FROM pairs
),
@once@summed AS (
  SELECT *, count(*) OVER (PARTITION BY row_id) AS _n,
         coalesce(sum(pow(2, _w)) FILTER (WHERE _w >= -6.0) OVER (PARTITION BY row_id), 0) AS _sum,
         row_number() OVER (PARTITION BY row_id ORDER BY _w DESC, candidate) AS _rank
  FROM @weighed@
),
probable AS (
  SELECT *, (0.95 / _n) * pow(2, _w) / ((0.95 / _n) * _sum + (1 - 0.95)) AS _p
  FROM summed
),
scored AS (SELECT s.*, CASE WHEN s._p >= 0.05 AND s._p < 0.2 THEN NULL::DOUBLE WHEN s._p >= 0.2 AND s._p < 0.5 THEN NULL::DOUBLE WHEN s._p >= 0.5 AND s._p < 0.9 THEN NULL::DOUBLE WHEN s._p >= 0.9 AND s._p < 0.95 THEN NULL::DOUBLE WHEN s._p >= 0.95 AND s._p < 0.99 THEN NULL::DOUBLE WHEN s._p >= 0.99 AND s._p < 0.995 THEN NULL::DOUBLE WHEN s._p >= 0.995 AND s._p < 0.999 THEN NULL::DOUBLE WHEN s._p >= 0.999 AND s._p <= 1.0 THEN NULL::DOUBLE END AS _accuracy, CASE WHEN s._p >= 0.05 AND s._p < 0.2 THEN NULL::DOUBLE WHEN s._p >= 0.2 AND s._p < 0.5 THEN NULL::DOUBLE WHEN s._p >= 0.5 AND s._p < 0.9 THEN NULL::DOUBLE WHEN s._p >= 0.9 AND s._p < 0.95 THEN NULL::DOUBLE WHEN s._p >= 0.95 AND s._p < 0.99 THEN NULL::DOUBLE WHEN s._p >= 0.99 AND s._p < 0.995 THEN NULL::DOUBLE WHEN s._p >= 0.995 AND s._p < 0.999 THEN NULL::DOUBLE WHEN s._p >= 0.999 AND s._p <= 1.0 THEN NULL::DOUBLE END AS _wilson_low FROM probable s),
best AS (
  SELECT row_id, coalesce(max(_wilson_low) FILTER (WHERE _rank = 1), 0) >= 0.99 AS _linked
  FROM scored GROUP BY row_id
),
kept AS (
  SELECT s.*, b._linked FROM scored s JOIN best b USING (row_id)
  WHERE (b._linked AND s._rank = 1)
     OR (NOT b._linked AND s._p >= 0.05 AND coalesce(s._area_fits, true))
),
changed AS (
  SELECT k.* FROM (SELECT *, unnest(lots) AS @lot@ FROM kept) k LEFT JOIN score_owner_changed o USING (@lot@)
  QUALIFY _linked OR NOT bool_and(coalesce(
    o.last_change < _deal - 60 AND _deal + 400 <= o.known_until, false))
    OVER (PARTITION BY row_id, candidate)
),
counted AS (
  SELECT *, count(DISTINCT candidate) OVER (PARTITION BY row_id) AS _candidates,
         dense_rank() OVER (PARTITION BY row_id ORDER BY _rank) AS _place
  FROM changed
)
SELECT row_id, @lot@, CASE WHEN len(lots) > 1 THEN lots END AS @lots@,
       'inferred_score' AS place_identity_grade,
       CASE WHEN _linked THEN 'linked'
            WHEN _candidates = 1 AND _area_fits AND _p >= 0.5 THEN 'sole' ELSE 'candidate' END AS place_tier,
       _accuracy AS place_accuracy,
       CASE WHEN _accuracy IS NULL THEN 'unmeasured' ELSE 'measured' END AS place_accuracy_state,
       area_as_of AS place_area_as_of, zone_as_of AS place_zone_as_of,
       _candidates AS place_candidate_count, round(_p, 4) AS place_probability
FROM counted WHERE _place <= @most@
QUALIFY row_number() OVER (PARTITION BY row_id, @lot@ ORDER BY _p DESC, candidate) = 1

--! deals old
SET search_path = '@path@';
CREATE OR REPLACE TABLE deals_raw AS SELECT * FROM kept.main.deals_raw d @which@;
CREATE OR REPLACE MACRO rt_lot_number(jibun, bon) AS CASE WHEN contains(coalesce(jibun, ''), '*') THEN regexp_extract(trim(jibun), '^(산\s*)?([1-9]\d*\*+)$', 2) WHEN coalesce(TRY_CAST(regexp_extract(trim(coalesce(bon, '')), '^\d+$') AS INTEGER), 0) > 0 THEN CAST(TRY_CAST(trim(bon) AS INTEGER) AS VARCHAR) ELSE coalesce(CAST(TRY_CAST(regexp_extract(trim(coalesce(jibun, '')), '^(산\s*)?(\d{1,4})(?:-(\d{1,4}))?$', 2) AS INTEGER) AS VARCHAR), '') END; CREATE OR REPLACE MACRO rt_lot_group(dong, mountain, lot) AS CASE WHEN lot <> '' THEN dong || mountain || length(lot) || left(lot, 1) END; CREATE OR REPLACE MACRO rt_pnu_lot_group(dong, pnu) AS rt_lot_group(dong, substr(pnu, 11, 1), CAST(TRY_CAST(substr(pnu, 12, 4) AS INTEGER) AS VARCHAR));
CREATE OR REPLACE TABLE deals AS
WITH coded AS (
  SELECT d.*, c.source_legal_dong, c.legal_dong,
         concat_ws('|', d.dataset_slug, d.deal_ym, d.row_key) AS row_id,
         trim(coalesce(d.jibun_raw, '')) AS _raw,
         trim(coalesce(d.bonbun, '')) AS _bon,
         trim(coalesce(d.bubun, '')) AS _bu
  FROM deals_raw d
  LEFT JOIN address_codes c ON c._address = rt_address_key(d.address_raw)
),
lots AS (
  SELECT *,
         regexp_matches(_bon, '^\d+$') AND coalesce(TRY_CAST(_bon AS INTEGER), 0) > 0 AS _from_columns
  FROM coded
),
parts AS (
  SELECT *,
         TRY_CAST(rt_lot_number(jibun_raw, bonbun) AS INTEGER) AS _main,
         CASE WHEN _from_columns
              THEN CASE WHEN regexp_matches(_bu, '^\d+$') THEN TRY_CAST(_bu AS INTEGER) ELSE 0 END
              ELSE coalesce(TRY_CAST(nullif(regexp_extract(_raw, '^(산\s*)?(\d{1,4})(?:-(\d{1,4}))?$', 3), '')
                                     AS INTEGER), 0) END AS _sub
  FROM lots
)
SELECT * EXCLUDE (_raw, _bon, _bu, _from_columns, _main, _sub),
       CASE WHEN _main BETWEEN 1 AND 9999 AND _sub <= 9999 AND source_legal_dong IS NOT NULL
            THEN concat(source_legal_dong, CASE WHEN starts_with(_raw, '산') THEN '2' ELSE '1' END,
                        lpad(CAST(_main AS VARCHAR), 4, '0'), lpad(CAST(_sub AS VARCHAR), 4, '0'))
       END AS pnu
FROM parts;
CREATE OR REPLACE TABLE masked_all AS
WITH lots AS (
  SELECT *, trim(coalesce(jibun_raw, '')) AS _raw, trim(coalesce(land_use, '')) AS _zone,
         rt_lot_number(jibun_raw, bonbun) AS _lot
  FROM deals
),
masks AS (
  SELECT *,
         length(_lot) - length(rtrim(_lot, '*')) AS _stars,
         TRY_CAST(rtrim(_lot, '*') AS INTEGER) AS _digits
  FROM lots
  WHERE contains(_lot, '*') AND legal_dong IS NOT NULL
    AND coalesce(share_dealing_type, '') IS DISTINCT FROM '지분'
)
SELECT row_id, dataset_slug, legal_dong AS legal_dong_code,
       starts_with(_raw, '산') AS lot_mountain,
       _digits * CAST(pow(10, _stars) AS INTEGER) AS lot_low,
       _digits * CAST(pow(10, _stars) AS INTEGER) + CAST(pow(10, _stars) AS INTEGER) - 1 AS lot_high,
       CASE WHEN _zone IN ('', '-') THEN NULL
            WHEN suffix(_zone, '지역') OR suffix(_zone, '구역') THEN _zone
            ELSE concat(_zone, '지역') END AS zone,
       CASE WHEN trim(jimok) <> '' THEN trim(jimok) END AS jimok,
       land_area_m2, building_area_m2 AS floor_area_m2, build_year AS building_year, deal_date
FROM masks;
CREATE OR REPLACE TABLE resolved AS
WITH coded AS (
  SELECT d.*, substr(d.pnu, 1, 10) AS _code10, x.current_code,
         coalesce(a.amb_code IS NOT NULL, false) AS _amb
  FROM deals d
  LEFT JOIN crosswalk x ON x.old_code = substr(d.pnu, 1, 10)
  LEFT JOIN ambiguous a ON a.amb_code = substr(d.pnu, 1, 10)
),
candidates AS (
  SELECT *,
         CASE WHEN pnu IS NOT NULL AND NOT _amb
              THEN concat(coalesce(current_code, _code10), substr(pnu, 11, 9)) END AS _candidate
  FROM coded
),
held AS (
  SELECT c.*, p.pnu IS NOT NULL AS _held
  FROM candidates c
  LEFT JOIN (SELECT DISTINCT pnu FROM parcels) p ON p.pnu = c._candidate
),
asked AS (
  SELECT DISTINCT pnu AS _asked FROM held WHERE NOT _held AND NOT _amb AND pnu IS NOT NULL
),
forms AS (
  SELECT a._asked, f._rank, concat(f._form10, substr(a._asked, 11, 9)) AS _form
  FROM asked a JOIN served_forms f ON f._code10 = substr(a._asked, 1, 10)
),
found_forms AS (
  SELECT f._asked, f._rank, count(*) AS _n, min(f._form) AS _form
  FROM forms f SEMI JOIN (SELECT DISTINCT pnu FROM parcels) p ON p.pnu = f._form
  GROUP BY f._asked, f._rank
),
best_form AS (
  SELECT _asked, arg_min(_form, _rank) AS _form, arg_min(_n, _rank) AS _n
  FROM found_forms GROUP BY _asked
),
served AS (
  SELECT h.*,
         coalesce(b._n > 1, false) AS _served_ambiguous,
         CASE WHEN NOT coalesce(b._n > 1, false) THEN b._form END AS _served_form
  FROM held h
  LEFT JOIN best_form b ON b._asked = (CASE WHEN NOT h._held AND NOT h._amb THEN h.pnu END)
),
graded AS (
  SELECT *,
         NOT _held AND _served_form IS NOT NULL AS _served,
         _held OR (NOT _held AND _served_form IS NOT NULL) AS _placed
  FROM served
)
SELECT * EXCLUDE (pnu, _code10, current_code, _amb, _candidate, _held, _served_form, _served_ambiguous,
                  _served, _placed),
       CASE WHEN _served THEN 'code_served_edition'
            WHEN NOT _held AND current_code IS NOT NULL AND NOT _amb THEN 'code_superseded_parcel_absent'
            WHEN _held AND current_code IS NOT NULL THEN 'code_superseded'
            WHEN _held THEN 'code_exact'
            ELSE 'unresolved' END AS place_identity_grade,
       CASE WHEN _placed THEN NULL
            WHEN pnu IS NULL THEN 'no_source_code'
            WHEN _amb OR _served_ambiguous THEN 'code_subdivision_ambiguous'
            ELSE 'parcel_absent' END AS pnu_unresolved_reason,
       CASE WHEN _held THEN _candidate WHEN _served THEN _served_form END AS pnu,
       CASE WHEN NOT _placed THEN _candidate END AS pnu_candidate
FROM graded;
@carry@CREATE OR REPLACE TABLE inferred (row_id VARCHAR, pnu VARCHAR, place_lots VARCHAR[],
  place_identity_grade VARCHAR, place_tier VARCHAR, place_accuracy DOUBLE, place_accuracy_state VARCHAR, place_area_as_of DATE,
  place_zone_as_of DATE, place_candidate_count BIGINT, place_probability DOUBLE);
@scored@;
CREATE OR REPLACE MACRO rt_complex_name(n) AS
  nullif(replace(regexp_replace(regexp_replace(coalesce(n, ''), '\([^)]*\)', '', 'g'), '\s+', '', 'g'),
                 '아파트', ''), '');
CREATE OR REPLACE TABLE complex_links AS
WITH asked AS (
  SELECT row_id, pnu_candidate AS lot, legal_dong, rt_complex_name(building_name) AS name
  FROM resolved
  WHERE pnu IS NULL
    AND dataset_slug IN ('real_transaction_apartment_presale', 'real_transaction_apartment_rent',
                         'real_transaction_apartment_trade')
),
projects AS (
  SELECT DISTINCT mgmt_key, pnu, rt_complex_name(cmplx_nm) AS name FROM permits WHERE pnu IS NOT NULL
),
one_dong AS (
  SELECT substr(pnu, 1, 5) AS district, name FROM projects WHERE name IS NOT NULL
  GROUP BY 1, 2 HAVING count(DISTINCT substr(pnu, 1, 10)) = 1
),
hits AS (
  SELECT a.row_id, 1 AS rank, 'lot' AS via, p.mgmt_key
  FROM asked a JOIN projects p ON p.pnu = a.lot
  UNION ALL
  SELECT a.row_id, 2, 'district_lot_name', p.mgmt_key
  FROM asked a JOIN projects p
    ON substr(p.pnu, 1, 5) = substr(a.lot, 1, 5) AND substr(p.pnu, 11) = substr(a.lot, 11) AND p.name = a.name
  UNION ALL
  SELECT a.row_id, 3, 'dong_name', p.mgmt_key
  FROM asked a JOIN projects p ON substr(p.pnu, 1, 10) = a.legal_dong AND p.name = a.name
  UNION ALL
  SELECT a.row_id, 4, 'district_name', p.mgmt_key
  FROM asked a
  JOIN one_dong o ON o.district = substr(a.legal_dong, 1, 5) AND o.name = a.name
  JOIN projects p ON substr(p.pnu, 1, 5) = o.district AND p.name = o.name
),
deciding AS (
  SELECT row_id, min(rank) AS rank FROM hits GROUP BY row_id
)
SELECT h.row_id, min(h.mgmt_key) AS place_complex_key, min(h.via) AS place_complex_via
FROM hits h JOIN deciding d USING (row_id, rank)
GROUP BY h.row_id
HAVING count(DISTINCT h.mgmt_key) = 1;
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
CREATE OR REPLACE TABLE kept.main.a_@side@ AS SELECT p.row_id, any_value(p.dataset_slug) AS dataset_slug, any_value(p.jibun_raw) AS jibun_raw,
          CASE WHEN count(p.pnu) = 0 THEN ['none'] ELSE list(CASE WHEN p.pnu IS NULL THEN 'none' WHEN p.place_tier IS NULL THEN p.pnu || ' named'
                    ELSE concat_ws(' ', p.pnu, p.place_tier, p.place_accuracy, p.place_accuracy_state, coalesce(CAST(p.place_area_as_of AS VARCHAR), '-'),
                                   coalesce(CAST(p.place_zone_as_of AS VARCHAR), '-'), p.place_candidate_count, p.place_probability) END
               ORDER BY p.pnu NULLS LAST) END AS answer,
          list(coalesce(p.pnu, 'none') || ' ' || coalesce(p.place_tier, 'named') ORDER BY p.pnu NULLS LAST) AS placed_on,
          list(p.place_lots ORDER BY p.pnu) FILTER (WHERE p.place_lots IS NOT NULL) AS lots,
          list(p.pnu ORDER BY p.pnu) FILTER (WHERE p.pnu IS NOT NULL) AS pnus,
          any_value(p.attached_via) AS attached_via, any_value(p.place_identity_grade) AS grade,
          any_value(p.place_complex_key) AS complex
        FROM placed p  GROUP BY p.row_id;

--! deals new
SET search_path = '@path@';
CREATE OR REPLACE TABLE deals_raw AS SELECT * FROM kept.main.deals_raw d @which@;
CREATE OR REPLACE MACRO rt_lot_number(jibun, bon) AS CASE WHEN contains(coalesce(jibun, ''), '*') THEN regexp_extract(trim(jibun), '^(산\s*)?([1-9]\d*\*+)$', 2) WHEN coalesce(TRY_CAST(regexp_extract(trim(coalesce(bon, '')), '^\d+$') AS INTEGER), 0) > 0 THEN CAST(TRY_CAST(trim(bon) AS INTEGER) AS VARCHAR) ELSE coalesce(CAST(TRY_CAST(regexp_extract(trim(coalesce(jibun, '')), '^(산\s*)?(\d{1,4})(?:-(\d{1,4}))?$', 2) AS INTEGER) AS VARCHAR), '') END; CREATE OR REPLACE MACRO rt_lot_group(dong, mountain, lot) AS CASE WHEN lot <> '' THEN dong || mountain || length(lot) || left(lot, 1) END; CREATE OR REPLACE MACRO rt_pnu_lot_group(dong, pnu) AS rt_lot_group(dong, substr(pnu, 11, 1), CAST(TRY_CAST(substr(pnu, 12, 4) AS INTEGER) AS VARCHAR));
CREATE OR REPLACE TABLE deals AS
WITH coded AS (
  SELECT d.*, c.source_legal_dong, c.legal_dong,
         concat_ws('|', d.dataset_slug, d.deal_ym, d.row_key) AS row_id,
         trim(coalesce(d.jibun_raw, '')) AS _raw,
         trim(coalesce(d.bonbun, '')) AS _bon,
         trim(coalesce(d.bubun, '')) AS _bu
  FROM deals_raw d
  LEFT JOIN address_codes c ON c._address = rt_address_key(d.address_raw)
),
lots AS (
  SELECT *,
         regexp_matches(_bon, '^\d+$') AND coalesce(TRY_CAST(_bon AS INTEGER), 0) > 0 AS _from_columns
  FROM coded
),
parts AS (
  SELECT *,
         TRY_CAST(rt_lot_number(jibun_raw, bonbun) AS INTEGER) AS _main,
         CASE WHEN _from_columns
              THEN CASE WHEN regexp_matches(_bu, '^\d+$') THEN TRY_CAST(_bu AS INTEGER) ELSE 0 END
              ELSE coalesce(TRY_CAST(nullif(regexp_extract(_raw, '^(산\s*)?(\d{1,4})(?:-(\d{1,4}))?$', 3), '')
                                     AS INTEGER), 0) END AS _sub
  FROM lots
)
SELECT * EXCLUDE (_raw, _bon, _bu, _from_columns, _main, _sub),
       CASE WHEN _main BETWEEN 1 AND 9999 AND _sub <= 9999 AND source_legal_dong IS NOT NULL
            THEN concat(source_legal_dong, CASE WHEN starts_with(_raw, '산') THEN '2' ELSE '1' END,
                        lpad(CAST(_main AS VARCHAR), 4, '0'), lpad(CAST(_sub AS VARCHAR), 4, '0'))
       END AS pnu
FROM parts;
CREATE OR REPLACE TABLE masked_all AS
WITH lots AS (
  SELECT *, trim(coalesce(jibun_raw, '')) AS _raw, trim(coalesce(land_use, '')) AS _zone,
         rt_lot_number(jibun_raw, bonbun) AS _lot
  FROM deals
),
masks AS (
  SELECT *,
         length(_lot) - length(rtrim(_lot, '*')) AS _stars,
         TRY_CAST(rtrim(_lot, '*') AS INTEGER) AS _digits
  FROM lots
  WHERE contains(_lot, '*') AND legal_dong IS NOT NULL
    AND coalesce(share_dealing_type, '') IS DISTINCT FROM '지분'
)
SELECT row_id, dataset_slug, legal_dong AS legal_dong_code,
       starts_with(_raw, '산') AS lot_mountain,
       _digits * CAST(pow(10, _stars) AS INTEGER) AS lot_low,
       _digits * CAST(pow(10, _stars) AS INTEGER) + CAST(pow(10, _stars) AS INTEGER) - 1 AS lot_high,
       CASE WHEN _zone IN ('', '-') THEN NULL
            WHEN suffix(_zone, '지역') OR suffix(_zone, '구역') THEN _zone
            ELSE concat(_zone, '지역') END AS zone,
       CASE WHEN trim(jimok) <> '' THEN trim(jimok) END AS jimok,
       land_area_m2, building_area_m2 AS floor_area_m2, build_year AS building_year, deal_date
FROM masks;
CREATE OR REPLACE TABLE resolved AS
SELECT d.* EXCLUDE (pnu), d.pnu AS named, n.place_id,
       CASE WHEN n.place_id IS NULL THEN 'unresolved' ELSE 'code_exact' END AS place_identity_grade
FROM deals d LEFT JOIN place_numbers n ON n.pnu = d.pnu;
CREATE OR REPLACE TABLE inferred (row_id VARCHAR, lot VARCHAR, lots VARCHAR[],
  place_identity_grade VARCHAR, place_tier VARCHAR, place_accuracy DOUBLE, place_accuracy_state VARCHAR, place_area_as_of DATE,
  place_zone_as_of DATE, place_candidate_count BIGINT, place_probability DOUBLE);
@scored@;
CREATE OR REPLACE MACRO rt_complex_name(n) AS
  nullif(replace(regexp_replace(regexp_replace(coalesce(n, ''), '\([^)]*\)', '', 'g'), '\s+', '', 'g'),
                 '아파트', ''), '');
CREATE OR REPLACE TABLE complex_links AS
WITH asked AS (
  SELECT row_id, legal_dong || substr(named, 11) AS lot, legal_dong, rt_complex_name(building_name) AS name
  FROM resolved
  WHERE place_id IS NULL
    AND dataset_slug IN ('real_transaction_apartment_presale', 'real_transaction_apartment_rent',
                         'real_transaction_apartment_trade')
),
projects AS (
  SELECT DISTINCT p.mgmt_key, coalesce(x.current_code, substr(p.pnu, 1, 10)) || substr(p.pnu, 11) AS pnu,
         rt_complex_name(p.cmplx_nm) AS name
  FROM permits p LEFT JOIN crosswalk x ON x.old_code = substr(p.pnu, 1, 10) WHERE p.pnu IS NOT NULL
),
one_dong AS (
  SELECT substr(pnu, 1, 5) AS district, name FROM projects WHERE name IS NOT NULL
  GROUP BY 1, 2 HAVING count(DISTINCT substr(pnu, 1, 10)) = 1
),
hits AS (
  SELECT a.row_id, 1 AS rank, 'lot' AS via, p.mgmt_key
  FROM asked a JOIN projects p ON p.pnu = a.lot
  UNION ALL
  SELECT a.row_id, 2, 'district_lot_name', p.mgmt_key
  FROM asked a JOIN projects p
    ON substr(p.pnu, 1, 5) = substr(a.lot, 1, 5) AND substr(p.pnu, 11) = substr(a.lot, 11) AND p.name = a.name
  UNION ALL
  SELECT a.row_id, 3, 'dong_name', p.mgmt_key
  FROM asked a JOIN projects p ON substr(p.pnu, 1, 10) = a.legal_dong AND p.name = a.name
  UNION ALL
  SELECT a.row_id, 4, 'district_name', p.mgmt_key
  FROM asked a
  JOIN one_dong o ON o.district = substr(a.legal_dong, 1, 5) AND o.name = a.name
  JOIN projects p ON substr(p.pnu, 1, 5) = o.district AND p.name = o.name
),
deciding AS (
  SELECT row_id, min(rank) AS rank FROM hits GROUP BY row_id
)
SELECT h.row_id, min(h.mgmt_key) AS place_complex_key, min(h.via) AS place_complex_via
FROM hits h JOIN deciding d USING (row_id, rank)
GROUP BY h.row_id
HAVING count(DISTINCT h.mgmt_key) = 1;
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
CREATE OR REPLACE TABLE kept.main.a_@side@ AS SELECT p.row_id, any_value(p.dataset_slug) AS dataset_slug, any_value(p.jibun_raw) AS jibun_raw,
          list(CASE WHEN s.pnu IS NULL THEN 'none' WHEN p.place_tier IS NULL THEN s.pnu || ' named'
                    ELSE concat_ws(' ', s.pnu, p.place_tier, p.place_accuracy, p.place_accuracy_state, coalesce(CAST(p.place_area_as_of AS VARCHAR), '-'),
                                   coalesce(CAST(p.place_zone_as_of AS VARCHAR), '-'), p.place_candidate_count, p.place_probability) END
               ORDER BY s.pnu NULLS LAST) AS answer,
          list(coalesce(s.pnu, 'none') || ' ' || coalesce(p.place_tier, 'named') ORDER BY s.pnu NULLS LAST) AS placed_on,
          list(p.place_lots ORDER BY s.pnu) FILTER (WHERE p.place_lots IS NOT NULL) AS lots,
          list(s.pnu ORDER BY s.pnu) FILTER (WHERE s.pnu IS NOT NULL) AS pnus,
          NULL::VARCHAR AS attached_via, any_value(p.place_identity_grade) AS grade,
          any_value(p.place_complex_key) AS complex
        FROM placed p LEFT JOIN served s USING (place_id) GROUP BY p.row_id;

--! carry
CREATE TABLE IF NOT EXISTS kept.old.carry AS FROM kept.old.reached LIMIT 0;
INSERT INTO kept.old.carry FROM kept.old.reached WHERE source_pnu NOT IN (SELECT source_pnu FROM kept.old.carry)
  AND source_pnu IN (SELECT pnu_candidate FROM resolved WHERE pnu_candidate NOT IN (SELECT pnu FROM parcels));

--! pairs
WITH l AS (
  SELECT row_id, legal_dong_code AS dong, CASE WHEN lot_mountain THEN '2' ELSE '1' END AS mtn, lot_low, lot_high,
         TRY_CAST(land_area_m2 AS @area@) AS area_l, zone AS zone_l, jimok AS jimok_l, deal_date AS deal_date_l,
         TRY_CAST(building_year AS INTEGER) AS building_year_l, TRY_CAST(floor_area_m2 AS @area@) AS floor_area_l
  FROM masked WHERE deal_date IS NOT NULL AND lot_low IS NOT NULL
),
binned AS (
  SELECT l.*, unnest(range(CAST(floor(lot_low / 10) AS INTEGER), CAST(floor(lot_high / 10) AS INTEGER) + 1)) AS _bin
  FROM l
),
pairs AS (
  SELECT b.row_id, c.candidate, c.lots, c.area_as_of, c.zone_as_of, b.area_l, b.zone_l, b.jimok_l, b.deal_date_l,
         b.building_year_l, b.floor_area_l, c.area AS area_r, c.zone AS zone_r, c.jimok AS jimok_r,
         c.sold_on AS sold_on_r, c.owner_file_end AS owner_file_end_r, c.years AS years_r, c.floors AS floors_r,
         c.floor_sum AS floor_sum_r
  FROM binned b JOIN score_candidates c
    ON c.dong = b.dong AND c.mtn = b.mtn AND c._bin = b._bin AND c.bon >= b.lot_low AND c.bon_max <= b.lot_high
   AND c.valid_from <= b.deal_date_l AND b.deal_date_l < c.valid_to
)

--! twice
CREATE OR REPLACE TEMP VIEW masked AS SELECT * FROM masked_all WHERE dataset_slug IN ('real_transaction_commercial_trade', 'real_transaction_detached_house_trade', 'real_transaction_industrial_trade', 'real_transaction_land_trade');
CREATE TABLE IF NOT EXISTS kept.main.recounted AS
WITH sold AS (
  SELECT DISTINCT true AS was, v.dong, v.mtn, s.pnu AS land, unnest(s.sold_on) AS day
  FROM kept.day.score_sold s JOIN (SELECT DISTINCT pnu, dong, mtn FROM kept.day.score_versions) v USING (pnu)
  UNION ALL
  SELECT DISTINCT false, v.dong, v.mtn, s.lot, unnest(s.sold_on)
  FROM kept.code.score_sold s JOIN (SELECT DISTINCT lot, dong, mtn FROM kept.code.score_versions) v USING (lot)
)
SELECT dong, mtn, day, count(*) FILTER (WHERE was) AS before, count(*) FILTER (WHERE NOT was) AS after FROM sold GROUP BY dong, mtn, day
HAVING (before BETWEEN 2 AND 6) <> (after BETWEEN 2 AND 6);
CREATE OR REPLACE TABLE kept.main.twice_@side@ AS @pairs@,
few AS MATERIALIZED (SELECT DISTINCT row_id, candidate, lots, m.legal_dong_code AS dong, CASE WHEN m.lot_mountain THEN '2' ELSE '1' END AS mtn, CASE WHEN contains(candidate, '@') AND NOT contains(candidate, '@s') THEN sold_on_r[1] END AS day FROM pairs JOIN masked m USING (row_id))
SELECT row_id, bool_or(t.lot IS NOT NULL) AS twice, count(DISTINCT lot) > count(DISTINCT coalesce(x.current_code, substr(lot, 1, 10)) || substr(lot, 11)) AS gone, any_value(again) AS again,
  any_value(recounted) AS recounted
FROM (SELECT DISTINCT row_id, unnest(lots) AS lot FROM few) LEFT JOIN twice_written t USING (lot) LEFT JOIN crosswalk x ON x.old_code = substr(lot, 1, 10)
JOIN (SELECT row_id, count(*) > count(DISTINCT lots) AS again, bool_or(r.after IS NOT NULL) AS recounted FROM few LEFT JOIN recounted r USING (dong, mtn, day) GROUP BY row_id) USING (row_id) GROUP BY row_id;

--! written
WHERE NOT contains(coalesce(jibun_raw, ''), '*') AND hash(concat_ws('|', dataset_slug, deal_ym, row_key)) % @slices@ = @at@

--! masked
WHERE contains(coalesce(jibun_raw, ''), '*') AND hash(concat_ws('|', dataset_slug, deal_ym, row_key)) % @slices@ = @at@

--! differing
SEMI JOIN kept.main.met m ON m.row_id = concat_ws('|', d.dataset_slug, d.deal_ym, d.row_key) AND m.what NOT IN ('같음', '땅 없이 여러 줄이던 것')

--! met
SET search_path = 'kept.main';
CREATE OR REPLACE TABLE met AS SELECT row_id, o.dataset_slug, contains(coalesce(o.jibun_raw, ''), '*') AS masked,
  CASE WHEN o.answer = n.answer THEN CASE WHEN len(o.placed_on) > len(n.placed_on) THEN '땅 없이 여러 줄이던 것' ELSE '같음' END
       WHEN o.answer = ['none'] THEN '늘어남' WHEN n.answer = ['none'] THEN '없어짐'
       WHEN o.placed_on = n.placed_on THEN '수만 다름' WHEN o.pnus = n.pnus THEN '등급만 다름' ELSE '달라짐' END AS what,
  o.lots IS DISTINCT FROM n.lots AS lots_differ, o.answer = ['none'] AND n.answer = ['none'] AND o.complex IS DISTINCT FROM n.complex AS complex_differs,
  o.answer = ['none'] AND n.answer = ['none'] AND o.complex IS NOT NULL AND n.complex IS NULL AS complex_lost
FROM kept.main.a_old o JOIN kept.main.a_new n USING (row_id);

--! unexplained
SET search_path = 'kept.main';
CREATE OR REPLACE TABLE unexplained AS SELECT row_id FROM a_day d JOIN a_new n USING (row_id) WHERE d.answer IS DISTINCT FROM n.answer;

--! unexplained deals
SEMI JOIN kept.main.unexplained u ON u.row_id = concat_ws('|', d.dataset_slug, d.deal_ym, d.row_key)

--! fits
SET search_path = 'kept.main';
CREATE OR REPLACE TABLE moved AS SELECT row_id, what FROM met WHERE masked AND what IN ('늘어남', '없어짐', '달라짐');
SET search_path = 'kept.old,kept.main';
CREATE OR REPLACE TEMP VIEW masked AS SELECT * FROM masked_all WHERE row_id IN (SELECT row_id FROM kept.main.moved);
CREATE OR REPLACE TABLE kept.main.candidates_old AS @pairs@
SELECT row_id, count(DISTINCT candidate) FILTER (WHERE coalesce(abs(area_l - area_r) < 0.05, true)) AS fitting FROM pairs GROUP BY row_id;
CREATE OR REPLACE TABLE kept.main.sold_old AS @pairs@
SELECT DISTINCT row_id, lots[1] AS lot FROM pairs WHERE len(lots) = 1 AND abs(area_l - area_r) < 0.05 AND (jimok_l IS NULL OR jimok_l = jimok_r)
  AND (zone_l IS NULL OR zone_l = zone_r OR (zone_l = '관리지역' AND zone_r IN ('계획관리지역', '생산관리지역', '보전관리지역')))
  AND len(list_filter(coalesce(sold_on_r, []), lambda x: date_diff('day', deal_date_l, x) BETWEEN 0 AND 120)) > 0;
SET search_path = 'kept.new,kept.main';
CREATE OR REPLACE TEMP VIEW masked AS SELECT * FROM masked_all WHERE row_id IN (SELECT row_id FROM kept.main.moved);
CREATE OR REPLACE TABLE kept.main.candidates_new AS @pairs@,
owned AS (
  SELECT row_id, candidate, any_value(lots) AS lots, any_value(coalesce(abs(area_l - area_r) < 0.05, true)) AS fits,
         bool_and(coalesce(o.last_change < deal_date_l - 60 AND deal_date_l + 400 <= o.known_until, false)) AS unsold
  FROM (SELECT *, unnest(lots) AS lot FROM pairs) LEFT JOIN score_owner_changed o USING (lot) GROUP BY row_id, candidate
)
SELECT row_id, list(DISTINCT lots) AS lots, count(*) FILTER (WHERE fits) AS fitting, count(*) FILTER (WHERE fits AND NOT unsold) AS open
FROM owned GROUP BY row_id;
CREATE OR REPLACE TABLE kept.main.sold_new AS @pairs@
SELECT DISTINCT row_id, lots[1] AS lot FROM pairs WHERE len(lots) = 1 AND abs(area_l - area_r) < 0.05 AND (jimok_l IS NULL OR jimok_l = jimok_r)
  AND (zone_l IS NULL OR zone_l = zone_r OR (zone_l = '관리지역' AND zone_r IN ('계획관리지역', '생산관리지역', '보전관리지역')))
  AND len(list_filter(coalesce(sold_on_r, []), lambda x: date_diff('day', deal_date_l, x) BETWEEN 0 AND 120)) > 0;
SET search_path = 'kept.main';
CREATE OR REPLACE TEMP MACRO marked(name, fits) AS name || CASE WHEN fits THEN '○' WHEN NOT fits THEN '×' END;
CREATE OR REPLACE TABLE fits AS
WITH units AS (
  SELECT DISTINCT 'old' AS side, row_id, coalesce(place_lots, [pnu]) AS numbers FROM kept.old.placed SEMI JOIN moved USING (row_id) WHERE pnu IS NOT NULL
  UNION ALL
  SELECT DISTINCT 'new', p.row_id, coalesce(p.place_lots, [s.pnu]) FROM kept.new.placed p JOIN served s USING (place_id) SEMI JOIN moved m ON m.row_id = p.row_id
),
members AS (
  SELECT u.side, u.row_id, u.numbers, coalesce(n.place_id, coalesce(x.current_code, substr(u.number, 1, 10)) || substr(u.number, 11)) AS lot
  FROM (SELECT *, unnest(numbers) AS number FROM units) u LEFT JOIN (FROM kept.new.place_numbers WHERE pnu IN (SELECT unnest(numbers) FROM units)) n ON n.pnu = u.number
  LEFT JOIN crosswalk x ON x.old_code = substr(u.number, 1, 10)
),
asked AS (SELECT DISTINCT m.lot, d.* FROM members m JOIN kept.new.masked_all d USING (row_id)),
said AS (
  SELECT a.row_id, a.lot, h.pnu, h.land_category, h.area_m2, TRY_CAST(h.moved_at AS DATE) AS since
  FROM asked a JOIN kept.new.land_history h USING (lot)
  WHERE TRY_CAST(h.moved_at AS DATE) <= a.deal_date AND a.deal_date < coalesce(TRY_CAST(nullif(h.erased_at, '9999-12-31') AS DATE), DATE '9999-12-31')
  UNION ALL
  SELECT a.row_id, a.lot, c.pnu, c.land_category, c.area_m2, DATE '0001-01-01'
  FROM asked a JOIN kept.new.land c USING (lot) WHERE a.lot NOT IN (SELECT lot FROM kept.new.land_history SEMI JOIN asked USING (lot))
),
by_lot AS (
  SELECT a.row_id, a.lot,
         coalesce(bool_or(coalesce(x.current_code, substr(s.pnu, 1, 10)) = a.legal_dong_code AND (substr(s.pnu, 11, 1) = '2') = a.lot_mountain
                          AND TRY_CAST(substr(s.pnu, 12, 4) AS INTEGER) BETWEEN a.lot_low AND a.lot_high), false) AS number,
         coalesce(bool_or(abs(s.area_m2 - a.land_area_m2) < 0.05), false) AS whole_area, max_by(s.area_m2, s.since) AS area,
         coalesce(bool_or(s.land_category = a.jimok), false) AS jimok,
         count(DISTINCT coalesce(x.current_code, substr(s.pnu, 1, 10)) || substr(s.pnu, 11)) > 1 AS two_numbers
  FROM asked a LEFT JOIN said s ON s.row_id = a.row_id AND s.lot = a.lot LEFT JOIN crosswalk x ON x.old_code = substr(s.pnu, 1, 10)
  GROUP BY a.row_id, a.lot
),
zones AS (
  SELECT lot, any_value(zone_name_1 ORDER BY data_reference_date DESC NULLS LAST, pnu) AS zone FROM kept.new.land SEMI JOIN asked USING (lot) GROUP BY lot
),
by_unit AS (
  SELECT m.side, m.row_id, list_sort(list(m.lot)) AS lots, concat_ws(' ', marked('앞자리', bool_and(b.number)),
      CASE WHEN any_value(d.land_area_m2) IS NOT NULL THEN marked('면적', CASE WHEN count(*) = 1 THEN bool_and(b.whole_area) ELSE coalesce(abs(sum(b.area) - any_value(d.land_area_m2)) < 0.05, false) END) END,
      CASE WHEN any_value(d.jimok) IS NOT NULL THEN marked('지목', bool_and(b.jimok)) END,
      CASE WHEN any_value(d.zone) IS NOT NULL THEN marked('용도', bool_and(coalesce(z.zone = d.zone OR (d.zone = '관리지역' AND z.zone IN ('계획관리지역', '생산관리지역', '보전관리지역')), false))) END,
      marked('이전일', bool_and(len(list_filter(coalesce(o.sold_on, []), lambda x: date_diff('day', d.deal_date, x) BETWEEN 0 AND 120)) > 0)),
      CASE WHEN any_value(d.building_year) IS NOT NULL THEN marked('건축연도', bool_or(list_contains(coalesce(t.years, []), TRY_CAST(d.building_year AS INTEGER)))) END,
      CASE WHEN any_value(d.floor_area_m2) IS NOT NULL THEN marked('건물면적', bool_or(len(list_filter(coalesce(t.floors, []), lambda f: abs(f - TRY_CAST(d.floor_area_m2 AS DOUBLE)) < 0.05)) > 0)
        OR coalesce(abs(sum(t.floor_sum) - any_value(TRY_CAST(d.floor_area_m2 AS DOUBLE))) < 0.05, false)) END) AS marks,
    bool_or(b.two_numbers) AS two_numbers
  FROM members m JOIN kept.new.masked_all d USING (row_id) JOIN by_lot b ON b.row_id = m.row_id AND b.lot = m.lot
  LEFT JOIN zones z ON z.lot = m.lot LEFT JOIN (FROM kept.new.score_sold SEMI JOIN asked USING (lot)) o ON o.lot = m.lot
  LEFT JOIN (FROM kept.new.score_titles SEMI JOIN asked USING (lot)) t ON t.lot = m.lot
  GROUP BY m.side, m.row_id, m.numbers
),
best AS (
  SELECT u.side, u.row_id, any_value(u.marks ORDER BY len(string_split(u.marks, '○')) DESC, u.marks) AS marks, bool_or(coalesce(list_contains(c.lots, u.lots), false)) AS still, bool_or(u.two_numbers) AS two_numbers, bool_or(len(u.lots) > 1) AS several
  FROM by_unit u LEFT JOIN candidates_new c USING (row_id) GROUP BY u.side, u.row_id
)
SELECT m.row_id, CASE WHEN o.pnus IS NOT NULL THEN split_part(o.placed_on[1], ' ', 2) END AS old_tier, CASE WHEN n.pnus IS NOT NULL THEN split_part(n.placed_on[1], ' ', 2) END AS new_tier,
  CASE WHEN m.what = '달라짐' THEN list_has_any(o.pnus, n.pnus) END AS shares_a_lot,
  CASE WHEN m.what = '없어짐' THEN CASE WHEN m.row_id IN (SELECT row_id FROM kept.new.inferred) THEN '맞는 땅이 지금은 없는 지번'
    WHEN cn.row_id IS NULL THEN '그 지번대에 후보가 없음' WHEN cn.fitting = 0 THEN '넓이가 맞는 후보가 없음'
    WHEN cn.open = 0 THEN '넓이가 맞는 땅은 그 무렵 주인이 그대로임' ELSE '넓이가 맞는 후보가 있으나 확률이 낮음' END END AS why,
  CASE WHEN m.what = '없어짐' THEN least(coalesce(co.fitting, 0), 9) END AS old_candidates, CASE WHEN m.what = '없어짐' THEN least(coalesce(cn.fitting, 0), 9) END AS new_candidates,
  bo.still AS old_land_still_a_candidate, bo.two_numbers AS old_land_under_two_numbers, bo.several AS old_land_of_several_parcels, bo.marks AS old_fits, bn.marks AS new_fits
FROM moved m JOIN a_old o USING (row_id) JOIN a_new n USING (row_id) LEFT JOIN candidates_old co USING (row_id) LEFT JOIN candidates_new cn USING (row_id)
LEFT JOIN (SELECT * FROM best WHERE side = 'old') bo USING (row_id) LEFT JOIN (SELECT * FROM best WHERE side = 'new') bn USING (row_id);
CREATE OR REPLACE TABLE sold_to AS SELECT row_id, min(pnu) AS pnu FROM (
  SELECT row_id, coalesce(d.shown_pnu, lot) AS land, d.shown_pnu AS pnu FROM sold_old LEFT JOIN doored d ON d.pnu = lot
  UNION ALL SELECT row_id, coalesce(s.pnu, lot), s.pnu FROM sold_new LEFT JOIN served s ON s.place_id = lot)
GROUP BY row_id HAVING count(DISTINCT land) = 1 AND count(pnu) > 0;
CREATE OR REPLACE TABLE judged AS SELECT row_id, t.pnu IS NOT NULL AS known, coalesce(list_contains(o.pnus, t.pnu), false) AS old_right,
  coalesce(list_contains(n.pnus, t.pnu), false) AS new_right
FROM moved JOIN a_old o USING (row_id) JOIN a_new n USING (row_id) LEFT JOIN sold_to t USING (row_id);
CREATE OR REPLACE TABLE told AS
WITH steps AS (
  SELECT m.row_id, m.dataset_slug, m.masked, o.answer IS DISTINCT FROM d.answer AS s0, u.row_id IS NOT NULL AND d.answer IS DISTINCT FROM c.answer AS s1,
         u.row_id IS NOT NULL AND c.answer IS DISTINCT FROM f.answer AS s2, u.row_id IS NOT NULL AND f.answer IS DISTINCT FROM n.answer AS s3,
         o.attached_via AS via, a.source_legal_dong, coalesce(td.twice, false) OR coalesce(tc.twice, false) AS twice, coalesce(td.again, false) AS again, coalesce(td.gone, false) AS gone,
         coalesce(td.recounted, false) OR coalesce(tc.recounted, false) AS recounted,
         o.pnus AS was, n.pnus AS now, d.answer = ['none'] AS day_none, o.grade AS old_grade, n.grade AS new_grade
  FROM met m JOIN a_old o USING (row_id) JOIN a_new n USING (row_id) JOIN a_day d USING (row_id) JOIN kept.old.deals a USING (row_id)
  LEFT JOIN unexplained u USING (row_id) LEFT JOIN a_code c USING (row_id) LEFT JOIN a_full f USING (row_id)
  LEFT JOIN twice_day td USING (row_id) LEFT JOIN twice_code tc USING (row_id)
),
reasons AS (SELECT *, concat_ws(' + ', CASE WHEN s0 THEN '같은 날 두 줄인 토지이동이력' END,
  CASE WHEN NOT s1 THEN NULL WHEN via IS NOT NULL THEN '계보를 따라갔던 것'
       WHEN NOT masked AND day_none AND source_legal_dong IN (SELECT amb_code FROM ambiguous) THEN '갈라진 동을 찾음'
       WHEN masked AND twice THEN '대장의 옛 번호 줄이 제 땅에 붙음' WHEN masked AND gone THEN '지금 없는 땅이 두 번호로 적혀 후보가 둘이던 것'
       WHEN masked AND again THEN '한 묶음이 두 날에 팔려 후보가 둘이던 것'
       WHEN masked AND recounted THEN '그날 팔린 땅을 다 세니 묶음이 없어지거나 생김' ELSE '모름' END,
  CASE WHEN s2 THEN '문이 아는 번호(지번이 바뀐 땅)' END,
  CASE WHEN s3 THEN CASE WHEN source_legal_dong IN (SELECT code FROM whole_dongs) THEN '지번 하나에 땅이 둘(문은 고르지 않음)'
                         ELSE '합쳐진 동의 옛 번호(문은 잇지 않음)' END END) AS reason FROM steps)
SELECT row_id, reason, CASE WHEN contains(reason, '모름') THEN concat_ws(' ', dataset_slug, old_grade, new_grade, len(was), len(now),
    CASE WHEN was = now THEN 'same lots' WHEN list_has_any(was, now) THEN 'some lots' END,
    CASE WHEN source_legal_dong IN (SELECT amb_code FROM ambiguous) THEN 'split' END,
    CASE WHEN source_legal_dong IN (SELECT code FROM whole_dongs) THEN 'whole' END,
    CASE WHEN source_legal_dong IN (SELECT old_code FROM crosswalk) THEN 'former' END) END AS unknown
FROM reasons;

--! unknown deals
SEMI JOIN (SELECT row_id FROM kept.main.told WHERE contains(reason, '모름') OR contains(reason, '후보가 둘이던 것') OR contains(reason, '그날 팔린 땅')
  ORDER BY contains(reason, '모름') DESC, row_id IN (SELECT row_id FROM kept.main.moved) DESC, hash(row_id) LIMIT 20) u ON u.row_id = concat_ws('|', d.dataset_slug, d.deal_ym, d.row_key)

--! listed
CREATE OR REPLACE TABLE kept.main.listed_@side@_@most@ AS SELECT row_id, @lot@ AS lot, place_probability AS p, place_candidate_count AS n FROM inferred;
CREATE OR REPLACE TEMP VIEW masked AS SELECT * FROM masked_all WHERE dataset_slug IN ('real_transaction_commercial_trade', 'real_transaction_detached_house_trade', 'real_transaction_industrial_trade', 'real_transaction_land_trade');
CREATE OR REPLACE TABLE kept.main.faced_@side@ AS @pairs@
SELECT DISTINCT row_id, candidate, CASE WHEN contains(candidate, '@s') THEN '부속지번 묶음' WHEN contains(candidate, '@') THEN '같은 날 묶음' ELSE '한 필지' END AS kind, m.legal_dong_code AS dong, CASE WHEN m.lot_mountain THEN '2' ELSE '1' END AS mtn, CASE WHEN contains(candidate, '@') AND NOT contains(candidate, '@s') THEN sold_on_r[1] END AS day,
  [coalesce(CAST(round(area_r, 6) AS VARCHAR), ''), coalesce(CAST(round(floor_sum_r, 6) AS VARCHAR), ''), coalesce(CAST(concat_ws(' ', area_r, floor_sum_r) AS VARCHAR), ''), coalesce(CAST(CASE WHEN area_l IS NULL OR area_r IS NULL THEN 0 WHEN abs(area_l - area_r) < 0.05 THEN 1 WHEN abs(area_l - area_r) <= 0.01 * area_r THEN 2 WHEN abs(area_l - area_r) <= 0.05 * area_r THEN 3 ELSE 4 END AS VARCHAR), ''), coalesce(CAST(CASE WHEN floor_area_l IS NULL THEN 0 WHEN abs(floor_sum_r - floor_area_l) < 0.05 OR len(list_filter(coalesce(floors_r, []), lambda f: abs(f - floor_area_l) < 0.05)) > 0 THEN 1 WHEN abs(floor_sum_r - floor_area_l) <= 0.02 * floor_area_l THEN 2 ELSE 3 END AS VARCHAR), ''), coalesce(CAST(zone_r AS VARCHAR), ''), coalesce(CAST(jimok_r AS VARCHAR), ''), coalesce(CAST(list_sort(sold_on_r) AS VARCHAR), ''), coalesce(CAST(list_sort(years_r) AS VARCHAR), ''), coalesce(CAST(list_sort(floors_r) AS VARCHAR), '')] AS worth FROM pairs JOIN masked m USING (row_id);

--! told
SET search_path = 'kept.main';
UPDATE told SET reason = replace(reason, '모름', '넓이를 더한 끝자리가 문턱을 가름') WHERE contains(reason, '모름')
  AND row_id IN (SELECT row_id FROM a_dayx x JOIN a_exact e USING (row_id) WHERE x.answer = e.answer);
CREATE OR REPLACE TABLE cut AS
WITH five AS (
  SELECT row_id, true AS was, coalesce(s.pnu, l.lot) AS land, s.pnu IS NOT NULL AS stands, l.n FROM listed_day_5 l LEFT JOIN places s ON s.pnu = l.lot
  UNION ALL SELECT row_id, false, coalesce(s.pnu, l.lot), s.pnu IS NOT NULL, l.n FROM listed_new_5 l LEFT JOIN places s ON s.place_id = l.lot
),
every AS (
  SELECT *, count(*) OVER (PARTITION BY row_id, was, p) AS same FROM (
    SELECT row_id, true AS was, l.lot AS land, l.p FROM listed_day_99 l
    UNION ALL SELECT row_id, false, coalesce(s.pnu, l.lot), l.p FROM listed_new_99 l LEFT JOIN places s ON s.place_id = l.lot)
),
moved_lands AS (SELECT row_id, land, bool_or(was) AS was, any_value(stands) AS stands FROM five GROUP BY row_id, land HAVING count(DISTINCT was) = 1)
SELECT f.row_id, any_value(f.said) || ': ' || string_agg((CASE WHEN m.was THEN '빠진 ' ELSE '든 ' END) || (CASE WHEN m.stands THEN '지금 있는 땅 ' ELSE '지금 없는 땅 ' END)
    || coalesce(o.p || '(같은 값 ' || o.same || ')', '없음') || ' -> ' || coalesce(n.p || '(같은 값 ' || n.same || ')', '없음'), ', ' ORDER BY m.was DESC, m.stands DESC, o.p, n.p) AS said
FROM (SELECT row_id, '후보 ' || coalesce(max(n) FILTER (WHERE was), 0) || ' -> ' || coalesce(max(n) FILTER (WHERE NOT was), 0) || ', 그 가운데 지금 없는 땅 '
        || count(*) FILTER (WHERE was AND NOT stands) || ' -> ' || count(*) FILTER (WHERE NOT was AND NOT stands) AS said FROM five GROUP BY row_id) f
JOIN moved_lands m USING (row_id) LEFT JOIN every o ON o.row_id = f.row_id AND o.land = m.land AND o.was
LEFT JOIN every n ON n.row_id = f.row_id AND n.land = m.land AND NOT n.was GROUP BY f.row_id;
CREATE OR REPLACE TABLE faced AS
WITH every AS (
  SELECT row_id, candidate, any_value(kind) AS kind, any_value(dong) AS dong, any_value(mtn) AS mtn, any_value(day) AS day, bool_or(was) AS had, bool_or(NOT was) AS has,
    any_value(worth) FILTER (WHERE was) AS worth_was, any_value(worth) FILTER (WHERE NOT was) AS worth_is
  FROM (SELECT *, true AS was FROM faced_day UNION ALL SELECT *, false FROM faced_new) GROUP BY row_id, candidate
),
kinds AS (
  SELECT row_id, kind || ' ' || count(*) FILTER (WHERE had) || ' -> ' || count(*) FILTER (WHERE has)
    || coalesce(' [값이 달라진 후보: ' || nullif(concat_ws(', ', '넓이 ' || nullif(count(*) FILTER (WHERE worth_was[1] <> worth_is[1]), 0), '건물 넓이의 합 ' || nullif(count(*) FILTER (WHERE worth_was[2] <> worth_is[2]), 0), '더한 넓이의 끝자리 ' || nullif(count(*) FILTER (WHERE worth_was[3] <> worth_is[3]), 0), '땅 넓이의 단계 ' || nullif(count(*) FILTER (WHERE worth_was[4] <> worth_is[4]), 0), '건물 넓이의 단계 ' || nullif(count(*) FILTER (WHERE worth_was[5] <> worth_is[5]), 0), '용도 ' || nullif(count(*) FILTER (WHERE worth_was[6] <> worth_is[6]), 0), '지목 ' || nullif(count(*) FILTER (WHERE worth_was[7] <> worth_is[7]), 0), '이전일 ' || nullif(count(*) FILTER (WHERE worth_was[8] <> worth_is[8]), 0), '건축연도 ' || nullif(count(*) FILTER (WHERE worth_was[9] <> worth_is[9]), 0), '건물면적 ' || nullif(count(*) FILTER (WHERE worth_was[10] <> worth_is[10]), 0)), '') || ']', '')
    || coalesce(' [그날 팔린 땅: ' || string_agg(DISTINCT r.before || ' -> ' || r.after, ', ') FILTER (WHERE had <> has) || ']', '') AS said
  FROM every LEFT JOIN recounted r USING (dong, mtn, day) GROUP BY row_id, kind
)
SELECT row_id, string_agg(said, ', ' ORDER BY said) AS said FROM kinds GROUP BY row_id;
--=
SELECT masked, what, reason, unknown, cut.said AS cut, faced.said AS faced, fits.* EXCLUDE (row_id), count(*) AS deals, count(*) FILTER (WHERE lots_differ) AS lots_differ,
  count(*) FILTER (WHERE complex_differs) AS complex_differs, count(*) FILTER (WHERE complex_lost) AS complex_lost, count(*) FILTER (WHERE known) AS known, count(*) FILTER (WHERE old_right) AS old_right, count(*) FILTER (WHERE new_right) AS new_right, count(*) FILTER (WHERE old_right AND new_right) AS both_right
FROM met LEFT JOIN told USING (row_id) LEFT JOIN fits USING (row_id) LEFT JOIN judged USING (row_id) LEFT JOIN cut USING (row_id) LEFT JOIN faced USING (row_id) GROUP BY ALL ORDER BY ALL

--! lots both
CREATE SCHEMA kept.both;
SET search_path = 'kept.both,kept.main';
CREATE TABLE score_candidates AS
SELECT n.* REPLACE ({'d': n.area, 'x': e.area} AS area, {'d': n.floors, 'x': e.floors} AS floors, {'d': n.floor_sum, 'x': e.floor_sum} AS floor_sum)
FROM kept.new.score_candidates n JOIN kept.exact.score_candidates e ON e.candidate = n.candidate AND e.lots = n.lots;
CREATE TABLE kept.main.edges (row_id VARCHAR, kind VARCHAR, lot VARCHAR, apart DECIMAL(38, 6), land_was TINYINT, land_is TINYINT, floor_was TINYINT, floor_is TINYINT, sold BOOLEAN);
--=
SELECT (SELECT count(*) FROM score_candidates) AS score_candidates, (SELECT count(*) FROM kept.new.score_candidates) AS of_the_new, (SELECT count(*) FROM kept.exact.score_candidates) AS of_the_exact,
  (SELECT count(*) FROM score_candidates WHERE area.d <> CAST(area.x AS DOUBLE)) AS lands_added_off, (SELECT count(*) FROM score_candidates WHERE floor_sum.d <> CAST(floor_sum.x AS DOUBLE)) AS buildings_added_off

--! edges
SET search_path = '@path@';
CREATE OR REPLACE TABLE deals_raw AS SELECT * FROM kept.main.deals_raw d @which@;
CREATE OR REPLACE MACRO rt_lot_number(jibun, bon) AS CASE WHEN contains(coalesce(jibun, ''), '*') THEN regexp_extract(trim(jibun), '^(산\s*)?([1-9]\d*\*+)$', 2) WHEN coalesce(TRY_CAST(regexp_extract(trim(coalesce(bon, '')), '^\d+$') AS INTEGER), 0) > 0 THEN CAST(TRY_CAST(trim(bon) AS INTEGER) AS VARCHAR) ELSE coalesce(CAST(TRY_CAST(regexp_extract(trim(coalesce(jibun, '')), '^(산\s*)?(\d{1,4})(?:-(\d{1,4}))?$', 2) AS INTEGER) AS VARCHAR), '') END; CREATE OR REPLACE MACRO rt_lot_group(dong, mountain, lot) AS CASE WHEN lot <> '' THEN dong || mountain || length(lot) || left(lot, 1) END; CREATE OR REPLACE MACRO rt_pnu_lot_group(dong, pnu) AS rt_lot_group(dong, substr(pnu, 11, 1), CAST(TRY_CAST(substr(pnu, 12, 4) AS INTEGER) AS VARCHAR));
CREATE OR REPLACE TABLE deals AS
WITH coded AS (
  SELECT d.*, c.source_legal_dong, c.legal_dong,
         concat_ws('|', d.dataset_slug, d.deal_ym, d.row_key) AS row_id,
         trim(coalesce(d.jibun_raw, '')) AS _raw,
         trim(coalesce(d.bonbun, '')) AS _bon,
         trim(coalesce(d.bubun, '')) AS _bu
  FROM deals_raw d
  LEFT JOIN address_codes c ON c._address = rt_address_key(d.address_raw)
),
lots AS (
  SELECT *,
         regexp_matches(_bon, '^\d+$') AND coalesce(TRY_CAST(_bon AS INTEGER), 0) > 0 AS _from_columns
  FROM coded
),
parts AS (
  SELECT *,
         TRY_CAST(rt_lot_number(jibun_raw, bonbun) AS INTEGER) AS _main,
         CASE WHEN _from_columns
              THEN CASE WHEN regexp_matches(_bu, '^\d+$') THEN TRY_CAST(_bu AS INTEGER) ELSE 0 END
              ELSE coalesce(TRY_CAST(nullif(regexp_extract(_raw, '^(산\s*)?(\d{1,4})(?:-(\d{1,4}))?$', 3), '')
                                     AS INTEGER), 0) END AS _sub
  FROM lots
)
SELECT * EXCLUDE (_raw, _bon, _bu, _from_columns, _main, _sub),
       CASE WHEN _main BETWEEN 1 AND 9999 AND _sub <= 9999 AND source_legal_dong IS NOT NULL
            THEN concat(source_legal_dong, CASE WHEN starts_with(_raw, '산') THEN '2' ELSE '1' END,
                        lpad(CAST(_main AS VARCHAR), 4, '0'), lpad(CAST(_sub AS VARCHAR), 4, '0'))
       END AS pnu
FROM parts;
CREATE OR REPLACE TABLE masked_all AS
WITH lots AS (
  SELECT *, trim(coalesce(jibun_raw, '')) AS _raw, trim(coalesce(land_use, '')) AS _zone,
         rt_lot_number(jibun_raw, bonbun) AS _lot
  FROM deals
),
masks AS (
  SELECT *,
         length(_lot) - length(rtrim(_lot, '*')) AS _stars,
         TRY_CAST(rtrim(_lot, '*') AS INTEGER) AS _digits
  FROM lots
  WHERE contains(_lot, '*') AND legal_dong IS NOT NULL
    AND coalesce(share_dealing_type, '') IS DISTINCT FROM '지분'
)
SELECT row_id, dataset_slug, legal_dong AS legal_dong_code,
       starts_with(_raw, '산') AS lot_mountain,
       _digits * CAST(pow(10, _stars) AS INTEGER) AS lot_low,
       _digits * CAST(pow(10, _stars) AS INTEGER) + CAST(pow(10, _stars) AS INTEGER) - 1 AS lot_high,
       CASE WHEN _zone IN ('', '-') THEN NULL
            WHEN suffix(_zone, '지역') OR suffix(_zone, '구역') THEN _zone
            ELSE concat(_zone, '지역') END AS zone,
       CASE WHEN trim(jimok) <> '' THEN trim(jimok) END AS jimok,
       land_area_m2, building_area_m2 AS floor_area_m2, build_year AS building_year, deal_date
FROM masks;
CREATE OR REPLACE TEMP VIEW masked AS SELECT * FROM masked_all WHERE dataset_slug IN ('real_transaction_commercial_trade', 'real_transaction_detached_house_trade', 'real_transaction_industrial_trade', 'real_transaction_land_trade');
INSERT INTO kept.main.edges @pairs@,
levels AS (
  SELECT *, abs(area_l_x - area_r.x) AS apart, CASE WHEN area_l IS NULL OR area_r.d IS NULL THEN 0 WHEN abs(area_l - area_r.d) < 0.05 THEN 1 WHEN abs(area_l - area_r.d) <= 0.01 * area_r.d THEN 2 WHEN abs(area_l - area_r.d) <= 0.05 * area_r.d THEN 3 ELSE 4 END AS land_was, CASE WHEN area_l_x IS NULL OR area_r.x IS NULL THEN 0 WHEN abs(area_l_x - area_r.x) < 0.05 THEN 1 WHEN abs(area_l_x - area_r.x) <= 0.01 * area_r.x THEN 2 WHEN abs(area_l_x - area_r.x) <= 0.05 * area_r.x THEN 3 ELSE 4 END AS land_is,
         CASE WHEN floor_area_l IS NULL THEN 0 WHEN abs(floor_sum_r.d - floor_area_l) < 0.05 OR len(list_filter(coalesce(floors_r.d, []), lambda f: abs(f - floor_area_l) < 0.05)) > 0 THEN 1 WHEN abs(floor_sum_r.d - floor_area_l) <= 0.02 * floor_area_l THEN 2 ELSE 3 END AS floor_was, CASE WHEN floor_area_l_x IS NULL THEN 0 WHEN abs(floor_sum_r.x - floor_area_l_x) < 0.05 OR len(list_filter(coalesce(floors_r.x, []), lambda f: abs(f - floor_area_l_x) < 0.05)) > 0 THEN 1 WHEN abs(floor_sum_r.x - floor_area_l_x) <= 0.02 * floor_area_l_x THEN 2 ELSE 3 END AS floor_is
  FROM (SELECT *, TRY_CAST(area_l AS DECIMAL(38, 6)) AS area_l_x, TRY_CAST(floor_area_l AS DECIMAL(38, 6)) AS floor_area_l_x FROM pairs)
)
SELECT row_id, CASE WHEN contains(candidate, '@s') THEN '부속지번 묶음' WHEN contains(candidate, '@') THEN '같은 날 묶음' ELSE '한 필지' END, CASE WHEN len(lots) = 1 THEN lots[1] END,
  apart, land_was, land_is, floor_was, floor_is, coalesce((jimok_l IS NULL OR jimok_l = jimok_r)
  AND (zone_l IS NULL OR zone_l = zone_r OR (zone_l = '관리지역' AND zone_r IN ('계획관리지역', '생산관리지역', '보전관리지역')))
  AND len(list_filter(coalesce(sold_on_r, []), lambda x: date_diff('day', deal_date_l, x) BETWEEN 0 AND 120)) > 0, false)
FROM levels WHERE land_was <> land_is OR floor_was <> floor_is OR (len(lots) = 1 AND apart <= 0.1);
--=
SELECT (SELECT count(*) FROM masked_all) AS masked, (SELECT count(*) FROM kept.main.edges) AS edges

--! crossed
SET search_path = 'kept.main';
CREATE TABLE crossed AS SELECT row_id, string_agg(DISTINCT said, ', ' ORDER BY said) AS said FROM (
  SELECT row_id, kind || ' 땅 ' || land_was || '->' || land_is AS said FROM edges WHERE land_was <> land_is
  UNION ALL SELECT row_id, kind || ' 건물 ' || floor_was || '->' || floor_is FROM edges WHERE floor_was <> floor_is) GROUP BY row_id;

--! crossed deals
SEMI JOIN kept.main.crossed u ON u.row_id = concat_ws('|', d.dataset_slug, d.deal_ym, d.row_key)

--! moved by exact areas
SET search_path = 'kept.main';
CREATE OR REPLACE TABLE met_exact AS SELECT row_id, o.dataset_slug, contains(coalesce(o.jibun_raw, ''), '*') AS masked,
  CASE WHEN o.answer = n.answer THEN CASE WHEN len(o.placed_on) > len(n.placed_on) THEN '땅 없이 여러 줄이던 것' ELSE '같음' END
       WHEN o.answer = ['none'] THEN '늘어남' WHEN n.answer = ['none'] THEN '없어짐'
       WHEN o.placed_on = n.placed_on THEN '수만 다름' WHEN o.pnus = n.pnus THEN '등급만 다름' ELSE '달라짐' END AS what,
  o.lots IS DISTINCT FROM n.lots AS lots_differ, o.answer = ['none'] AND n.answer = ['none'] AND o.complex IS DISTINCT FROM n.complex AS complex_differs,
  o.answer = ['none'] AND n.answer = ['none'] AND o.complex IS NOT NULL AND n.complex IS NULL AS complex_lost
FROM kept.main.a_before o JOIN kept.main.a_after n USING (row_id);
CREATE TABLE sold_by_edge AS SELECT row_id, min(coalesce(s.pnu, e.lot)) AS pnu FROM edges e LEFT JOIN served s ON s.place_id = e.lot
WHERE e.sold AND e.apart <= 0.05 GROUP BY row_id HAVING count(DISTINCT e.lot) = 1;
--=
SELECT what AS moved, said AS crossed, t.pnu IS NOT NULL AS known, count(*) AS deals, count(*) FILTER (WHERE list_contains(o.pnus, t.pnu)) AS right_before, count(*) FILTER (WHERE list_contains(n.pnus, t.pnu)) AS right_after
FROM met_exact JOIN crossed USING (row_id) JOIN a_before o USING (row_id) JOIN a_after n USING (row_id) LEFT JOIN sold_by_edge t USING (row_id) GROUP BY ALL ORDER BY ALL

--! the edge itself
SET search_path = 'kept.main';
--=
SELECT CASE WHEN apart = 0 THEN '1 = 0' WHEN apart < 0.05 THEN '2 < 0.05' WHEN apart = 0.05 THEN '3 = 0.05' ELSE '4 <= 0.1' END AS apart,
  count(*) AS pairs, count(DISTINCT row_id) AS deals, count(*) FILTER (WHERE sold) AS sold, count(*) FILTER (WHERE land_was <> land_is) AS judged_otherwise FROM edges WHERE lot IS NOT NULL AND apart <= 0.1 GROUP BY 1 ORDER BY 1
