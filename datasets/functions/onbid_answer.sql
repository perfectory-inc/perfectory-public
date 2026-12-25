-- 온비드의 답 한 줄: 결과 코드, 전체 건수, 물건이나 공고(하나면 객체, 여럿이면 목록). 200 이 아니거나 본문이 JSON 이 아닌
-- 줄(점검 화면을 200 으로 준 적이 있다)은 답이 아니라 NULL 이다. 쪽 하나가 1MB 를 넘어 본문은 한 번만 푼다.
CREATE OR REPLACE TEMP MACRO onbid_answer(http_status, body) AS list_transform(
  list_transform(
    [CASE WHEN TRY_CAST(http_status AS DOUBLE) = 200 AND json_type(http_status) <> 'VARCHAR' THEN json_extract_string(body, '$') END],
    lambda answer: CASE WHEN json_valid(answer) THEN json_extract(answer, ['$.header', '$.result', '$.body.items.item', '$.body.totalCount']) END
  ),
  lambda part: CASE WHEN part IS NOT NULL THEN {
    -- 잘못된 답은 코드를 header 가 아니라 result 에 적는다.
    'code': json_extract(CASE WHEN json_type(part[1]) = 'OBJECT' THEN part[1] ELSE part[2] END, '$.resultCode'),
    'item': part[3],
    'total_count': part[4]
  } END
)[1];
