-- 원천이 글로 적은 지번 하나: '12', '12-3', '산 12-3', '12-3번지'. 산인지와 본번과 부번이다. 번호가 땅이 될 수 있는 크기인지는
-- lot_pnu 가 가린다. 지번으로 읽히지 않는 글은 unread 에 까닭이 있다: 빈칸(no_jibun), 가린 글자(jibun_masked, 본번의 뒤를 가린
-- '3**' 는 masked 에 그대로), 개발지의 블록(block_lot), 환지의 가지번(provisional_lot), 그 밖(unparsed).
CREATE OR REPLACE TEMP MACRO lot_of(written) AS list_transform(
  list_transform([trim(translate(coalesce(written, ''), '０１２３４５６７８９', '0123456789'))], lambda said: {
    'said': said,
    'number': regexp_extract(said, '^(?:산[\s\pZ]*)?([0-9]+)(?:[\s\pZ]*-[\s\pZ]*([0-9]+))?(?:[\s\pZ]*번지)?$', ['main', 'sub'])
  }),
  lambda of: {
    'mountain': starts_with(of.said, '산'),
    'main': TRY_CAST(nullif(of.number.main, '') AS BIGINT),
    'sub': CASE WHEN of.number.sub = '' THEN 0 ELSE TRY_CAST(of.number.sub AS BIGINT) END,
    'masked': nullif(regexp_extract(of.said, '^(?:산[\s\pZ]*)?([1-9][0-9]*[*]+)$', 1), ''),
    'unread': CASE WHEN of.number.main <> '' THEN NULL
                   WHEN of.said = '' THEN 'no_jibun'
                   WHEN contains(of.said, '*') THEN 'jibun_masked'
                   WHEN regexp_matches(of.said, 'BL|블록') THEN 'block_lot'
                   WHEN regexp_matches(of.said, '^가[\s\pZ]*-') THEN 'provisional_lot'
                   ELSE 'unparsed' END
  }
)[1];
