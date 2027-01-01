-- 장소마다 공매 문서 하나. 회차를 하나도 빼지 않고 일찍 마감하는 것부터 싣는다(큰 문서는 싣는 레인이 쪽으로 나눈다).
-- 물건과 공고는 그것을 처음 부른 회차와 함께 한 번만 싣는다.
WITH named AS (
  SELECT
    *,
    row_number() OVER (PARTITION BY place_id, cltr_mng_no ORDER BY ends_us, pbct_cdtn_no) = 1 AS first_item,
    row_number() OVER (PARTITION BY place_id, onbid_pbanc_no, pbct_no ORDER BY ends_us, cltr_mng_no, pbct_cdtn_no) = 1
      AS first_announcement
  FROM entries
)
SELECT
  place_id,
  homes_hidden(personal_numbers_hidden('{"rounds":[' || string_agg(entry_json, ',' ORDER BY ends_us, cltr_mng_no, pbct_cdtn_no)
  || '],"items":['
  || coalesce(string_agg(item_json, ',' ORDER BY cltr_mng_no) FILTER (WHERE first_item AND item_json IS NOT NULL), '')
  || '],"announcements":['
  || coalesce(string_agg(announcement_json, ',' ORDER BY onbid_pbanc_no NULLS FIRST, pbct_no NULLS FIRST)
       FILTER (WHERE first_announcement AND announcement_json IS NOT NULL), '')
  || '],"source_datasets":["data.go.kr:15157207","data.go.kr:15157254","data.go.kr:15157247","data.go.kr:15157251","data.go.kr:15157216","data.go.kr:15157222","data.go.kr:15157218"]}'))
    AS public_auction_json
FROM named
GROUP BY place_id
