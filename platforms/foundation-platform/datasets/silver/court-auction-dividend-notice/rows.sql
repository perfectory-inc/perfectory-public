-- 채권자, 채무자, 소유자의 칸은 읽지 않는다: 사건의 당사자 목록이 말하는 사람들이다.
SELECT
  py_text(json_extract(item, '$.cortOfcCd')) AS court_office_code,
  py_text(json_extract(item, '$.csNo')) AS case_no,
  py_text(json_extract(item, '$.userCsNo')) AS user_case_no,
  py_text(json_extract(item, '$.jdbnCd')) AS department_code,
  py_text(json_extract(item, '$.cortAuctnJdbnNm')) AS department_name,
  py_text(json_extract(item, '$.orddcsDvsCd')) AS order_kind_code,
  onbid_ymd(json_extract(item, '$.csCmdcYmd')) AS commencement_date,
  onbid_ymd(json_extract(item, '$.dstrtDemnLstprdPbancYmd')) AS notice_date,
  onbid_ymd(json_extract(item, '$.dstrtDemnLstprdYmd')) AS deadline_date,
  court_whole(json_extract(item, '$.dspslObjctCnt')) AS object_count,
  py_text(json_extract(item, '$.auctnLstDvsCd')) AS list_kind_code,
  py_text(json_extract(item, '$.rprsLtnoAddr')) AS lot_raw,
  py_text(json_extract(item, '$.bldNm')) AS building_name,
  py_text(json_extract(item, '$.realSt')) AS print_address_raw,
  line_number AS source_line_number
FROM (SELECT line_number, unnest(court_items(json_extract(court_data(read_outcome, body), '$.dlt_lstprdPbancCorOfc')), max_depth := 2) FROM answers)
WHERE court_office_code IS NOT NULL AND case_no IS NOT NULL
QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no ORDER BY line_number DESC, n DESC) = 1
