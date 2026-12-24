-- 전유부 줄이 적은 표제부의 열쇠. 연결에 근거가 없으면 NULL 이고, 그 호는 자기 필지에 남는다.
-- 근거는 둘 중 하나다: 원본에서 이은 줄(원본 행과 입력 해시가 있고 승인 번호는 없다), 승인된 보정(승인 번호만 있다).
CREATE OR REPLACE TEMP MACRO evidenced_building(unit) AS CASE
  WHEN unit.building_mgm_bldrgst_pk = trim(unit.building_mgm_bldrgst_pk, ' ')
    AND trim(unit.unit_row_id, ' ') <> ''
    AND trim(unit.building_link_method, ' ') <> ''
    AND coalesce(trim(unit.building_link_reason, ' '), '') = ''
    AND (
      (
        trim(unit.building_link_method, ' ')
        = (@building_unit_handoff@ ->> '$.relationship_evidence_policy.source_method')
        AND trim(unit.building_link_source_record_id, ' ') <> ''
        AND regexp_matches(
          trim(unit.building_link_input_sha256, ' '),
          (@building_unit_handoff@ ->> '$.relationship_evidence_policy.sha256_pattern')
        )
        AND coalesce(trim(unit.normalization_application_id, ' '), '') = ''
      )
      OR (
        regexp_matches(
          trim(unit.normalization_application_id, ' '),
          (@building_unit_handoff@ ->> '$.relationship_evidence_policy.application_id_pattern')
        )
        AND trim(unit.normalization_application_id, ' ') <> '00000000-0000-0000-0000-000000000000'
        AND coalesce(trim(unit.building_link_source_record_id, ' '), '') = ''
        AND coalesce(trim(unit.building_link_input_sha256, ' '), '') = ''
      )
    )
    THEN nullif(unit.building_mgm_bldrgst_pk, '')
END;
