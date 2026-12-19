-- Every building's road address the building register gives: its 시군구 (its title's PNU's), its
-- 도로명, its 건물번호 (main and sub, 0 when none) and the parcel it stands on. Read by the address
-- resolver's one reading of a register road address (place_register_road, address.sql), so a road
-- address names the parcel here that it names there. The search names take each road's name from it,
-- the search service's copy each building number.
--
-- Input: the table named by `titles`, with the columns pnu and road_address_raw.
CREATE OR REPLACE TEMP MACRO search_road_addresses(titles) AS TABLE
SELECT DISTINCT left(pnu, 5) AS sigungu, road_name, main_no, sub_no, pnu
FROM (
  SELECT pnu,
         regexp_extract(road_address_raw, place_register_road(), 2) AS road_name,
         TRY_CAST(regexp_extract(road_address_raw, place_register_road(), 3) AS INTEGER) AS main_no,
         coalesce(TRY_CAST(regexp_extract(road_address_raw, place_register_road(), 4) AS INTEGER), 0) AS sub_no
  FROM query_table(titles)
  WHERE pnu IS NOT NULL AND coalesce(road_address_raw, '') <> ''
)
WHERE road_name <> '' AND main_no IS NOT NULL;
