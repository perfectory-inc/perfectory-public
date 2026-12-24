-- 사진은 사건의 것이라 물건마다 같은 것이 온다. 뒤에 온 것이 남는다.
SELECT
  coalesce(py_text(json_extract(item, '$.cortOfcCd')), py_text(json_extract(request, '$.*.cortOfcCd')[1])) AS court_office_code,
  coalesce(py_text(json_extract(item, '$.csNo')), py_text(json_extract(request, '$.*.csNo')[1])) AS case_no,
  py_text(json_extract(item, '$.sha256')) AS sha256,
  py_text(json_extract(item, '$.cortAuctnPicDvsCd')) AS photo_kind_code,
  court_whole(json_extract(item, '$.cortAuctnPicSeq')) AS sequence,
  court_whole(json_extract(item, '$.pageSeq')) AS page_sequence,
  py_text(json_extract(item, '$.picTitlNm')) AS title,
  py_text(json_extract(item, '$.media_format')) AS media_format,
  court_whole(json_extract(item, '$.size_bytes')) AS size_bytes,
  line_number AS source_line_number
FROM (SELECT line_number, request, unnest(court_items(json_extract(court_data(read_outcome, body), '$.dma_result.csPicLst')), max_depth := 2) FROM answers)
-- 받지 못한 파일에는 해시가 없다.
WHERE sha256 IS NOT NULL AND media_format IS NOT NULL
QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no, sha256 ORDER BY line_number DESC, n DESC) = 1
