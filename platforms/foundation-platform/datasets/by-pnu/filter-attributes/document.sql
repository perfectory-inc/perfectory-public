-- 서빙하는 필지마다 한 줄. 어느 문서에도 없는 필지는 값이 비고 건물이 없다.
SELECT
  parcels.pnu,
  profiles.jimok,
  CAST(profiles.area AS DOUBLE) AS area,
  profiles.zone,
  CAST(profiles.price AS BIGINT) AS price,
  trades.last_trade_ym,
  coalesce(CAST(buildings.has_building AS BOOLEAN), false) AS has_building
FROM parcels
LEFT JOIN profiles USING (pnu)
LEFT JOIN buildings USING (pnu)
LEFT JOIN trades USING (pnu)
