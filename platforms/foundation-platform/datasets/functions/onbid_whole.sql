-- 온비드의 정수. 수이거나 숫자로 된 글(쉼표와 전각 숫자도 받는다)이고, 나머지는 NULL 이다. `text` 는 원천이 적은 글이다.
CREATE OR REPLACE TEMP MACRO onbid_whole(v) AS {'value':
  CASE
    WHEN v IS NULL THEN NULL
    WHEN json_type(v) IN ('NULL', 'BOOLEAN', 'ARRAY', 'OBJECT') THEN NULL
    WHEN json_type(v) IN ('UBIGINT', 'BIGINT') THEN TRY_CAST(CAST(v AS VARCHAR) AS BIGINT)
    WHEN json_type(v) = 'DOUBLE' THEN
      CASE WHEN TRY_CAST(v AS DOUBLE) = floor(TRY_CAST(v AS DOUBLE)) THEN TRY_CAST(TRY_CAST(v AS DOUBLE) AS BIGINT) END
    WHEN regexp_full_match(onbid_ascii_digits(replace(trim(py_str(v), py_ws()), ',', '')), '-?[0-9]+')
      THEN TRY_CAST(onbid_ascii_digits(replace(trim(py_str(v), py_ws()), ',', '')) AS BIGINT)
  END, 'text': py_text(v)};
