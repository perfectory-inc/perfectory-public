-- 취소되지 않았고 이 필지의 것으로 확인된 실거래의 가장 늦은 계약 달(YYYYMM).
SELECT
  pnu,
  list_max(list_transform(
    list_filter(
      from_json(
        json_extract(real_transaction_json, '$.transactions'),
        '[{"deal_date": "VARCHAR", "cancelled": "BOOLEAN", "place_identity_grade": "VARCHAR", "place_tier": "VARCHAR"}]'),
      lambda deal: deal.deal_date IS NOT NULL
        AND NOT coalesce(deal.cancelled, false)
        -- 주소가 필지를 정했거나, 지번이 가려진 거래면 점수가 기준을 넘어 이어진 것만 센다.
        AND (coalesce(deal.place_identity_grade <> 'inferred_score', false)
          OR coalesce(deal.place_tier = 'linked', false))),
    lambda deal: replace(left(deal.deal_date, 7), '-', ''))) AS last_trade_ym
FROM parcel_trades
