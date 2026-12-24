-- 점검이 적은 '시군구-번호'는 표제부 열쇠의 앞 네 자리를 뺀 '1번호'다. 그런 표제부가 하나뿐일 때만 그 필지에 붙인다.
WITH named AS (
  SELECT
    *,
    split_part(trim(building_register_key, ' '), '-', 1) AS key_sigungu,
    '1' || substr(trim(building_register_key, ' '), instr(trim(building_register_key, ' '), '-') + 1) AS key_suffix
  FROM inspections
  WHERE instr(trim(building_register_key, ' '), '-') > 1
)
SELECT
  titles.pnu,
  mgmt_key,
  nullif(trim(inspection_agency_name, ' '), '') AS inspection_agency_name,
  nullif(trim(inspection_start_date, ' '), '') AS inspection_start_date,
  nullif(trim(processed_date, ' '), '') AS processed_date
FROM named JOIN titles ON length(mgm_bldrgst_pk) > 5 AND key_suffix = substr(mgm_bldrgst_pk, 5)
WHERE
  -- 표제부의 필지가 그 시군구에 있거나, 점검 줄의 법정동·번·지와 같다.
  substr(titles.pnu, 1, 5) = key_sigungu
  OR (
    substr(titles.pnu, 6, 5) = trim(bjdong_cd, ' ')
    AND substr(titles.pnu, 12, 4) = trim(bonbeon, ' ')
    AND substr(titles.pnu, 16, 4) = trim(bubeon, ' ')
  )
QUALIFY count(*) OVER (PARTITION BY mgmt_key) = 1
