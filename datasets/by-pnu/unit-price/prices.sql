SELECT
  coalesce(official_pnu, placed.pnu) AS pnu,
  placed.mgm_bldrgst_pk,
  title_pk,
  base_date,
  price_won
FROM (
  SELECT
    units.mgm_bldrgst_pk,
    titles.mgm_bldrgst_pk AS title_pk,
    trim(coalesce(titles.pnu, units.pnu), ' ') AS pnu
  FROM units
  LEFT JOIN titles ON titles.mgm_bldrgst_pk = evidenced_building(units) AND trim(titles.pnu, ' ') <> ''
  WHERE trim(units.pnu, ' ') <> ''
    AND (SELECT checked_register('전유부', mgm_bldrgst_pk, pnu) FROM units WHERE trim(pnu, ' ') <> '')
    AND (SELECT checked_register('표제부', mgm_bldrgst_pk, pnu) FROM titles WHERE trim(pnu, ' ') <> '')
) AS placed
JOIN unit_prices USING (mgm_bldrgst_pk)
LEFT JOIN relabelled ON relabelled.pnu = placed.pnu
