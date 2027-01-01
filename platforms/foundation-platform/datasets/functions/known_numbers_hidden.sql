-- 글에서 아는 모양의 사람 번호를 가린다: 주민·외국인등록번호, 태어난 날과 해, 휴대전화, 계좌. 모양은 계약(config/personal-data.contract.json)이 정한다.
-- 두 번 본다: 토막은 제 앞뒤 글자 하나까지여서, 그 글자에 바로 붙은 다음 번호는 첫 번에 걸리지 않는다. 이름과 기관의 전화는 그대로 둔다.
CREATE OR REPLACE TEMP MACRO known_numbers_hidden(said) AS
  list_reduce(
    [translate(said, @personal_data@ ->> '$.fold.from', @personal_data@ ->> '$.fold.to'), '', ''],
    lambda text, again: digits_hidden(
      text,
      replace(
        replace(array_to_string(@personal_data@ ->> '$.numbers[*].shape', '|'), '{mask}', @personal_data@ ->> '$.mask'),
        '{called}', array_to_string(@personal_data@ ->> '$.called[*]', '|')
      ),
      '', ''
    )
  );
