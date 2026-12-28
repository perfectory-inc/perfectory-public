-- The edition of the parcels the listing's land was read in (place::values), null while there was none. A published one
-- read in another than the doors answer from now is read again.
SET LOCAL lock_timeout = '10s';

ALTER TABLE listing.listing ADD COLUMN place_edition text;
