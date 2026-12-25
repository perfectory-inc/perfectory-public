-- 매각된 물건은 필지 번호를 따로 적은 칸이 없어 주소로만 찾는다.
SELECT court_office_code, case_no, property_seq, item_seq,
  court_addresses(address_sido_name, address_sigungu_name, address_dong_name, address_ri_name, representative_lot_raw,
                  road_name, building_no_raw) AS addresses
FROM rows
