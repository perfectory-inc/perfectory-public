-- 호실마다 한 줄. 근거를 갖고 건물에 붙은 호실은 그 건물이 선 땅에, 나머지는 제 땅에 놓인다.
-- 전용면적은 더하고, 용도와 구조는 가장 넓은 전용 줄의 것이다. 0 은 안 적은 넓이다.
WITH exclusives AS (
  SELECT
    mgm_bldrgst_pk,
    CASE
      WHEN count(*) > count(DISTINCT area_row_id) THEN error('면적: 줄 번호가 없거나 겹친다')
      WHEN bool_or(area_m2 < 0 OR NOT isfinite(area_m2)) THEN error('면적: 0보다 작거나 수가 아니다')
      ELSE nullif(CAST(sum(CAST(area_m2 AS DECIMAL(38, 6))) AS DOUBLE), 0)
    END AS area_m2,
    first({'usage_name': usage_name_raw, 'structure_name': structure_name_raw}
      ORDER BY area_m2 DESC NULLS LAST, usage_name_raw ASC NULLS LAST, structure_name_raw ASC NULLS LAST) AS largest
  FROM areas WHERE area_kind = 'exclusive'
  GROUP BY mgm_bldrgst_pk
)
SELECT
  trim(coalesce(titles.pnu, register_units.pnu)) AS pnu,
  register_units.mgm_bldrgst_pk AS unit_pk,
  titles.mgm_bldrgst_pk AS register_pk,
  nullif(trim(dong_name_raw), '') AS dong_name,
  nullif(trim(coalesce(unit_label_ko, unit_name_raw)), '') AS ho_name,
  unit_number,
  floor_kind,
  floor_number,
  floor_index,
  CASE floor_kind
    WHEN 'rooftop' THEN '옥탑'
    WHEN 'basement' THEN '지하 ' || floor_number || '층'
    ELSE floor_number || '층'
  END AS floor_label,
  exclusives.area_m2 AS exclusive_area_m2,
  nullif(trim(largest.usage_name), '') AS usage_name,
  nullif(trim(largest.structure_name), '') AS structure_name
FROM register_units
LEFT JOIN titles ON titles.mgm_bldrgst_pk = evidenced_building(register_units) AND trim(titles.pnu) <> ''
LEFT JOIN exclusives ON exclusives.mgm_bldrgst_pk = register_units.mgm_bldrgst_pk
WHERE trim(register_units.pnu) <> ''
  AND (SELECT checked_register('전유부', mgm_bldrgst_pk, pnu) FROM register_units WHERE trim(pnu) <> '')
  AND (SELECT checked_register('표제부', mgm_bldrgst_pk, pnu) FROM titles WHERE trim(pnu) <> '')
