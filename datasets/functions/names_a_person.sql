-- 건물의 이름이 사람을 말하는지. 대장은 이름 자리에 짓거나 가진 사람을 적기도 한다.
-- 그 글자만 보고 정한다: 다른 건물이 늘거나 줄어도 한 건물의 이름은 나타났다 사라지지 않는다.
-- 임시 함수로 만들지 않는다: 임시 함수가 있는 세션은 다시 시작한 실행이 되살리지 못한다.
CREATE OR REPLACE MACRO names_a_person(said) AS coalesce(len(list_filter(
  -- 동·리로 끝난 말 뒤에 수나 다른 말이 오면 땅 이름이라, 띄어 쓴 것도 이어진 말로 만든다. 수에 바로 이은 말(2차나동)은 이름이 아니다.
  -- 단지·블록 번호 앞의 「씨」는 영문 C 라, 그것도 땅으로 잇는다.
  regexp_extract_all(
    regexp_replace(said, '([가-힣]{2}[동리])([^가-힣氏]*[0-9]|[^가-힣氏]+[가-힣])|(씨)([0-9]+(?:단지|블[록럭]|호반))', '\1\3땅\2\4', 'g'),
    '[0-9]?[가-힣氏]+'
  ),
  lambda word: CASE
    -- 문중의 건물이다.
    WHEN regexp_matches(word, '씨.*(?:[종문]중|종[친파회]|화수회|제[실각당]|사당|재[실사])') THEN FALSE
    WHEN regexp_matches(word, '氏|[가-힣]씨(?:[^동]|$)|[' || (@person_name_words@ ->> '$.surnames') || '][가-힣]{2}(?:님|댁)')
      -- 영문 C 로 끝나거나 이어지는 회사, 씨앗, 교회다.
      AND NOT regexp_matches(word,
        '(?:[스앤엔엘엠피티씨알프]|제이|케이|아이|에이|에이치|와이|엠이|디이|(?:^|이|비|씨|엔)비)씨'
        || '|씨(?:[이티엘에엔엠텍푸름즌즈앤믹밀랜케오플유비피디알튼형드땅]|네[마플파텔]|마[트빌]|코아|파크|사이드|아이|제이|타워|워크|팰리스|지브이)'
        || '|(?:솜|겨자|누에|클라|도시)씨|(?:하나|부모|손|스|햇)님|^주님|주님의?교회')
      THEN TRUE
    ELSE regexp_matches(word, '^(?:[' || (@person_name_words@ ->> '$.surnames') || ']|' || (@person_name_words@ ->> '$.building.long_surnames') || ')'
        || '[^' || (@person_name_words@ ->> '$.building.never') || ']{2}'
        || '(?:$|' || array_to_string(CAST(@person_name_words@ -> '$.building.after' AS VARCHAR[]), '|') || ')')
      -- 동·리로 끝나는 이름도 있어, 말이 이어질 때만 땅 이름이다.
      AND NOT (regexp_matches(word, '^..(?:[' || (@person_name_words@ ->> '$.not_an_end') || ']|[동리].)')
        OR list_contains(CAST(@person_name_words@ -> '$.ordinary' AS VARCHAR[]), left(word, 3))
        OR list_contains(CAST(@person_name_words@ -> '$.building.ordinary' AS VARCHAR[]), left(word, 3)))
  END
)) > 0, FALSE);
