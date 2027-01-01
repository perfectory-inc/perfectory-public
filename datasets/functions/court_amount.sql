-- 매각공고의 값 글("<img ..> 11,000,000<br>입찰시간(10:00)")에서 처음 나오는 금액. `text` 는 태그를 뺀 글이다.
CREATE OR REPLACE TEMP MACRO court_amount(v) AS {'value':
  TRY_CAST(onbid_ascii_digits(replace(nullif(regexp_extract(
    regexp_replace(coalesce(py_text(v), ''), '<[^>]+>', ' ', 'g'), '(\p{Nd}[\p{Nd},]*)', 1), ''), ',', '')) AS BIGINT),
  'text': nullif(trim(regexp_replace(coalesce(py_text(v), ''), '<[^>]+>', ' ', 'g'), py_ws()), '')};
