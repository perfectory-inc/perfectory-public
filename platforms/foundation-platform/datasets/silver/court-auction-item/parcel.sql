SELECT court_office_code, case_no, property_seq, item_seq,
  source_code_pnu_raw AS code,
  court_addresses(address_sido_name, address_sigungu_name, address_dong_name, address_ri_name, representative_lot_raw,
                  road_name, building_no_raw) AS addresses
FROM rows
