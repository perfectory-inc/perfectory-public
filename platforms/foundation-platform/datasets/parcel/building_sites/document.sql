-- 땅마다, 그 땅과 다른 땅에 함께 선 건물의 대장들.
SELECT
  place_id,
  list({
    'register_pk': register_pk,
    'register_kind_name': register_kind_name,
    'lots': lots,
    'lot_total': lot_total,
    'land_area_m2': land_area_m2,
    'land_area_unknown_reason': land_area_unknown_reason,
    'register_plot_area_m2': register_plot_area_m2
  } ORDER BY register_pk) AS value,
  list(disagrees) AS disagrees,
  list(unread) AS unread
FROM sites
GROUP BY place_id
