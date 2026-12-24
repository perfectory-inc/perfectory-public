-- 온비드가 준 목록이나 묶음을 이름 순의 JSON 글로 적는다. `drop` 의 칸은 어느 깊이에서든 뺀다. 빈 것은 NULL 이다.
CREATE OR REPLACE TEMP MACRO onbid_json_text(v, drop) AS
  CASE
    WHEN v IS NULL OR json_type(v) = 'NULL' THEN NULL
    WHEN json_type(v) = 'VARCHAR' AND json_extract_string(v, '$') = '' THEN NULL
    WHEN json_type(v) = 'ARRAY' AND json_array_length(v) = 0 THEN NULL
    WHEN json_type(v) = 'OBJECT' AND len(json_keys(v)) = 0 THEN NULL
    ELSE py_json_dumps(v, drop)
  END;
