-- What a listing's card and its complex's page say of it, read with its land's other values.
ALTER TABLE listing.listing
    ADD COLUMN enclosing_complex_id text,
    ADD COLUMN zone_name text,
    ADD COLUMN built_year integer,
    ADD COLUMN building_name text,
    ADD COLUMN floor_label text,
    -- Which reading of the documents the values are of: a reading that learns to tell more is of a higher number, and
    -- every listing read before it is read again. What the service before this one reads keeps the 0.
    ADD COLUMN place_reading integer NOT NULL DEFAULT 0;
CREATE INDEX listing_in_complex ON listing.listing (enclosing_complex_id)
    WHERE publication = 'published' AND enclosing_complex_id IS NOT NULL;
