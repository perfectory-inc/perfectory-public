-- 임차인의 주민등록번호 칸은 읽지 않는다.
WITH answers_read AS (
  SELECT line_number, py_text(json_extract(request, '$.*.cortOfcCd')[1]) AS court_office_code,
         py_text(json_extract(request, '$.*.csNo')[1]) AS case_no, court_data(read_outcome, body) AS data
  FROM answers
), latest AS (
  SELECT *, court_whole(json_extract(data, '$.dma_curstExmnMngInf.ordTsCnt')).value AS round_seq FROM answers_read
  WHERE round_seq IS NOT NULL
  QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no, round_seq ORDER BY line_number DESC) = 1
)
SELECT court_office_code, case_no, round_seq, n AS tenant_seq,
  court_whole(json_extract(item, '$.objctSeq')) AS object_seq,
  py_text(json_extract(item, '$.auctnIntrpsDvsCd')) AS party_kind_code,
  py_text(json_extract(item, '$.btprtPrsnlDvsCd')) AS person_kind_code,
  py_text(json_extract(item, '$.intrpsNm')) AS tenant_name,
  py_text(json_extract(item, '$.auctnLesUsgCd')) AS usage_code,
  py_text(json_extract(item, '$.lesUsgDts')) AS usage_raw,
  py_text(json_extract(item, '$.lesDposDts')) AS deposit_raw,
  py_text(json_extract(item, '$.mmrntAmtDts')) AS monthly_rent_raw,
  py_text(json_extract(item, '$.mvinDtlCtt')) AS move_in_raw,
  py_text(json_extract(item, '$.rgstryCrtcpCfmtnCtt')) AS fixed_date_raw,
  py_text(json_extract(item, '$.lesPartCtt')) AS leased_part_raw,
  py_text(json_extract(item, '$.gdsPossCtt')) AS possession_text,
  py_text(json_extract(item, '$.lesDtsRmk')) AS remarks,
  line_number AS source_line_number
FROM (SELECT court_office_code, case_no, round_seq, line_number, unnest(court_items(json_extract(data, '$.dlt_ordTsLserLtn')), max_depth := 2) FROM latest)
