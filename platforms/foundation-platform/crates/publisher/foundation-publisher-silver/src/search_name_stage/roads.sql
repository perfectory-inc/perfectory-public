-- Every building's road address the 주소정보 전자지도 gives (silver.juso_road_address, the official
-- source of road addresses): its 시군구, its 도로명, its 건물번호 (main and sub, 0 when none), whether
-- it is underground (지하) and the parcel it stands on. The search names take each road's name from
-- it, the search service's copy each building number.
--
-- Input: the table named by `addresses`, the current rows with the columns pnu, sigungu_code,
-- road_name, building_main_no, building_sub_no and underground.
CREATE OR REPLACE TEMP MACRO search_road_addresses(addresses) AS TABLE
SELECT DISTINCT sigungu_code AS sigungu, road_name, building_main_no AS main_no,
       building_sub_no AS sub_no, underground, pnu
FROM query_table(addresses)
WHERE pnu IS NOT NULL AND coalesce(road_name, '') <> '';
