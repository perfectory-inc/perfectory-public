-- 매각공고의 값 글("<img ..> 11,000,000<br>입찰시간(10:00)")에서 처음 나오는 금액.
CREATE OR REPLACE TEMP MACRO court_amount(v) AS
  TRY_CAST(onbid_ascii_digits(replace(nullif(regexp_extract(
    regexp_replace(coalesce(py_text(v), ''), '<[^>]+>', ' ', 'g'), '(\p{Nd}[\p{Nd},]*)', 1), ''), ',', '')) AS BIGINT);
