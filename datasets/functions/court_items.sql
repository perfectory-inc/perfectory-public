-- 법원경매의 목록 한 칸에 든 것들, 온 차례(`n`, 1부터)와 함께. 객체가 아닌 것은 세지 않고, 목록이 아닌 칸에는 없다.
CREATE OR REPLACE TEMP MACRO court_items(v) AS list_transform(
  CASE WHEN json_type(v) = 'ARRAY' THEN list_filter(json_extract(v, '$[*]'), lambda x: json_type(x) = 'OBJECT') END,
  lambda x, place: {'n': CAST(place AS INTEGER), 'item': x}
);
