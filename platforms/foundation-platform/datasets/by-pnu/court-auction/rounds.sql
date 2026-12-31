-- 진행 중인 목록마다 한 줄: 사이트가 적은 필지 번호와, 문서에 실릴 조각 셋(목록, 그 물건, 그 사건).
-- 문서의 칸은 이름 순이다. 차례를 바꾸면 내용이 같은 문서도 지문이 달라져 모두 다시 쓰인다.
-- 코드의 이름은 사이트의 공통코드 표에서 온다. 어느 칸이 어느 묶음의 코드인지는 원천 계약이 정한다.
WITH names AS (
  SELECT named, code, name
  FROM (
    SELECT code_group.system, code_group.owner, code_group.group, unnest(code_group.names) AS named
    FROM (
      SELECT unnest(from_json(document -> '$.common_codes.groups',
        '[{"system": "VARCHAR", "owner": "VARCHAR", "group": "VARCHAR", "names": ["VARCHAR"]}]')) AS code_group
      FROM court_site
    )
  ) AS rules
  JOIN codes
    ON codes.system_code = rules.system
    AND codes.owner_code = coalesce(rules.owner, rules.system)
    AND codes.group_code = rules.group
),
-- 사이트가 진행 중으로 올려 둔 물건. 적재가 필지를 찾지 못한 물건은 사이트가 적은 번호로 싣는다. 지금 싣지 않는 사건은 여기서 빠진다.
placed AS (
  SELECT * REPLACE (coalesce(pnu, CASE WHEN is_pnu(source_code_pnu_raw) THEN source_code_pnu_raw END) AS pnu)
  FROM items ANTI JOIN (SELECT court_office_code, case_no FROM closings WHERE kind = 'case') USING (court_office_code, case_no)
  WHERE item_in_progress_yn = 'Y' AND sale_date IS NOT NULL
),
closed_files AS (SELECT file_hash FROM closings WHERE file_hash IS NOT NULL),
-- 서류는 검사 표가 보여 주는 파일로 적은 것만 부른다(감정평가서는 내도 되는 쪽만 모은 파일). 사진으로 온 PDF 도 서류다. 서류든 사진이든 앞문이
-- 내지 않는 파일과 지금 싣지 않는 파일은 부르지 않는다.
shown_papers AS (
  SELECT sha256, {'sha256': shown_sha256, 'size_bytes': CAST(shown_size_bytes AS BIGINT)} AS shown FROM paper_checks
  WHERE shown_sha256 IS NOT NULL AND NOT not_served(shown_sha256) AND shown_sha256 NOT IN (FROM closed_files)
),
case_photos AS (
  SELECT court_office_code, case_no, list({
    'kind_code': photo_kind_code,
    'media_format': photos.media_format,
    'media_kind': 'photo',
    'sequence': photos.sequence,
    'sha256': coalesce(shown.sha256, photos.sha256),
    'size_bytes': coalesce(shown.size_bytes, CAST(size_bytes AS BIGINT)),
    'title': photos.title
  } ORDER BY photo_kind_code NULLS FIRST, sequence NULLS FIRST, photos.sha256) AS photos
  FROM photos LEFT JOIN shown_papers ON shown_papers.sha256 = photos.sha256
  WHERE (media_format <> 'pdf' AND NOT not_served(photos.sha256) AND photos.sha256 NOT IN (FROM closed_files)) OR shown IS NOT NULL
  GROUP BY ALL
),
registered_blocks AS (
  SELECT cases.court_office_code, cases.case_no, {
    'case_name': cases.case_name,
    'case_received_date': cases.case_received_date,
    'claim_amount_krw': cases.claim_amount_krw,
    'commencement_date': cases.commencement_date,
    'department_name': cases.department_name,
    'department_phone': cases.department_phone,
    'dividend_demand_deadline': cases.dividend_demand_deadline
  } AS case_block
  FROM cases
),
-- 목록이 날마다 말하는 다음 기일. 한 물건의 목록들은 같은 말을 한다.
coming AS (
  SELECT * FROM placed
  QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no, property_seq ORDER BY sale_date, item_seq) = 1
),
-- 물건상세는 명세서가 바뀔 때만 다시 묻는다. 기일을 따라 바뀌는 값은 목록과 사건상세에서 읽고, 물건상세에만 있는 매각결정기일의
-- 시각과 장소는 날이 같을 때만 싣는다.
spec_blocks AS (
  SELECT coming.court_office_code, coming.case_no, coming.property_seq, {
    'assumed_rights': specs.assumed_rights,
    'bid_end_date': coming.bid_end_date,
    'bid_kind_code': coming.bid_kind_code,
    'bid_kind_name': bid_kind_name.name,
    'bid_start_date': coming.bid_start_date,
    'deposit_rate_percent': case_schedules.deposit_rate_percent,
    'first_rank_setting': specs.first_rank_setting,
    'item_remarks': coming.item_remarks,
    'item_usage_code': coming.item_usage_code,
    'item_usage_name': item_usage_name.name,
    'sale_decision_date': coming.sale_decision_date,
    'sale_decision_place': CASE WHEN specs.sale_decision_date = coming.sale_decision_date THEN specs.sale_decision_place END,
    'sale_decision_time_raw': CASE WHEN specs.sale_decision_date = coming.sale_decision_date THEN specs.sale_decision_time_raw END,
    'spec_remarks': specs.spec_remarks,
    'spec_written_date': specs.spec_written_date,
    'superficies': specs.superficies
  } AS spec
  FROM coming
  JOIN specs USING (court_office_code, case_no, property_seq)
  LEFT JOIN case_schedules
    ON case_schedules.court_office_code = coming.court_office_code
    AND case_schedules.case_no = coming.case_no
    AND case_schedules.property_seq = coming.property_seq
    AND case_schedules.schedule_date = coming.sale_date
    AND case_schedules.list = 'coming'
  LEFT JOIN names AS item_usage_name ON item_usage_name.named = 'silver.court_auction_item.item_usage_code' AND item_usage_name.code = coming.item_usage_code
  LEFT JOIN names AS bid_kind_name ON bid_kind_name.named = 'silver.court_auction_item.bid_kind_code' AND bid_kind_name.code = coming.bid_kind_code
),
-- 치른 기일은 물건상세가 적은 것에, 그 뒤로 사건상세가 말한 것을 더한다. 그날의 최저가는 다음 기일이던 때에 들은 것이다.
held_days AS (
  SELECT court_office_code, case_no, property_seq, schedule_date, schedule_kind_code, schedule_time_raw, schedule_place, result_code,
    minimum_bid_price_krw, sale_amount_krw
  FROM schedules
  WHERE result_code IS NOT NULL
  UNION ALL
  SELECT court_office_code, case_no, property_seq, schedule_date, schedule_kind_code, held.schedule_time_raw, held.schedule_place,
    held.result_code, before.minimum_bid_price_krw, held.sale_amount_krw
  FROM (SELECT * FROM case_schedules WHERE list = 'held') AS held
  ANTI JOIN (SELECT * FROM schedules WHERE result_code IS NOT NULL) AS written
    USING (court_office_code, case_no, property_seq, schedule_date, schedule_kind_code)
  LEFT JOIN (SELECT * FROM case_schedules WHERE list = 'coming') AS before
    USING (court_office_code, case_no, property_seq, schedule_date, schedule_kind_code)
),
-- 목록의 날에 벌써 결과가 있으면 다음 기일은 아직 정해지지 않은 것이다.
open_sales AS (
  SELECT coming.*, spec
  FROM coming
  LEFT JOIN spec_blocks USING (court_office_code, case_no, property_seq)
  ANTI JOIN (SELECT court_office_code, case_no, property_seq, schedule_date AS sale_date FROM held_days WHERE schedule_kind_code = '01') AS held
    USING (court_office_code, case_no, property_seq, sale_date)
),
-- 01 은 매각기일, 02 는 매각결정기일이다.
schedule_days AS (
  SELECT * FROM held_days
  UNION ALL
  SELECT court_office_code, case_no, property_seq, sale_date, '01', sale_time_raw, sale_place, NULL, minimum_bid_price_krw, NULL
  FROM open_sales
  UNION ALL
  SELECT court_office_code, case_no, property_seq, sale_decision_date, '02', spec.sale_decision_time_raw, spec.sale_decision_place, NULL, NULL, NULL
  FROM open_sales
  WHERE sale_decision_date IS NOT NULL
),
schedule_blocks AS (
  SELECT court_office_code, case_no, property_seq, list({
    'minimum_bid_price_krw': days.minimum_bid_price_krw,
    'result_code': days.result_code,
    'result_name': result_name.name,
    'sale_amount_krw': days.sale_amount_krw,
    'schedule_date': days.schedule_date,
    'schedule_kind_code': days.schedule_kind_code,
    'schedule_kind_name': schedule_kind_name.name,
    'schedule_place': days.schedule_place,
    'schedule_time_raw': days.schedule_time_raw
  } ORDER BY days.schedule_date NULLS FIRST, days.schedule_time_raw NULLS FIRST, days.schedule_kind_code NULLS FIRST, days.result_code) AS schedule
  FROM schedule_days AS days
  LEFT JOIN names AS schedule_kind_name ON schedule_kind_name.named = 'silver.court_auction_item_schedule.schedule_kind_code' AND schedule_kind_name.code = days.schedule_kind_code
  LEFT JOIN names AS result_name ON result_name.named = 'silver.court_auction_item_schedule.result_code' AND result_name.code = days.result_code
  GROUP BY ALL
),
object_blocks AS (
  SELECT objects.court_office_code, objects.case_no, objects.property_seq, list({
    'appraisal_amount_krw': objects.appraisal_amount_krw,
    'area_raw': objects.area_raw,
    'building_structure': objects.building_structure,
    'building_unit_raw': objects.building_unit_raw,
    'closure_kind_name': case_objects.closure_kind_name,
    'land_category': objects.land_category,
    'list_kind_code': objects.list_kind_code,
    'list_kind_name': list_kind_name.name,
    'object_seq': objects.object_seq,
    'print_address_raw': objects.print_address_raw,
    'realty_kind': objects.realty_kind,
    'share_denominator': objects.share_denominator,
    'share_numerator': objects.share_numerator
  } ORDER BY objects.object_seq NULLS FIRST) AS objects
  FROM objects
  LEFT JOIN case_objects USING (court_office_code, case_no, object_seq)
  LEFT JOIN names AS list_kind_name ON list_kind_name.named = 'silver.court_auction_item_property.list_kind_code' AND list_kind_name.code = objects.list_kind_code
  GROUP BY ALL
),
annex_blocks AS (
  SELECT annexes.court_office_code, annexes.case_no, annexes.property_seq, list({
    'appraisal_amount_krw': annexes.appraisal_amount_krw,
    'area_raw': annexes.area_raw,
    'object_seq': annexes.object_seq,
    'remarks': annexes.remarks,
    'structure_raw': annexes.structure_raw,
    'usage_raw': annexes.usage_raw
  } ORDER BY annexes.object_seq NULLS FIRST, annexes.annex_seq NULLS FIRST) AS annexes
  FROM annexes
  GROUP BY ALL
),
point_blocks AS (
  SELECT appraisal_points.court_office_code, appraisal_points.case_no, list({
    'content': html_plain(appraisal_points.content),
    'item_code': appraisal_points.item_code,
    'item_name': item_name.name,
    'table_code': appraisal_points.table_code,
    'table_name': table_name.name
  } ORDER BY appraisal_points.point_seq NULLS FIRST) AS appraisal_points
  FROM appraisal_points
  LEFT JOIN names AS table_name ON table_name.named = 'silver.court_auction_appraisal_point.table_code' AND table_name.code = appraisal_points.table_code
  LEFT JOIN names AS item_name ON item_name.named = 'silver.court_auction_appraisal_point.item_code' AND item_name.code = appraisal_points.item_code
  GROUP BY ALL
),
related_blocks AS (
  SELECT related_cases.court_office_code, related_cases.case_no, list({
    'list': related_cases.list,
    'related_court_name': related_cases.related_court_name,
    'related_user_case_no': related_cases.related_user_case_no,
    'relation_kind_name': related_cases.relation_kind_name
  } ORDER BY related_cases.related_seq NULLS FIRST) AS related_cases
  FROM related_cases
  GROUP BY ALL
),
party_blocks AS (
  SELECT court_office_code, case_no, list({'count': count, 'kind_name': party_kind_name, 'names': names} ORDER BY first_seq NULLS FIRST) AS parties
  FROM (
    SELECT court_office_code, case_no, party_kind_name, CAST(count(*) AS INTEGER) AS count, min(party_seq) AS first_seq,
      coalesce(list(person_name(party_name) ORDER BY party_seq) FILTER (WHERE person_name(party_name) IS NOT NULL), []) AS names
    FROM parties
    GROUP BY court_office_code, case_no, party_kind_name
  )
  GROUP BY ALL
),
survey_object_blocks AS (
  SELECT survey_objects.court_office_code, survey_objects.case_no, survey_objects.round_seq, list({
    'lease_count': survey_objects.lease_count,
    'object_seq': survey_objects.object_seq,
    'possession_text': survey_objects.possession_text,
    'remarks': survey_objects.remarks
  } ORDER BY survey_objects.object_seq NULLS FIRST) AS objects
  FROM survey_objects
  GROUP BY ALL
),
tenant_blocks AS (
  SELECT tenants.court_office_code, tenants.case_no, tenants.round_seq, list({
    'deposit_raw': tenants.deposit_raw,
    'fixed_date_raw': tenants.fixed_date_raw,
    'leased_part_raw': tenants.leased_part_raw,
    'monthly_rent_raw': tenants.monthly_rent_raw,
    'move_in_raw': tenants.move_in_raw,
    'name': person_name(tenants.tenant_name),
    'object_seq': tenants.object_seq,
    'usage_raw': tenants.usage_raw
  } ORDER BY tenants.tenant_seq NULLS FIRST) AS tenants
  FROM tenants
  GROUP BY ALL
),
-- 현황조사와 감정평가는 가장 나중 차수만 싣는다.
survey_blocks AS (
  SELECT court_office_code, case_no, {
    'lease_text': surveys.lease_text,
    'objects': coalesce(objects, []),
    'possession_summary': surveys.possession_summary,
    'round_seq': round_seq,
    'surveyed_raw': surveys.surveyed_raw,
    'tenants': coalesce(tenants, [])
  } AS survey
  FROM (
    SELECT * FROM surveys
    QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no ORDER BY round_seq DESC NULLS LAST) = 1
  ) AS surveys
  LEFT JOIN survey_object_blocks USING (court_office_code, case_no, round_seq)
  LEFT JOIN tenant_blocks USING (court_office_code, case_no, round_seq)
),
shown_reports AS (
  SELECT appraisal_reports.* EXCLUDE (sha256, size_bytes), shown.sha256, shown.size_bytes
  FROM appraisal_reports JOIN shown_papers USING (sha256)
),
appraisal_blocks AS (
  SELECT court_office_code, case_no, {
    'appraisal_no': appraisals.appraisal_no,
    'appraiser_name': person_name(appraisals.appraiser_name),
    'opinion': html_plain(appraisals.opinion),
    'price_basis_date': appraisals.price_basis_date,
    'report': CASE WHEN shown_reports.sha256 IS NOT NULL THEN {'media_format': shown_reports.media_format, 'sha256': shown_reports.sha256, 'size_bytes': shown_reports.size_bytes} END,
    'round_seq': appraisals.round_seq,
    'written_date': appraisals.written_date
  } AS appraisal
  FROM (
    SELECT * FROM appraisals
    QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no ORDER BY round_seq DESC NULLS LAST) = 1
  ) AS appraisals
  LEFT JOIN shown_reports USING (court_office_code, case_no, round_seq, appraisal_no, written_date)
),
filing_blocks AS (
  SELECT filings.court_office_code, filings.case_no, list({
    'action': filings.action,
    'document_kind': filings.document_kind,
    'filer_role': filings.filer_role,
    'received_date': filings.received_date,
    'result': filings.result
  } ORDER BY filings.filing_seq NULLS FIRST) AS filings
  FROM filings
  GROUP BY ALL
),
delivery_blocks AS (
  SELECT deliveries.court_office_code, deliveries.case_no, list({
    'action': deliveries.action,
    'delivery_result': deliveries.delivery_result,
    'document_kind': deliveries.document_kind,
    'reached_date': deliveries.reached_date,
    'recipient_role': deliveries.recipient_role,
    'registered_date': deliveries.registered_date
  } ORDER BY deliveries.delivery_seq NULLS FIRST) AS deliveries
  FROM deliveries
  GROUP BY ALL
),
-- 매각공고의 정정·취소·변경은 사건을 사용자 사건번호로 적어, 사건 표에서 열쇠를 찾는다.
notice_blocks AS (
  SELECT court_office_code, numbered.case_no, notices.property_seq, list({
    'change_date': notices.change_date,
    'change_text': notices.change_text,
    'list': notices.list
  } ORDER BY notices.change_date NULLS FIRST, notices.list NULLS FIRST, notices.list_seq NULLS FIRST) AS notice_changes
  FROM notices
  JOIN (
    SELECT court_office_code, user_case_no, min(case_no) AS case_no
    FROM cases
    WHERE user_case_no IS NOT NULL
    GROUP BY court_office_code, user_case_no
  ) AS numbered USING (court_office_code, user_case_no)
  WHERE notices.list IN ('correction', 'cancellation') AND notices.property_seq IS NOT NULL
  GROUP BY ALL
),
dividend_blocks AS (
  SELECT dividend_notices.court_office_code, dividend_notices.case_no, {
    'commencement_date': dividend_notices.commencement_date,
    'deadline_date': dividend_notices.deadline_date,
    'notice_date': dividend_notices.notice_date
  } AS dividend_notice
  FROM dividend_notices
),
-- 물건과 사건은 목록마다 되풀이하지 않는다. 물건상세를 한 번도 읽지 못한 것은 spec 과 case 가 null 이다.
item_blocks AS (
  SELECT court_office_code, case_no, property_seq, to_json({
    'annexes': coalesce(annexes, []),
    'case_no': case_no,
    'court_office_code': court_office_code,
    'notice_changes': coalesce(notice_changes, []),
    'objects': coalesce(objects, []),
    'property_seq': property_seq,
    'schedule': coalesce(schedule, []),
    'spec': spec
  })::VARCHAR AS item_json
  FROM coming
  LEFT JOIN spec_blocks USING (court_office_code, case_no, property_seq)
  LEFT JOIN schedule_blocks USING (court_office_code, case_no, property_seq)
  LEFT JOIN object_blocks USING (court_office_code, case_no, property_seq)
  LEFT JOIN annex_blocks USING (court_office_code, case_no, property_seq)
  LEFT JOIN notice_blocks USING (court_office_code, case_no, property_seq)
),
case_blocks AS (
  SELECT court_office_code, case_no, to_json({
    'appraisal': appraisal,
    'appraisal_points': coalesce(appraisal_points, []),
    'case': case_block,
    'case_no': case_no,
    'court_office_code': court_office_code,
    'deliveries': coalesce(deliveries, []),
    'dividend_notice': dividend_notice,
    'filings': coalesce(filings, []),
    'parties': coalesce(parties, []),
    'photos': coalesce(photos, []),
    'related_cases': coalesce(related_cases, []),
    'survey': survey
  })::VARCHAR AS case_json
  FROM (SELECT DISTINCT court_office_code, case_no FROM placed)
  LEFT JOIN registered_blocks USING (court_office_code, case_no)
  LEFT JOIN case_photos USING (court_office_code, case_no)
  LEFT JOIN point_blocks USING (court_office_code, case_no)
  LEFT JOIN related_blocks USING (court_office_code, case_no)
  LEFT JOIN party_blocks USING (court_office_code, case_no)
  LEFT JOIN survey_blocks USING (court_office_code, case_no)
  LEFT JOIN appraisal_blocks USING (court_office_code, case_no)
  LEFT JOIN filing_blocks USING (court_office_code, case_no)
  LEFT JOIN delivery_blocks USING (court_office_code, case_no)
  LEFT JOIN dividend_blocks USING (court_office_code, case_no)
)
SELECT
  placed.pnu,
  placed.sale_date,
  placed.court_office_code,
  placed.case_no,
  placed.property_seq,
  placed.item_seq,
  to_json({
    'appraisal_amount_krw': placed.appraisal_amount_krw,
    'building_name': placed.building_name,
    'case_no': placed.case_no,
    'case_status_code': placed.case_status_code,
    'court_name': placed.court_name,
    'court_office_code': placed.court_office_code,
    'department_name': placed.department_name,
    'failed_bid_count': placed.failed_bid_count,
    'item_in_progress_yn': placed.item_in_progress_yn,
    'item_seq': placed.item_seq,
    'item_status_code': placed.item_status_code,
    'minimum_bid_price_krw': placed.minimum_bid_price_krw,
    'print_address_raw': placed.print_address_raw,
    'property_seq': placed.property_seq,
    'sale_amount_krw': placed.sale_amount_krw,
    'sale_date': placed.sale_date,
    'sale_decision_date': placed.sale_decision_date,
    'sale_place': placed.sale_place,
    'sale_time_raw': placed.sale_time_raw,
    'usage_lcls_code': placed.usage_lcls_code,
    'usage_mcls_code': placed.usage_mcls_code,
    'usage_scls_code': placed.usage_scls_code,
    'user_case_no': placed.user_case_no
  })::VARCHAR AS entry_json,
  item_json,
  case_json
FROM placed
LEFT JOIN item_blocks USING (court_office_code, case_no, property_seq)
LEFT JOIN case_blocks USING (court_office_code, case_no)
