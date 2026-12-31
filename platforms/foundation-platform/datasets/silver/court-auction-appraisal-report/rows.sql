SELECT
  py_text(json_extract(request, '$.court_office_code')) AS court_office_code,
  py_text(json_extract(request, '$.case_no')) AS case_no,
  court_whole(json_extract(request, '$.round_seq')).value AS round_seq,
  py_text(json_extract(request, '$.appraisal_no')) AS appraisal_no,
  onbid_ymd(json_extract(request, '$.written_date')).value AS written_date,
  py_text(answers.sha256) AS sha256,
  py_text(answers.media_format) AS media_format,
  court_whole(answers.size_bytes) AS size_bytes,
  notice_utc(answers.requested_at_utc) AS requested_at_utc,
  line_number AS source_line_number
FROM answers
-- 받지 못한 파일에는 해시가 없다.
WHERE py_text(outcome) = 'stored' AND py_text(answers.sha256) IS NOT NULL AND py_text(answers.media_format) IS NOT NULL
QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no, round_seq, appraisal_no, written_date ORDER BY line_number DESC) = 1
