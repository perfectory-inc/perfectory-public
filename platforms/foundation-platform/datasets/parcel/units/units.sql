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
    first({
      'usage_name': usage_name_raw,
      'structure_name': structure_name_raw,
      'storey': {'kind': floor_kind, 'number': floor_number, 'index': floor_index}
    } ORDER BY area_m2 DESC NULLS LAST, usage_name_raw ASC NULLS LAST, structure_name_raw ASC NULLS LAST) AS largest
  FROM areas WHERE area_kind = 'exclusive'
  GROUP BY mgm_bldrgst_pk
),
placed AS (
  SELECT
    trim(coalesce(titles.pnu, register_units.pnu)) AS pnu,
    register_units.mgm_bldrgst_pk AS unit_pk,
    titles.mgm_bldrgst_pk AS register_pk,
    nullif(trim(dong_name_raw), '') AS dong_name,
    nullif(trim(unit_name_raw), '') AS ho_name,
    -- 호실 여섯에 하나는 전유부의 층번호가 0 이다. 그 호실은 가장 넓은 전용 부분의 층에 있다.
    CASE
      WHEN
        floor_label(register_units.floor_kind, register_units.floor_number) IS NULL
        AND floor_label(largest.storey.kind, largest.storey.number) IS NOT NULL
        THEN largest.storey
      ELSE {
        'kind': register_units.floor_kind, 'number': register_units.floor_number, 'index': register_units.floor_index
      }
    END AS storey,
    exclusives.area_m2 AS exclusive_area_m2,
    nullif(trim(largest.usage_name), '') AS usage_name,
    nullif(trim(largest.structure_name), '') AS structure_name
  FROM register_units
  LEFT JOIN titles ON titles.mgm_bldrgst_pk = evidenced_building(register_units) AND trim(titles.pnu) <> ''
  LEFT JOIN exclusives ON exclusives.mgm_bldrgst_pk = register_units.mgm_bldrgst_pk
  WHERE trim(register_units.pnu) <> ''
    AND (SELECT checked_register('전유부', mgm_bldrgst_pk, pnu) FROM register_units WHERE trim(pnu) <> '')
    AND (SELECT checked_register('표제부', mgm_bldrgst_pk, pnu) FROM titles WHERE trim(pnu) <> '')
)
SELECT
  pnu,
  unit_pk,
  register_pk,
  dong_name,
  ho_name,
  storey.kind AS floor_kind,
  storey.number AS floor_number,
  storey.index AS floor_index,
  floor_label(storey.kind, storey.number) AS floor_label,
  exclusive_area_m2,
  usage_name,
  structure_name
FROM placed
