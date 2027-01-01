-- 온비드가 준 목록의 글을 `shape` 의 줄들로. 하나뿐인 목록은 묶음 하나로 적혀 오기도 한다. 빈 것은 빈 목록이다.
CREATE OR REPLACE TEMP MACRO onbid_list(said, shape) AS
  coalesce(from_json(CASE WHEN starts_with(trim(said), '{') THEN '[' || said || ']' ELSE said END, shape), []);
