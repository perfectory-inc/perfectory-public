-- 온비드가 준 목록이나 묶음을 이름 순의 JSON 글로 적는다. 칸 목록이 사람 이름이라고 적은 칸(`pii`)은 어느 API 의 답이든, 어느
-- 깊이에서든 뺀다: 부르는 SQL 은 고르지 못한다. 빈 것은 NULL 이다.
CREATE OR REPLACE TEMP MACRO onbid_json_text(v) AS list_transform(
  [{
    'given': v,
    'private': list_transform(
      list_filter(json_extract(@onbid_fields@, '$.apis.*.fields[*]'), lambda field: coalesce(CAST(json_extract(field, '$.pii') AS BOOLEAN), false)),
      lambda field: regexp_extract(json_extract_string(field, '$.path'), '[^.]+$')
    )
  }],
  lambda one: CASE
    WHEN one.given IS NULL OR json_type(one.given) = 'NULL' THEN NULL
    WHEN json_type(one.given) = 'VARCHAR' AND json_extract_string(one.given, '$') = '' THEN NULL
    WHEN json_type(one.given) = 'ARRAY' AND json_array_length(one.given) = 0 THEN NULL
    WHEN json_type(one.given) = 'OBJECT' AND len(json_keys(one.given)) = 0 THEN NULL
    ELSE py_json_dumps(one.given, one.private)
  END
)[1];
