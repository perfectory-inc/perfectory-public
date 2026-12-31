-- 땅마다 토지이동이력. 새 이동부터.
WITH movement AS (
  SELECT DISTINCT
    place_id,
    transfers.pnu,
    transfers.pnu = parcels.pnu AS of_now,
    transfer_history_seq AS nth,
    trim(parcel_history_seq) AS own_nth,
    nullif(trim(reason), '') AS reason,
    moved_at AS written,
    day_of(moved_at) AS moved_at
  FROM transfers JOIN parcels USING (place_id)
),
one_movement AS (
  -- 옛 번호와 지금 번호 쪽에 다 적힌 이동은 지금 번호의 것 하나다.
  FROM movement
  QUALIFY rank() OVER (PARTITION BY place_id, moved_at, reason ORDER BY of_now DESC, pnu DESC) = 1
)
SELECT
  place_id,
  list({'reason': reason, 'moved_at': moved_at} ORDER BY moved_at DESC NULLS LAST, nth DESC, own_nth DESC NULLS LAST)
    FILTER (WHERE reason IS NOT NULL OR moved_at IS NOT NULL) AS value,
  list(if_unread('moved_at', written, moved_at)) AS unread
FROM one_movement
GROUP BY place_id
