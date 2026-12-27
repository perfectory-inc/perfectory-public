-- A listing whose land was divided or merged away says so, until its lister names the land again: which of its parcels
-- ended, by the numbers it says, and when that was first seen.
ALTER TABLE listing.listing
    ADD COLUMN land_ended_at timestamptz,
    ADD COLUMN ended_pnus text[];
CREATE INDEX listing_land_ended ON listing.listing (land_ended_at, listing_id) WHERE land_ended_at IS NOT NULL;
