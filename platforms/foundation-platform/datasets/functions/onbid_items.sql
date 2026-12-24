-- 온비드의 답 한 줄에 든 물건·공고들, 온 차례(`ordinal`)와 함께. `item` 은 원천의 칸 이름으로 찾는다. 200 이 아니거나 본문이
-- JSON 이 아닌 줄(점검 화면을 200 으로 준 적이 있다), 결과 코드가 성공이 아닌 줄은 답이 아니라 NULL 이다. 쪽 하나가 1MB 를 넘어
-- 본문은 한 번만 푼다.
CREATE OR REPLACE TEMP MACRO onbid_items(http_status, body) AS list_transform(
  list_transform(
    list_transform(
      [CASE WHEN TRY_CAST(http_status AS DOUBLE) = 200 AND json_type(http_status) <> 'VARCHAR' THEN json_extract_string(body, '$') END],
      lambda answer: CASE WHEN json_valid(answer) THEN json_extract(answer, ['$.header', '$.result', '$.body.items.item']) END
    ),
    lambda part: CASE
      -- 잘못된 답은 코드를 header 가 아니라 result 에 적는다.
      WHEN json_extract(
        CASE WHEN json_type(part[1]) = 'OBJECT' THEN part[1] ELSE part[2] END, '$.resultCode'
      ) = json_extract(@onbid@, '$.result_codes.ok')
        THEN CASE json_type(part[3]) WHEN 'OBJECT' THEN [part[3]] WHEN 'ARRAY' THEN json_extract(part[3], '$[*]') END
    END
  )[1],
  lambda given, ordinal: {'ordinal': ordinal, 'item': json_transform(given, '"MAP(VARCHAR, JSON)"')}
);
