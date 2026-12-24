-- 전용면적은 더하고, 용도와 구조는 가장 넓은 전용 줄의 것이다.
WITH exclusives AS (
  SELECT
    mgm_bldrgst_pk,
    CASE
      WHEN count(*) > count(DISTINCT area_row_id) THEN error('면적: 줄 번호가 없거나 겹친다')
      WHEN bool_or(area_m2 < 0 OR NOT isfinite(CAST(area_m2 AS DOUBLE))) THEN error('면적: 0보다 작거나 수가 아니다')
      ELSE CAST(sum(CAST(area_m2 AS DECIMAL(38, 6))) AS DOUBLE)
    END AS exclusive_area_m2,
    first({'usage_name': usage_name_raw, 'structure_name': structure_name_raw}
      ORDER BY area_m2 DESC NULLS LAST, usage_name_raw ASC NULLS LAST, structure_name_raw ASC NULLS LAST) AS largest
  FROM areas WHERE area_kind = 'exclusive'
  GROUP BY mgm_bldrgst_pk
),
placed AS (
  SELECT
    register_units.* REPLACE (trim(register_units.pnu, ' ') AS pnu),
    titles.mgm_bldrgst_pk AS title_pk,
    trim(coalesce(titles.pnu, register_units.pnu), ' ') AS document_pnu,
    evidenced_building(register_units) AS building_register_pk
  FROM register_units
  LEFT JOIN titles ON titles.mgm_bldrgst_pk = evidenced_building(register_units) AND trim(titles.pnu, ' ') <> ''
  WHERE trim(register_units.pnu, ' ') <> ''
    -- 같은 열쇠의 줄이 둘이면 두 필지에 하나씩 놓일 수도 있어, 문서가 아니라 여기서 멈춘다.
    AND (
      SELECT CASE
        WHEN count(*) > count(DISTINCT mgm_bldrgst_pk) THEN error('전유부: 등록부 열쇠가 없거나 겹친다')
        WHEN NOT bool_and(is_pnu(trim(pnu, ' '))) THEN error('전유부: 필지 번호의 모양이 틀렸다')
        ELSE TRUE
      END
      FROM register_units WHERE trim(pnu, ' ') <> ''
    )
)
SELECT
  coalesce(document_place.official_pnu, document_pnu) AS pnu,
  placed.mgm_bldrgst_pk AS register_pk,
  title_pk,
  building_register_pk,
  coalesce(own_place.official_pnu, renumbering.dst || substr(placed.pnu, 11, 9), placed.pnu) AS unit_pnu,
  coalesce(dong_name_raw, '') AS dong_name,
  coalesce(unit_label_ko, unit_name_raw, '') AS ho_name,
  coalesce(dong_join_name, '') AS building_name,
  CASE
    WHEN floor_number IS NULL THEN ''
    WHEN floor_kind = 'basement' THEN '지하 ' || CAST(floor_number AS VARCHAR) || '층'
    WHEN floor_kind = 'rooftop' THEN '옥탑'
    ELSE CAST(floor_number AS VARCHAR) || '층'
  END AS floor_label,
  exclusive_area_m2,
  coalesce(largest.usage_name, '') AS usage_name,
  coalesce(largest.structure_name, '') AS structure_name,
  CAST(to_json({
    'unit_row_id': nullif(trim(unit_row_id, ' '), ''),
    'building_link_method': nullif(trim(building_link_method, ' '), ''),
    'building_link_source_record_id': nullif(trim(building_link_source_record_id, ' '), ''),
    'building_link_input_sha256': nullif(trim(building_link_input_sha256, ' '), ''),
    'building_link_reason': coalesce(
      nullif(trim(building_link_reason, ' '), ''),
      CASE
        WHEN building_mgm_bldrgst_pk IS NOT NULL AND building_register_pk IS NULL
          THEN 'unverified_building_link_evidence'
      END
    ),
    'normalization_application_id': nullif(trim(normalization_application_id, ' '), '')
  }) AS VARCHAR) AS building_link_evidence
FROM placed
LEFT JOIN exclusives USING (mgm_bldrgst_pk)
LEFT JOIN relabelled AS document_place ON document_place.pnu = document_pnu
LEFT JOIN relabelled AS own_place ON own_place.pnu = placed.pnu
LEFT JOIN renumbering ON renumbering.src = substr(placed.pnu, 1, 10)
