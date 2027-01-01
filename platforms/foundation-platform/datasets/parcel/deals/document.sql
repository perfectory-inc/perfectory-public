-- 표의 문서에서 쓰는 칸만 편다. 금액과 넓이의 0 은 안 적은 것이고, 보증금과 월세금의 0 은 없다는 말이다.
SELECT
  place_id,
  [
    {
      'row_key': deal.row_key,
      'dataset_slug': deal.dataset_slug,
      'deal_date': deal.deal_date,
      'deal_amount_10k_krw': nullif(deal.deal_amount_10k_krw, 0),
      'deposit_10k_krw': deal.deposit_10k_krw,
      'monthly_rent_10k_krw': deal.monthly_rent_10k_krw,
      'building_area_m2': nullif(deal.building_area_m2, 0),
      'building_area_kind': deal.building_area_kind,
      'land_area_m2': nullif(deal.land_area_m2, 0),
      'land_area_kind': deal.land_area_kind,
      'floor': deal.floor,
      'build_year': nullif(deal.build_year, 0),
      'share_dealing_type': deal.share_dealing_type,
      'cancelled': deal.cancelled,
      'cancel_date': deal.cancel_date,
      'placed': CASE WHEN deal.place_identity_grade IN ('code_exact', 'code_superseded') THEN 'exact' ELSE deal.place_tier END,
      'place_candidate_count': deal.place_candidate_count,
      'place_lots': deal.place_lots,
      'sold': deal.sold,
      'price_10k_krw_per_m2': deal.price_10k_krw_per_m2,
      'price_basis': deal.price_basis
    }
    FOR deal IN from_json_strict(
      real_transaction_json::JSON -> '$.transactions',
      '[{
        "row_key": "VARCHAR",
        "dataset_slug": "VARCHAR", "deal_date": "VARCHAR", "deal_amount_10k_krw": "BIGINT", "deposit_10k_krw": "BIGINT",
        "monthly_rent_10k_krw": "BIGINT", "building_area_m2": "DOUBLE", "building_area_kind": "VARCHAR", "land_area_m2": "DOUBLE",
        "land_area_kind": "VARCHAR", "floor": "VARCHAR", "build_year": "BIGINT", "share_dealing_type": "VARCHAR", "cancelled": "BOOLEAN",
        "cancel_date": "VARCHAR", "place_identity_grade": "VARCHAR", "place_tier": "VARCHAR", "place_candidate_count": "BIGINT",
        "place_lots": ["VARCHAR"], "sold": "VARCHAR", "price_10k_krw_per_m2": "DOUBLE", "price_basis": "VARCHAR"
      }]'
    )
  ] AS records,
  transaction_total AS total
FROM deals
-- 거래가 없는 공장 땅도 표에는 빈 문서로 있다.
WHERE transaction_total > 0
