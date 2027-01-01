-- 문서(JSON 글)에서 열세 자리가 다 보이는 주민등록번호의 숫자를 ○ 로 바꾼다. 기관이 공개한 글에서 가리는 것은 이것 하나다. 모양은 계약(config/personal-data.contract.json)이 정한다.
-- JSON 의 줄바꿈과 탭은 \n, \r, \t 두 글자라, 보는 동안만 그 글자로 둔다.
CREATE OR REPLACE TEMP MACRO whole_numbers_hidden(document) AS
  list_transform(
    [replace(replace(replace(
      translate(document, @personal_data@ ->> '$.fold.from', @personal_data@ ->> '$.fold.to'),
      '\n', chr(10)), '\r', chr(13)), '\t', chr(9))],
    lambda text: replace(replace(replace(
      array_to_string(list_transform(
        list_zip(
          regexp_split_to_array(text, @personal_data@ ->> '$.whole.shape'),
          regexp_extract_all(text, @personal_data@ ->> '$.whole.shape')
        ),
        lambda part: part[1] || coalesce(
          CASE WHEN resident_number(part[2]) THEN regexp_replace(part[2], '[0-9]', '○', 'g') ELSE part[2] END, '')
      ), ''),
      chr(10), '\n'), chr(13), '\r'), chr(9), '\t')
  )[1];
