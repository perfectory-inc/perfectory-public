SELECT
  coalesce(official_pnu, placed.pnu) AS pnu,
  register_pk,
  base_date,
  price_won
FROM (
  SELECT units.mgm_bldrgst_pk AS register_pk, trim(coalesce(titles.pnu, units.pnu), ' ') AS pnu
  FROM units
  LEFT JOIN titles ON titles.mgm_bldrgst_pk = evidenced_building(units) AND trim(titles.pnu, ' ') <> ''
  WHERE trim(units.pnu, ' ') <> ''
) AS placed
JOIN unit_prices ON unit_prices.mgm_bldrgst_pk = register_pk
LEFT JOIN relabelled ON relabelled.pnu = placed.pnu
