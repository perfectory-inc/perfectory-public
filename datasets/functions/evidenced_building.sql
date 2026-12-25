-- 전유부 줄이 적은 표제부의 열쇠. 연결에 근거가 없으면 NULL 이고, 그 호는 자기 필지에 남는다.
-- 근거는 원본에서 이은 줄뿐이다: 원본 행과 입력 해시가 있고, 거절한 까닭도 승인 번호도 없다.
CREATE OR REPLACE TEMP MACRO evidenced_building(unit) AS CASE
  WHEN unit.building_mgm_bldrgst_pk = trim(unit.building_mgm_bldrgst_pk, ' ')
    AND trim(unit.unit_row_id, ' ') <> ''
    AND coalesce(trim(unit.building_link_reason, ' '), '') = ''
    AND coalesce(trim(unit.normalization_application_id, ' '), '') = ''
    AND trim(unit.building_link_source_record_id, ' ') <> ''
    AND trim(unit.building_link_method, ' ')
    = (@building_unit_handoff@ ->> '$.relationship_evidence_policy.source_method')
    AND regexp_matches(
      trim(unit.building_link_input_sha256, ' '),
      (@building_unit_handoff@ ->> '$.relationship_evidence_policy.sha256_pattern')
    )
    THEN nullif(unit.building_mgm_bldrgst_pk, '')
END;
