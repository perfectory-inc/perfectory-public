-- What a deal sold of its parcel and what a square metre of it cost: columns of a SELECT over deals, the one rule of the
-- data API and of the parcels' documents. What sold whole is priced over its land, a unit of a building over its own
-- area. @land@: whether the deal is of land alone, null for a kind the rule is not of.
CASE WHEN (@land@) IS NULL THEN NULL WHEN building_type = '집합' THEN 'building'
     WHEN @land@ OR building_type = '일반' THEN 'land' END AS price_basis,
CASE WHEN (@land@) IS NULL THEN NULL WHEN share_dealing_type = '지분' THEN 'share' WHEN price_basis = 'land' THEN 'whole'
     WHEN price_basis = 'building' THEN 'unit' ELSE 'unknown' END AS sold,
round(deal_amount_10k_krw / nullif(CASE price_basis WHEN 'land' THEN land_area_m2 WHEN 'building' THEN building_area_m2 END, 0), 2)
  AS price_10k_krw_per_m2
