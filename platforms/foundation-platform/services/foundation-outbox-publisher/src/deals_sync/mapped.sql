-- The deals of the years written whose lot number the source gives whole, each at its parcel's marker point.
--
-- Inputs: @deals@ (part, kind, pnu, the deal's fields), placed_codes, and the current rows of the parcels' marker points
-- (@located@), read for the parcels mapped_held names.
--
-- Output: mapped_rows, a deal a row, `lat` null where no parcel in force has the number.

CREATE OR REPLACE TEMP TABLE mapped_deals AS
SELECT d.* REPLACE (coalesce(c.current_code, left(d.pnu, 10)) || substr(d.pnu, 11) AS pnu)
FROM (@deals@) d LEFT JOIN placed_codes c ON c.code = left(d.pnu, 10);

CREATE OR REPLACE TEMP TABLE mapped_parcels AS SELECT DISTINCT pnu FROM mapped_deals;

CREATE OR REPLACE TEMP TABLE mapped_held AS @held@;

CREATE OR REPLACE TEMP TABLE mapped_rows AS
SELECT d.*, p.at.lat AS lat, p.at.lon AS lon,
       -- The map's own squares (web mercator) of zoom 14, about 2 km a side: the address a screen asks by.
       CAST(floor((p.at.lon + 180) / 360 * 16384) AS INTEGER) AS x,
       CAST(floor((1 - asinh(tan(radians(p.at.lat))) / pi()) / 2 * 16384) AS INTEGER) AS y
FROM mapped_deals d LEFT JOIN (@located@) p USING (pnu);
