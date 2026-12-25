-- 온비드의 답(`onbid_answer`) 하나에 든 물건·공고들, 온 차례(`ordinal`)와 함께. `item` 은 원천의 칸 이름으로 찾는다. 결과 코드가
-- 성공이 아닌 답에는 없다.
CREATE OR REPLACE TEMP MACRO onbid_items(answer) AS list_transform(
  list_transform([answer], lambda given: CASE
    WHEN given.code = json_extract(@onbid@, '$.result_codes.ok')
      THEN CASE json_type(given.item) WHEN 'OBJECT' THEN [given.item] WHEN 'ARRAY' THEN json_extract(given.item, '$[*]') END
  END)[1],
  lambda given, ordinal: {'ordinal': ordinal, 'item': json_transform(given, '"MAP(VARCHAR, JSON)"')}
);
