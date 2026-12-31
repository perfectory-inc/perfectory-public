WITH answers_read AS (
  SELECT line_number, py_text(json_extract(request, '$.*.cortOfcCd')[1]) AS court_office_code,
         py_text(json_extract(request, '$.*.csNo')[1]) AS case_no, court_data(read_outcome, body) AS data
  FROM answers
), latest AS (
  SELECT *, json_extract(data, '$.dma_ordTsCurstExmnMngInf') AS info, court_whole(json_extract(data, '$.dma_ordTsCurstExmnMngInf.ordTsCnt')).value AS round_seq FROM answers_read
  WHERE round_seq IS NOT NULL AND json_type(info) = 'OBJECT'
  QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no, round_seq ORDER BY line_number DESC) = 1
)
SELECT court_office_code, case_no, round_seq,
  py_text(json_extract(info, '$.auctnCurstExmnTrsmStatCd')) AS transmit_status_code,
  py_text(json_extract(info, '$.execIntgCsNmCd')) AS case_name_code,
  py_text(json_extract(info, '$.exmnDtDts')) AS surveyed_raw,
  onbid_ymd(json_extract(info, '$.exmndcSndngYmd')) AS sent_date,
  onbid_ymd(json_extract(info, '$.exmndcRcptnYmd')) AS received_date,
  onbid_ymd(json_extract(info, '$.exmndcRtrcnYmd')) AS cancelled_date,
  py_text(json_extract(info, '$.lstPossRltnDts')) AS possession_summary,
  py_text(json_extract(info, '$.fstmLstPossRltnDts')) AS first_possession,
  py_text(json_extract(info, '$.scntmLstPossRltnDts')) AS second_possession,
  py_text(json_extract(info, '$.lesDts')) AS lease_text,
  py_text(json_extract(info, '$.lwstDvsCd')) AS lawsuit_kind_code,
  line_number AS source_line_number
FROM latest
