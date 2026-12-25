-- 문건·송달 한 줄의 글에서 제출하거나 받은 쪽(`role`), 문서의 종류(`kind`), 한 일(`action`). 법원은 이름을 O 로 가려 준다. 가린 말은
-- 이름이라 갖지 않고, 가린 말이 없는 글은 어디가 이름인지 알 수 없어 한 일만 갖는다.
CREATE OR REPLACE TEMP MACRO court_filing(v) AS (
  SELECT struct_pack(
    role := CASE WHEN first > 0 THEN nullif(array_to_string(w[1:first - 1], ' '), '') END,
    kind := CASE WHEN first > 0 THEN nullif(array_to_string(w[last + 1:len(w)], ' '), '') END,
    action := action)
  FROM (SELECT w, action, list_position(flags, true) AS first,
               len(flags) - list_position(list_reverse(flags), true) + 1 AS last
        FROM (SELECT *, list_transform(w, lambda x: contains(x, 'O')) AS flags
              FROM (SELECT CASE WHEN action IS NOT NULL THEN words[1:len(words) - 1] ELSE words END AS w, action
                    FROM (SELECT words, CASE WHEN words[-1] IN ('제출', '발송', '접수', '송달', '교부') THEN words[-1] END AS action
                          FROM (SELECT list_filter(regexp_split_to_array(coalesce(py_text(v), ''), '[' || py_ws() || ']+'),
                                                   lambda x: x <> '') AS words))))));
