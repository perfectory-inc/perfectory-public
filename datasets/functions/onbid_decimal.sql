-- 온비드의 소수. 수이거나 쉼표를 뺀 숫자 글이고, 나머지는 NULL 이다.
CREATE OR REPLACE TEMP MACRO onbid_decimal(v) AS
  CASE
    WHEN v IS NULL THEN NULL
    WHEN json_type(v) IN ('NULL', 'BOOLEAN', 'ARRAY', 'OBJECT') THEN NULL
    WHEN json_type(v) = 'VARCHAR' THEN TRY_CAST(onbid_ascii_digits(trim(replace(json_extract_string(v, '$'), ',', ''), py_ws())) AS DOUBLE)
    ELSE TRY_CAST(v AS DOUBLE)
  END;
