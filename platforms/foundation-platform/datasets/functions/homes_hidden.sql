-- 사람의 이름 바로 뒤에 적힌 집 주소를 (주소 생략)으로 바꾼다. 이름과 그 뒤의 글은 남기고, 이름 뒤가 아닌 주소(물건의 소재지, 사무실)는 그대로 둔다.
-- 사람을 부르는 말과 주소의 모양은 계약(config/personal-data.contract.json)이 정한다.
CREATE OR REPLACE TEMP MACRO homes_hidden(said) AS regexp_replace(
  regexp_replace(
    said,
    replace(replace(replace(@personal_data@ ->> '$.homes.shape', '{mask}', @personal_data@ ->> '$.mask'),
      '{called}', array_to_string(@personal_data@ ->> '$.called[*]', '|')),
      '{regions}', array_to_string(@personal_data@ ->> '$.regions[*]', '|')),
    concat('\1', @personal_data@ ->> '$.homes.said', '\2'),
    'g'
  ),
  @personal_data@ ->> '$.homes.goes_on', @personal_data@ ->> '$.homes.said', 'g'
);
