-- 진행 중인 목록마다 한 줄: 놓인 땅의 번호와, 값에 실릴 조각 셋(회차, 그 물건, 그 사건).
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
-- 사이트가 진행 중으로 올려 둔 것. 지금 싣지 않는 사건은 여기서 빠진다.
listed AS (
  SELECT * REPLACE (auction_lot(pnu, source_code_pnu_raw) AS pnu)
  FROM items ANTI JOIN (SELECT court_office_code, case_no FROM closings WHERE kind = 'case') USING (court_office_code, case_no)
  WHERE item_in_progress_yn = 'Y' AND sale_date IS NOT NULL
),
closed_files AS (SELECT file_hash FROM closings WHERE file_hash IS NOT NULL),
-- 서류는 검사 표가 보여 주는 파일로 적은 것만 부른다(감정평가서는 내도 되는 쪽만 모은 파일). 사진으로 온 PDF 도 서류다.
-- 앞문이 내지 않는 파일과 지금 싣지 않는 파일은 서류든 사진이든 부르지 않는다.
shown_papers AS (
  SELECT sha256, shown_sha256, shown_size_bytes FROM paper_checks
  WHERE shown_sha256 IS NOT NULL AND NOT not_served(shown_sha256) AND shown_sha256 NOT IN (FROM closed_files)
),
case_photos AS (
  SELECT court_office_code, case_no, list({
    'sha256': coalesce(shown_sha256, photos.sha256),
    'media_format': media_format,
    'title': title
  } ORDER BY photo_kind_code NULLS FIRST, sequence NULLS FIRST, photos.sha256) AS photos
  FROM photos LEFT JOIN shown_papers ON shown_papers.sha256 = photos.sha256
  WHERE (media_format <> 'pdf' AND NOT not_served(photos.sha256) AND photos.sha256 NOT IN (FROM closed_files))
    OR shown_sha256 IS NOT NULL
  GROUP BY ALL
),
spec_blocks AS (
  SELECT court_office_code, case_no, property_seq, {
    'item_usage_name': item_usage.name,
    'bid_kind_name': bid_kind.name,
    'spec_written_date': spec_written_date,
    'sale_decision_date': sale_decision_date,
    'deposit_rate_percent': nullif(deposit_rate_percent, 0),
    'first_rank_setting': first_rank_setting,
    'assumed_rights': assumed_rights,
    'superficies': superficies,
    'spec_remarks': spec_remarks,
    'item_remarks': item_remarks
  } AS spec
  FROM specs
  LEFT JOIN names AS item_usage ON item_usage.named = 'silver.court_auction_item_spec.item_usage_code' AND item_usage.code = item_usage_code
  LEFT JOIN names AS bid_kind ON bid_kind.named = 'silver.court_auction_item_spec.bid_kind_code' AND bid_kind.code = bid_kind_code
),
schedule_blocks AS (
  SELECT court_office_code, case_no, property_seq, list({
    'schedule_date': schedule_date,
    'schedule_time_raw': schedule_time_raw,
    'schedule_kind_name': schedule_kind.name,
    'schedule_place': schedule_place,
    'result_name': result.name,
    'minimum_bid_price_krw': nullif(minimum_bid_price_krw, 0)
  } ORDER BY schedule_seq) AS schedule
  FROM schedules
  LEFT JOIN names AS schedule_kind ON schedule_kind.named = 'silver.court_auction_item_schedule.schedule_kind_code' AND schedule_kind.code = schedule_kind_code
  LEFT JOIN names AS result ON result.named = 'silver.court_auction_item_schedule.result_code' AND result.code = result_code
  GROUP BY ALL
),
object_blocks AS (
  SELECT court_office_code, case_no, property_seq, list({
    'object_seq': object_seq,
    'list_kind_name': list_kind.name,
    'realty_kind': realty_kind,
    'building_structure': building_structure,
    'area_raw': area_raw,
    'land_category': land_category,
    'appraisal_amount_krw': nullif(appraisal_amount_krw, 0),
    'closure_kind_name': closure_kind_name
  } ORDER BY object_seq) AS objects
  FROM objects
  LEFT JOIN case_objects USING (court_office_code, case_no, object_seq)
  LEFT JOIN names AS list_kind ON list_kind.named = 'silver.court_auction_item_property.list_kind_code' AND list_kind.code = list_kind_code
  GROUP BY ALL
),
annex_blocks AS (
  SELECT court_office_code, case_no, property_seq, list({
    'object_seq': object_seq,
    'usage_raw': usage_raw,
    'structure_raw': structure_raw,
    'area_raw': area_raw
  } ORDER BY object_seq, annex_seq) AS annexes
  FROM annexes
  GROUP BY ALL
),
-- 매각공고의 정정과 취소는 사건을 사용자 사건번호로 적어, 사건 표에서 열쇠를 찾는다.
notice_blocks AS (
  SELECT court_office_code, numbered.case_no, property_seq, list({
    'list': list,
    'change_date': change_date,
    'change_text': change_text
  } ORDER BY change_date NULLS FIRST, list, list_seq, change_text) AS notice_changes
  FROM notices
  JOIN (
    SELECT court_office_code, user_case_no, min(case_no) AS case_no
    FROM cases
    WHERE user_case_no IS NOT NULL
    GROUP BY ALL
  ) AS numbered USING (court_office_code, user_case_no)
  WHERE list IN ('correction', 'cancellation') AND property_seq IS NOT NULL
  GROUP BY ALL
),
point_blocks AS (
  SELECT court_office_code, case_no, list({
    'item_name': point_item.name,
    'content': html_plain(content)
  } ORDER BY point_seq) AS appraisal_points
  FROM appraisal_points
  LEFT JOIN names AS point_item ON point_item.named = 'silver.court_auction_appraisal_point.item_code' AND point_item.code = item_code
  GROUP BY ALL
),
related_blocks AS (
  SELECT court_office_code, case_no, list({
    'related_user_case_no': related_user_case_no,
    'relation_kind_name': relation_kind_name
  } ORDER BY related_seq, list) AS related_cases
  FROM related_cases
  GROUP BY ALL
),
party_blocks AS (
  SELECT court_office_code, case_no, list({'kind_name': kind_name, 'count': count, 'names': names} ORDER BY first_seq) AS parties
  FROM (
    SELECT court_office_code, case_no, party_kind_name AS kind_name, count(*) AS count, min(party_seq) AS first_seq,
      coalesce(list(person_name(party_name) ORDER BY party_seq) FILTER (WHERE person_name(party_name) IS NOT NULL), []) AS names
    FROM parties
    GROUP BY ALL
  )
  GROUP BY ALL
),
survey_object_blocks AS (
  SELECT court_office_code, case_no, round_seq, list({
    'object_seq': object_seq,
    'possession_text': possession_text,
    'lease_count': lease_count
  } ORDER BY object_seq) AS objects
  FROM survey_objects
  GROUP BY ALL
),
tenant_blocks AS (
  SELECT court_office_code, case_no, round_seq, list({
    'name': person_name(tenant_name),
    'object_seq': object_seq,
    'usage_raw': usage_raw,
    'deposit_raw': deposit_raw,
    'monthly_rent_raw': monthly_rent_raw,
    'move_in_raw': move_in_raw,
    'fixed_date_raw': fixed_date_raw,
    'leased_part_raw': leased_part_raw
  } ORDER BY tenant_seq) AS tenants
  FROM tenants
  GROUP BY ALL
),
-- 현황조사와 감정평가는 가장 나중 차수만 싣는다.
survey_blocks AS (
  SELECT court_office_code, case_no, {
    'surveyed_raw': surveyed_raw,
    'possession_summary': possession_summary,
    'lease_text': lease_text,
    'objects': coalesce(objects, []),
    'tenants': coalesce(tenants, [])
  } AS survey
  FROM (FROM surveys QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no ORDER BY round_seq DESC) = 1)
  LEFT JOIN survey_object_blocks USING (court_office_code, case_no, round_seq)
  LEFT JOIN tenant_blocks USING (court_office_code, case_no, round_seq)
),
appraisal_blocks AS (
  SELECT court_office_code, case_no, {
    'price_basis_date': price_basis_date,
    'written_date': written_date,
    'appraiser_name': person_name(appraiser_name),
    'opinion': html_plain(opinion),
    'report': CASE WHEN shown_sha256 IS NOT NULL THEN
      {'sha256': shown_sha256, 'media_format': media_format, 'size_bytes': shown_size_bytes}
    END
  } AS appraisal
  FROM (FROM appraisals QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no ORDER BY round_seq DESC) = 1)
  LEFT JOIN (FROM appraisal_reports JOIN shown_papers USING (sha256)) USING (court_office_code, case_no, round_seq, appraisal_no, written_date)
),
filing_blocks AS (
  SELECT court_office_code, case_no, list({
    'received_date': received_date,
    'filer_role': filer_role,
    'document_kind': document_kind,
    'action': action,
    'result': result
  } ORDER BY filing_seq) AS filings
  FROM filings
  GROUP BY ALL
),
delivery_blocks AS (
  SELECT court_office_code, case_no, list({
    'registered_date': registered_date,
    'reached_date': reached_date,
    'delivery_result': delivery_result,
    'recipient_role': recipient_role,
    'document_kind': document_kind,
    'action': action
  } ORDER BY delivery_seq) AS deliveries
  FROM deliveries
  GROUP BY ALL
),
dividend_blocks AS (
  SELECT court_office_code, case_no,
    {'commencement_date': commencement_date, 'notice_date': notice_date, 'deadline_date': deadline_date} AS dividend_notice
  FROM dividend_notices
),
-- 물건상세를 아직 읽지 못한 것은 spec 이 null 이고 목록들이 비었다.
item_blocks AS (
  SELECT court_office_code, case_no, property_seq, {
    'property_seq': property_seq,
    'spec': spec,
    'schedule': coalesce(schedule, []),
    'objects': coalesce(objects, []),
    'annexes': coalesce(annexes, []),
    'notice_changes': coalesce(notice_changes, [])
  } AS item
  FROM (SELECT DISTINCT court_office_code, case_no, property_seq FROM listed)
  LEFT JOIN spec_blocks USING (court_office_code, case_no, property_seq)
  LEFT JOIN schedule_blocks USING (court_office_code, case_no, property_seq)
  LEFT JOIN object_blocks USING (court_office_code, case_no, property_seq)
  LEFT JOIN annex_blocks USING (court_office_code, case_no, property_seq)
  LEFT JOIN notice_blocks USING (court_office_code, case_no, property_seq)
),
case_blocks AS (
  SELECT court_office_code, case_no, {
    'court_office_code': court_office_code,
    'case_no': case_no,
    'user_case_no': named.user_case_no,
    'court_name': named.court_name,
    'department_name': named.department_name,
    'case_name': case_name,
    'case_received_date': case_received_date,
    'commencement_date': commencement_date,
    'claim_amount_krw': nullif(claim_amount_krw, 0),
    'dividend_demand_deadline': dividend_demand_deadline,
    'dividend_notice': dividend_notice,
    'parties': coalesce(parties, []),
    'related_cases': coalesce(related_cases, []),
    'photos': coalesce(photos, []),
    'appraisal': appraisal,
    'appraisal_points': coalesce(appraisal_points, []),
    'survey': survey,
    'filings': coalesce(filings, []),
    'deliveries': coalesce(deliveries, [])
  } AS court_case
  FROM (
    SELECT court_office_code, case_no,
      first({'user_case_no': user_case_no, 'court_name': court_name, 'department_name': department_name}
        ORDER BY property_seq, item_seq) AS named
    FROM listed
    GROUP BY ALL
  )
  LEFT JOIN (SELECT * EXCLUDE (user_case_no) FROM cases) USING (court_office_code, case_no)
  LEFT JOIN dividend_blocks USING (court_office_code, case_no)
  LEFT JOIN party_blocks USING (court_office_code, case_no)
  LEFT JOIN related_blocks USING (court_office_code, case_no)
  LEFT JOIN case_photos USING (court_office_code, case_no)
  LEFT JOIN appraisal_blocks USING (court_office_code, case_no)
  LEFT JOIN point_blocks USING (court_office_code, case_no)
  LEFT JOIN survey_blocks USING (court_office_code, case_no)
  LEFT JOIN filing_blocks USING (court_office_code, case_no)
  LEFT JOIN delivery_blocks USING (court_office_code, case_no)
)
SELECT
  pnu,
  court_office_code,
  case_no,
  property_seq,
  item_seq,
  sale_date,
  {
    'item_seq': item_seq,
    'sale_date': sale_date,
    'sale_time_raw': sale_time_raw,
    'sale_place': sale_place,
    'building_name': building_name,
    'print_address_raw': print_address_raw,
    'appraisal_amount_krw': nullif(appraisal_amount_krw, 0),
    'minimum_bid_price_krw': nullif(minimum_bid_price_krw, 0),
    'minimum_bid_percent': CAST(round(100 * nullif(minimum_bid_price_krw, 0) / nullif(appraisal_amount_krw, 0)) AS INTEGER),
    'sale_amount_krw': nullif(sale_amount_krw, 0),
    'failed_bid_count': failed_bid_count,
    'settled': coalesce(settled, false)
  } AS round,
  -- 물건과 사건은 한 땅에서 한 줄에만 싣는다. 호실마다 파는 사건은 같은 글이 호실 수만큼 되풀이된다.
  CASE WHEN has_item THEN item END AS item,
  CASE WHEN has_case THEN court_case END AS court_case
FROM (
  SELECT
    *,
    row_number() OVER (PARTITION BY pnu, court_office_code, case_no, property_seq ORDER BY item_seq) = 1 AS has_item,
    row_number() OVER (PARTITION BY pnu, court_office_code, case_no ORDER BY property_seq, item_seq) = 1 AS has_case
  FROM listed
)
JOIN item_blocks USING (court_office_code, case_no, property_seq)
JOIN case_blocks USING (court_office_code, case_no)
-- 매각결과가 나온 회차. 사이트는 그 뒤에도 목록에 남겨 둔다.
LEFT JOIN (SELECT DISTINCT court_office_code, case_no, property_seq, sale_date, true AS settled FROM sales)
  USING (court_office_code, case_no, property_seq, sale_date)
