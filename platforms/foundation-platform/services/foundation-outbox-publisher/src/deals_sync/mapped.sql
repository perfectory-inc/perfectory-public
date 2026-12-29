-- The deals of the files written whose lot number the source gives whole, each at its parcel's marker point.
--
-- Inputs: resolved (part, kind, the deal's fields and `place_id`, the parcel its address names:
-- real_transaction_placement_stage), deal_places (the places, each with the number it shows and its point).
--
-- Output: mapped_rows, a deal a row, `lat` null where no parcel standing today had the number.

CREATE OR REPLACE TEMP TABLE mapped_rows AS
SELECT d.part, d.kind, p.pnu, p.place_id, d.legal_dong_code, d.deal_date, d.deal_amount_10k_krw, d.land_area_m2,
       d.building_area_m2, d.building_type, d.share_dealing_type, d.row_key, p.lat, p.lon,
       -- The map's own squares (web mercator) of zoom 14, about 2 km a side: the address a screen asks by.
       CAST(floor((p.lon + 180) / 360 * 16384) AS INTEGER) AS x,
       CAST(floor((1 - asinh(tan(radians(p.lat))) / pi()) / 2 * 16384) AS INTEGER) AS y
FROM resolved d LEFT JOIN deal_places p USING (place_id);
