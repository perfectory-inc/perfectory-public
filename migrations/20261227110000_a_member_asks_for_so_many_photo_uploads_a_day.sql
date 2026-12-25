-- A member asks for at most x-listing.photo_upload.per_member_per_day photo uploads in 24 hours (listing.contract.json):
-- each one asked is a row here, counted under the member's lock. A row says nothing after its day, so the daily erasure
-- run ends it then, and a leaving member's at once.
CREATE TABLE listing.photo_upload (
    upload_id uuid PRIMARY KEY,
    member_id uuid NOT NULL,
    asked_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX photo_upload_member ON listing.photo_upload (member_id, asked_at);

-- The listing erasure role calls this from erase-owner and holds no DELETE. Answers how many rows left.
CREATE FUNCTION listing.photo_uploads_ended(leaving uuid[]) RETURNS bigint
LANGUAGE sql SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
    WITH ended AS (
        DELETE FROM listing.photo_upload
         WHERE member_id = ANY (leaving) OR asked_at < now() - interval '24 hours'
        RETURNING 1
    )
    SELECT count(*) FROM ended;
$$;

REVOKE ALL ON FUNCTION listing.photo_uploads_ended(uuid[]) FROM PUBLIC;
