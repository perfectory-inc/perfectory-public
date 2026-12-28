-- 장소마다 공매 문서 하나. 일찍 마감하는 회차부터 싣고, 물건과 공고는 그것을 처음 부른 회차와 함께 한 번만 싣는다.
WITH named AS (
  SELECT
    *,
    row_number() OVER (PARTITION BY place_id, cltr_mng_no ORDER BY ends_us, pbct_cdtn_no) = 1 AS first_item,
    row_number() OVER (PARTITION BY place_id, onbid_pbanc_no, pbct_no ORDER BY ends_us, cltr_mng_no, pbct_cdtn_no) = 1
      AS first_announcement
  FROM entries
),
sized AS (
  SELECT
    *,
    length(entry_json) + 1
    + CASE WHEN first_item AND item_json IS NOT NULL THEN length(item_json) + 1 ELSE 0 END
    + CASE WHEN first_announcement AND announcement_json IS NOT NULL THEN length(announcement_json) + 1 ELSE 0 END
      AS size
  FROM named
),
kept AS (
  -- 문서 한도 256KiB 에서 겉 1KiB 를 뺀 만큼만 싣는다. 늦게 마감하는 회차부터 빠진다.
  SELECT *
  FROM sized
  QUALIFY sum(size) OVER (
    PARTITION BY place_id ORDER BY ends_us, cltr_mng_no, pbct_cdtn_no ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW
  ) <= 261120
)
SELECT
  place_id,
  '{"rounds":[' || string_agg(entry_json, ',' ORDER BY ends_us, cltr_mng_no, pbct_cdtn_no)
  || '],"items":['
  || coalesce(string_agg(item_json, ',' ORDER BY cltr_mng_no) FILTER (WHERE first_item AND item_json IS NOT NULL), '')
  || '],"announcements":['
  || coalesce(string_agg(announcement_json, ',' ORDER BY onbid_pbanc_no NULLS FIRST, pbct_no NULLS FIRST)
       FILTER (WHERE first_announcement AND announcement_json IS NOT NULL), '')
  || '],"source_datasets":["data.go.kr:15157207","data.go.kr:15157254","data.go.kr:15157247","data.go.kr:15157251","data.go.kr:15157216","data.go.kr:15157222","data.go.kr:15157218"]}'
    AS public_auction_json
FROM kept
GROUP BY place_id
