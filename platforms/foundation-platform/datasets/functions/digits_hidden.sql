-- 글에서 `shape` 에 걸린 토막의 숫자를 ○ 로 바꾼다. 글자 수는 그대로다. 토막이 `kept` 의 모양이고 그 안에 `never` 의 말이 없으면 그대로 둔다.
CREATE OR REPLACE TEMP MACRO digits_hidden(said, shape, kept, never) AS
  list_transform([said], lambda text: array_to_string(list_transform(
    list_zip(regexp_split_to_array(text, shape), regexp_extract_all(text, shape)),
    lambda part: part[1] || coalesce(CASE
      WHEN regexp_full_match(part[2], kept) AND NOT regexp_matches(part[2], never) THEN part[2]
      ELSE regexp_replace(part[2], '[0-9]', '○', 'g')
    END, '')
  ), ''))[1];
