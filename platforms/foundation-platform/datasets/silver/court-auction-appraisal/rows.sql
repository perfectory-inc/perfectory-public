WITH answers_read AS (
  SELECT line_number, py_text(json_extract(request, '$.*.cortOfcCd')[1]) AS court_office_code,
         py_text(json_extract(request, '$.*.csNo')[1]) AS case_no, court_data(read_outcome, body) AS data
  FROM answers
), latest AS (
  SELECT *, json_extract(data, '$.dma_ordTsIndvdAeeWevlInf') AS info, court_whole(json_extract(data, '$.dma_ordTsIndvdAeeWevlInf.ordTsCnt')).value AS round_seq FROM answers_read
  WHERE round_seq IS NOT NULL AND json_type(info) = 'OBJECT'
  QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no, round_seq ORDER BY line_number DESC) = 1
)
SELECT court_office_code, case_no, round_seq,
  py_text(json_extract(info, '$.aeeWevlNo')) AS appraisal_no,
  onbid_ymd(json_extract(info, '$.dspslPrcCrtrYmd')) AS price_basis_date,
  onbid_ymd(json_extract(info, '$.exmnYmd')) AS surveyed_date,
  onbid_ymd(json_extract(info, '$.wrtYmd')) AS written_date,
  py_text(json_extract(info, '$.auctnLstDvsCd')) AS list_kind_code,
  py_text(json_extract(info, '$.aeeEvlExamrNm')) AS appraiser_name,
  py_text(json_extract(info, '$.fstmEvlDcsnOponCtt')) AS opinion,
  py_text(json_extract(info, '$.cortOfcNm')) AS court_name,
  py_text(json_extract(info, '$.userCsNo')) AS user_case_no,
  py_text(json_extract(info, '$.lwstDvsCd')) AS lawsuit_kind_code,
  line_number AS source_line_number
FROM latest
