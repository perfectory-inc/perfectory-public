-- 필지마다 부속지번 문서 하나: 방향마다 새 대장부터 100줄을 싣고 모두 센다.
WITH ranked AS (
  SELECT *, row_number() OVER (
    PARTITION BY place_id, direction
    ORDER BY
      mgmt_key DESC NULLS LAST,
      other_pnu NULLS LAST,
      other_jibun NULLS LAST,
      register_kind_name NULLS LAST
  ) AS place
  FROM links
  -- 자기 필지를 다른 필지로 적은 줄은 이음이 아니다.
  WHERE other_place_id IS DISTINCT FROM place_id
),
folded AS (
  SELECT place_id, direction, count(*) AS total, list({
    'mgmt_key': mgmt_key,
    'register_kind_name': register_kind_name,
    'other_pnu': other_pnu,
    'other_jibun': other_jibun
  } ORDER BY place) FILTER (WHERE place <= 100) AS entries
  FROM ranked
  GROUP BY place_id, direction
)
SELECT
  place_id,
  to_json({
    'on_other_parcels': coalesce(any_value(entries) FILTER (WHERE direction = 'on_other'), []),
    'on_other_total': coalesce(any_value(total) FILTER (WHERE direction = 'on_other'), 0),
    'from_other_parcels': coalesce(any_value(entries) FILTER (WHERE direction = 'from_other'), []),
    'from_other_total': coalesce(any_value(total) FILTER (WHERE direction = 'from_other'), 0)
  })::VARCHAR AS sub_parcels_json
FROM folded
GROUP BY place_id
