-- 공시 한 줄마다 그 호실이 놓인 땅과 건물. 호실이 놓이는 자리는 「호실」 갈래와 같다.
SELECT
  trim(coalesce(titles.pnu, register_units.pnu)) AS pnu,
  register_units.mgm_bldrgst_pk AS unit_pk,
  titles.mgm_bldrgst_pk AS register_pk,
  base_date,
  notice_date,
  price_won
FROM register_units
LEFT JOIN titles ON titles.mgm_bldrgst_pk = evidenced_building(register_units) AND trim(titles.pnu) <> ''
JOIN register_prices ON register_prices.mgmt_key = register_units.mgm_bldrgst_pk
WHERE trim(register_units.pnu) <> ''
  AND (SELECT checked_register('전유부', mgm_bldrgst_pk, pnu) FROM register_units WHERE trim(pnu) <> '')
  AND (SELECT checked_register('표제부', mgm_bldrgst_pk, pnu) FROM titles WHERE trim(pnu) <> '')
