-- 기관이 공개한 사람 이름을 적힌 그대로. 경매와 공매 문서의 이름 칸은 모두 여기를 지난다: 여기서 NULL 을 내면 함께 빠진다.
-- 이름 칸에 적힌 날짜, 태어난 해, 여섯 자리 넘는 번호는 그 사람의 것이라 가린다. 글의 가림은 등기일 같은 날짜를 두어야 해서 이것을 남긴다.
CREATE OR REPLACE TEMP MACRO person_name(said) AS
  nullif(trim(digits_hidden(
    translate(said, @personal_data@ ->> '$.fold.from', @personal_data@ ->> '$.fold.to'),
    replace(array_to_string(@personal_data@ ->> '$.in_a_name[*]', '|'), '{mask}', @personal_data@ ->> '$.mask'),
    '', ''
  )), '');
