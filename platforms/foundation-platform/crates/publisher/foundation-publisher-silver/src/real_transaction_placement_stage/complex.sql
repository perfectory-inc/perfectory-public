-- An apartment deal no parcel takes, linked to its 주택인허가 project by an exact key:
-- a project's 대표지번 the 지적 does not hold yet, or a block lot. Evidence only, no place: the place
-- registry holds no project (사업지) yet, so `placed.sql` carries the link and places nothing by it.
--
-- `resolved` (resolve.sql), `permits` (mgm_hsrgst_pk, pnu, cmplx_nm: the projects' current rows), both under the codes in force
-- (`place_remap`). The keys, in order; the first that names any project decides, and it links only when it names exactly one:
--   lot                the deal's lot is the project's 대표지번;
--   district_lot_name  the same 시군구, lot and 단지명 (a 택지지구 block lot named under another 법정동);
--   dong_name          the same 법정동 and 단지명;
--   district_name      the same 시군구 and 단지명, a name of one 법정동 there.
-- A 단지명 is compared without whitespace, parenthesized text or '아파트'.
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
  SELECT DISTINCT p.mgm_hsrgst_pk AS mgmt_key, coalesce(x.current_code, substr(p.pnu, 1, 10)) || substr(p.pnu, 11) AS pnu,
         rt_complex_name(p.cmplx_nm) AS name
  FROM permits p LEFT JOIN place_remap x ON x.old_code = substr(p.pnu, 1, 10) WHERE p.pnu IS NOT NULL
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
