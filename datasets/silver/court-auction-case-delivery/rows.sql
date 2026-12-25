WITH answers_read AS (
  SELECT line_number, py_text(json_extract(request, '$.*.cortOfcCd')[1]) AS court_office_code,
         py_text(json_extract(request, '$.*.csNo')[1]) AS case_no, court_data(read_outcome, body) AS data
  FROM answers
), latest AS (
  SELECT * FROM answers_read
  WHERE py_truthy(data)
  QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no ORDER BY line_number DESC) = 1
), delivered AS (
  SELECT *, court_filing(json_extract(item, '$.dlvrDts')) AS parts, py_text(json_extract(item, '$.lastDlvrblRchYmd')) AS reached,
         -- '2099.01.30 도달' 처럼 날짜 뒤에 결과를 적는다. 날짜로 시작하지 않는 글은 통째로 결과다.
         regexp_extract(coalesce(reached, ''), '^(\p{Nd}{4})[.\-](\p{Nd}{2})[.\-](\p{Nd}{2})[' || py_ws() || ']*(.*)$', ['year', 'month', 'day', 'result']) AS dated
  FROM (SELECT court_office_code, case_no, line_number, unnest(court_items(json_extract(data, '$.dlt_dlvrDtsLst')), max_depth := 2) FROM latest)
)
SELECT court_office_code, case_no, n AS delivery_seq,
  onbid_ymd(json_extract(item, '$.dlvrbkRegYmd')) AS registered_date,
  TRY_CAST(onbid_ascii_digits(dated.year || '-' || dated.month || '-' || dated.day) AS DATE) AS reached_date,
  CASE WHEN dated.year <> '' THEN nullif(trim(dated.result, py_ws()), '') ELSE reached END AS delivery_result,
  parts.role AS recipient_role, parts.kind AS document_kind, parts.action AS action,
  line_number AS source_line_number
FROM delivered
