-- When a server took the listing to read its land: another leaves it alone meanwhile. A server holds no connection while it
-- reads, so it is written down here. Nothing anyone is told of changes by it (`what_is_out_changes`).
SET LOCAL lock_timeout = '10s';

ALTER TABLE listing.listing ADD COLUMN place_taken_at timestamptz;

CREATE OR REPLACE FUNCTION listing.told_alike(before listing.listing, after listing.listing) RETURNS boolean
LANGUAGE plpgsql IMMUTABLE PARALLEL SAFE AS $$
BEGIN
    after.version := before.version;
    after.revision := before.revision;
    after.revision_version := before.revision_version;
    after.updated_at := before.updated_at;
    after.ask_on := before.ask_on;
    after.asked_at := before.asked_at;
    after.place_read_at := before.place_read_at;
    after.place_taken_at := before.place_taken_at;
    after.place_reading := before.place_reading;
    after.place_edition := before.place_edition;
    after.photos_marked_version := before.photos_marked_version;
    RETURN after IS NOT DISTINCT FROM before;
END;
$$;
