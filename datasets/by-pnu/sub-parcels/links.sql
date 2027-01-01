-- 대장 한 줄을 두 줄로 편다: 대지에서 본 줄(on_other)과 함께 선 필지에서 본 줄(from_other).
WITH ends AS (
  SELECT
    pnu,
    'on_other' AS direction,
    mgmt_key,
    register_kind_name,
    sub_pnu AS other_pnu,
    [sub_sigungu_cd, sub_bjdong_cd, sub_san_gubun, sub_bonbeon, sub_bubeon] AS other_parts
  FROM sub_parcels
  UNION ALL
  SELECT
    sub_pnu,
    'from_other',
    mgmt_key,
    register_kind_name,
    pnu,
    [sigungu_cd, bjdong_cd, san_gubun, bonbeon, bubeon]
  FROM sub_parcels
)
SELECT
  ends.pnu,
  direction,
  mgmt_key,
  register_kind_name,
  -- 다른 필지도 그 장소의 지금 번호로 보인다. 어느 장소도 갖지 않은 번호는 원천이 적은 그대로다.
  door.place_id AS other_place_id,
  coalesce(door.shown_pnu, other_pnu) AS other_pnu,
  -- 원천이 적은 지번 그대로: 번호를 못 찾은 필지도 지번은 보인다.
  array_to_string([trim(part, ' ') FOR part IN other_parts IF part IS NOT NULL], '-') AS other_jibun
FROM ends LEFT JOIN door ON door.pnu = other_pnu
