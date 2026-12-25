-- 법원경매의 답 한 줄에서 `data`. 읽지 못한 줄, 본문이 JSON 이 아닌 줄, `data` 가 객체가 아닌 줄은 NULL 이다.
CREATE OR REPLACE TEMP MACRO court_data(read_outcome, body) AS list_transform(
  [CASE WHEN json_extract_string(read_outcome, '$') = 'read' THEN json_extract_string(body, '$') END],
  lambda answer: CASE WHEN json_valid(answer) AND json_type(answer, '$.data') = 'OBJECT' THEN json_extract(answer, '$.data') END
)[1];
