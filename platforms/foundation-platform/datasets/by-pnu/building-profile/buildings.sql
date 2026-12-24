-- 옥탑 면적은 표제부의 것과, 근거를 갖고 그 표제부에 붙은 호의 것을 더한다.
WITH rooftops AS (
  SELECT
    coalesce(evidenced_building(units), areas.mgm_bldrgst_pk) AS title_pk,
    CASE
      WHEN count(*) > count(DISTINCT area_row_id) THEN error('면적: 줄 번호가 없거나 겹친다')
      WHEN bool_or(area_m2 < 0 OR NOT isfinite(CAST(area_m2 AS DOUBLE))) THEN error('면적: 0보다 작거나 수가 아니다')
      ELSE CAST(sum(CAST(area_m2 AS DECIMAL(38, 6))) AS DOUBLE)
    END AS rooftop_area_m2,
    array_to_string(list_sort(list_distinct(list(nullif(trim(usage_name_raw, ' '), '')))), ' · ') AS rooftop_usage
  FROM areas LEFT JOIN units ON units.mgm_bldrgst_pk = areas.mgm_bldrgst_pk AND trim(units.pnu, ' ') <> ''
  WHERE area_kind = 'common' AND areas.floor_kind = 'rooftop'
  GROUP BY 1
)
SELECT
  coalesce(official_pnu, trim(titles.pnu, ' ')) AS pnu,
  mgm_bldrgst_pk AS register_pk,
  nullif(trim(purpose_code_raw, ' '), '') AS purpose_code,
  nullif(trim(purpose_name_raw, ' '), '') AS purpose_name,
  nullif(trim(structure_code_raw, ' '), '') AS structure_code,
  nullif(trim(structure_name_raw, ' '), '') AS structure_name,
  CASE
    WHEN floor_area_m2 < 0 OR NOT isfinite(CAST(floor_area_m2 AS DOUBLE))
      THEN error('표제부: 연면적이 0보다 작거나 수가 아니다')
    WHEN floor_area_m2 > 0 THEN CAST(floor_area_m2 AS DOUBLE)
  END AS floor_area_m2,
  CASE
    WHEN ground_floor_count NOT BETWEEN 0 AND 32767 THEN error('표제부: 지상 층수가 범위를 벗어난다')
    ELSE ground_floor_count
  END AS stories,
  CASE
    WHEN basement_floor_count NOT BETWEEN 0 AND 32767 THEN error('표제부: 지하 층수가 범위를 벗어난다')
    ELSE coalesce(basement_floor_count, 0)
  END AS below_ground_floors,
  rooftop_area_m2,
  coalesce(rooftop_usage, '') AS rooftop_usage,
  approval_year AS built_year
FROM titles
LEFT JOIN rooftops ON title_pk = mgm_bldrgst_pk
LEFT JOIN relabelled ON relabelled.pnu = trim(titles.pnu, ' ')
WHERE trim(titles.pnu, ' ') <> ''
  -- 같은 열쇠의 줄이 둘이면 두 필지에 하나씩 놓일 수도 있어, 문서가 아니라 여기서 멈춘다.
  AND (
    SELECT CASE
      WHEN count(*) > count(DISTINCT mgm_bldrgst_pk) THEN error('표제부: 등록부 열쇠가 없거나 겹친다')
      WHEN NOT bool_and(is_pnu(trim(pnu, ' '))) THEN error('표제부: 필지 번호의 모양이 틀렸다')
      ELSE TRUE
    END
    FROM titles WHERE trim(pnu, ' ') <> ''
  )
