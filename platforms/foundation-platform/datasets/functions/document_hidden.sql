-- 문서(JSON 글)의 글자 값마다 사람의 번호와 집 주소를 가린다. 글자가 아닌 값(금액, 넓이)은 건드리지 않는다: 숫자가 ○ 로 바뀌면 JSON 이 아니다.
-- 한글이 없는 값은 글이 아니라 칸의 값(사건 번호, 파일의 주소)이라 아는 모양만 가린다.
-- 글자 값을 이어 한 번에 보고 제자리에 다시 끼운다: 값마다 따로 보면 아홉 배 걸린다. JSON 의 줄바꿈과 탭은 \n, \r, \t 두 글자라, 보는 동안만 그 글자로 둔다.
CREATE OR REPLACE TEMP MACRO document_hidden(document) AS
  list_transform([document], lambda whole: array_to_string(list_transform(
    list_zip(
      regexp_split_to_array(whole, '"(?:[^"\\]|\\.)*"'),
      list_transform(
        [known_numbers_hidden(replace(replace(replace(
          array_to_string(regexp_extract_all(whole, '"(?:[^"\\]|\\.)*"'), chr(31)), '\n', chr(10)), '\r', chr(13)), '\t', chr(9)))],
        lambda known: list_transform(
          list_zip(string_split(known, chr(31)), string_split(homes_hidden(personal_numbers_hidden(known)), chr(31))),
          lambda said: CASE WHEN regexp_matches(said[1], '[가-힣]') THEN said[2] ELSE said[1] END
        )
      )[1]
    ),
    lambda part: part[1] || coalesce(replace(replace(replace(part[2], chr(10), '\n'), chr(13), '\r'), chr(9), '\t'), '')
  ), ''))[1];
