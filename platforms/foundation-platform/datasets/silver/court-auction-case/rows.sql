-- 사법보좌관의 칸은 보이는 곳이 없어 읽지 않는다.
WITH answers_read AS (
  SELECT line_number, py_text(json_extract(request, '$.*.cortOfcCd')[1]) AS court_office_code,
         py_text(json_extract(request, '$.*.csNo')[1]) AS case_no, court_data(read_outcome, body) AS data
  FROM answers
), latest AS (
  SELECT *, json_extract(data, '$.dma_csBasInf') AS base FROM answers_read
  WHERE json_type(base) = 'OBJECT' AND py_truthy(base)
  QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no ORDER BY line_number DESC) = 1
)
SELECT court_office_code, case_no,
  py_text(json_extract(base, '$.cortOfcNm')) AS court_name,
  py_text(json_extract(base, '$.cortSptNm')) AS court_branch_name,
  py_text(json_extract(base, '$.userCsNo')) AS user_case_no,
  py_text(json_extract(base, '$.csNm')) AS case_name,
  onbid_ymd(json_extract(base, '$.csRcptYmd')) AS case_received_date,
  onbid_ymd(json_extract(base, '$.csCmdcYmd')) AS commencement_date,
  court_whole(json_extract(base, '$.clmAmt')) AS claim_amount_krw,
  py_text(json_extract(base, '$.jdbnCd')) AS department_code,
  py_text(json_extract(base, '$.cortAuctnJdbnNm')) AS department_name,
  py_text(json_extract(base, '$.jdbnTelno')) AS department_phone,
  py_text(json_extract(base, '$.execrCsTelno')) AS execution_officer_phone,
  py_text(json_extract(base, '$.csProgStatCd')) AS case_progress_status_code,
  py_text(json_extract(base, '$.auctnSuspStatCd')) AS suspension_status_code,
  py_text(json_extract(base, '$.ultmtDvsCd')) AS closure_kind_code,
  onbid_ymd(json_extract(base, '$.csUltmtYmd')) AS closed_date,
  py_text(json_extract(base, '$.auctnDpcnMrgDvsCd')) AS duplicate_merge_kind_code,
  py_text(json_extract(base, '$.rletApalYn')) AS appeal_yn,
  py_text(json_extract(base, '$.lwstDvsCd')) AS lawsuit_kind_code,
  -- 배당요구종기는 여러 번 정해질 수 있어 가장 늦은 것이 지금 것이다.
  list_max(list_transform(court_items(json_extract(data, '$.dlt_dstrtDemnLstprdDts')),
                          lambda x: onbid_ymd(json_extract(x.item, '$.dstrtDemnLstprdYmd')).value)) AS dividend_demand_deadline,
  line_number AS source_line_number
FROM latest
