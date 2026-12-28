-- The by-parcel bake read through this view the numbers the listings are at. A listing is joined to its land by place,
-- so no number that goes leaves one behind, and the bake reads no listing.
SET LOCAL lock_timeout = '10s';

-- squawk-ignore ban-drop-view -- no release reads it since 20270101262000
DROP VIEW listing.parcel_number;
