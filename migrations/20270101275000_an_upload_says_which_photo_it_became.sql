-- A listing names only the photos the confirm answered its lister (listing.contract.json photo_upload_reason): the
-- confirm writes here which photo the upload became, null until then. That row stays until its member leaves; one that
-- came to no photo says nothing after its day, as before.
SET LOCAL lock_timeout = '10s';

ALTER TABLE listing.photo_upload ADD COLUMN photo text;
CREATE INDEX photo_upload_photo ON listing.photo_upload (member_id, photo) WHERE photo IS NOT NULL;

CREATE OR REPLACE FUNCTION listing.photo_uploads_ended(leaving uuid[]) RETURNS bigint
LANGUAGE sql SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
    WITH ended AS (
        DELETE FROM listing.photo_upload
         WHERE member_id = ANY (leaving) OR (photo IS NULL AND asked_at < now() - interval '24 hours')
        RETURNING 1
    )
    SELECT count(*) FROM ended;
$$;
