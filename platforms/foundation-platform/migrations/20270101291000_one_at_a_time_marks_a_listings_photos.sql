-- Until when one task alone sets which photos of a listing the parcel edge shows (photo::mark): what one that stopped
-- halfway asked of the photo store may land late, over what another set since.
SET LOCAL lock_timeout = '10s';

ALTER TABLE listing.listing ADD COLUMN photos_marking_until timestamptz;
