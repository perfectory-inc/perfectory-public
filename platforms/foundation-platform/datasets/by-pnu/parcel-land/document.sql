-- 필지마다 토지 문서 하나. 부분이 없는 필지도 한 줄을 갖는다.
WITH judged AS (
  -- 포함(1)과 저촉(2)만 싣고 접함(3)은 뺀다. 한 필지에 같은 코드가 여럿이면 포함을 먼저 본다.
  SELECT
    pnu,
    zone_code,
    max(nullif(trim(zone_name, ' '), '')) AS zone_name,
    max(anchor_code) AS anchor_code,
    min(inclusion_code) AS inclusion_code
  FROM zonings JOIN zone_anchors USING (zone_code)
  WHERE inclusion_code IN ('1', '2')
  GROUP BY pnu, zone_code
),
zoning AS (
  SELECT pnu, to_json(list({
    'zone_code': zone_code,
    'zone_name': zone_name,
    'anchor_code': anchor_code,
    'inclusion_code': inclusion_code
  } ORDER BY inclusion_code, zone_code))::VARCHAR AS zonings_json
  FROM judged
  GROUP BY pnu
)
SELECT
  pnu,
  coalesce(zonings_json, '[]') AS zonings_json,
  -- 아직 옮기지 않은 부분. 여기가 다 차기 전에는 이 폴더로 표를 짓지 않는다.
  NULL AS kind,
  NULL AS area_m2,
  NULL AS price_json,
  NULL AS characteristics_json,
  NULL AS forest_ledger_json,
  '[]' AS transfer_history_json,
  '[]' AS land_rights_json,
  0 AS land_right_total,
  NULL AS lineage_json,
  NULL AS attached_via_json,
  NULL AS legal_dong_json
FROM parcels LEFT JOIN zoning USING (pnu)
