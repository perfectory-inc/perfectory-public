-- The member flow probe (aws-platform.contract.json identity.synthetic_members, kind `probe`) lists, reports and takes
-- down a listing in production every day, and no one else may ever see one. The listing service marks the listing here
-- before its first version, from the member service's answer alone; no request sets or clears it. A marked listing is
-- shown under the visibility `probe`, which listing.listed gives to no audience: a new screen that forgets the rule
-- still shows none. The mark is an id alone, and stays when the listing leaves with its period.
CREATE TABLE listing.probe_listing (
    listing_id uuid PRIMARY KEY,
    recorded_at timestamptz NOT NULL DEFAULT now()
);

CREATE OR REPLACE FUNCTION listing.a_version_moves_what_is_shown() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
BEGIN
    IF NEW.primary_pnu IS NOT NULL THEN
        INSERT INTO listing.listing_place (primary_pnu) VALUES (NEW.primary_pnu) ON CONFLICT DO NOTHING;
    END IF;
    IF NEW.status = 'published' THEN
        INSERT INTO listing.shown_listing (listing_id, version, visibility, primary_pnu, fields)
        VALUES (NEW.listing_id, NEW.version,
                CASE WHEN EXISTS (SELECT FROM listing.probe_listing AS p WHERE p.listing_id = NEW.listing_id)
                     THEN 'probe' ELSE NEW.attributes ->> 'visibility' END,
                NEW.primary_pnu,
                listing.scalar_fields(NEW.attributes || jsonb_build_object('primary_pnu', NEW.primary_pnu)))
        ON CONFLICT (listing_id) DO UPDATE SET version = EXCLUDED.version, visibility = EXCLUDED.visibility,
            primary_pnu = EXCLUDED.primary_pnu, fields = EXCLUDED.fields;
    ELSIF NEW.status IN ('paused', 'closed') THEN
        DELETE FROM listing.shown_listing WHERE listing_id = NEW.listing_id;
    END IF;
    RETURN NULL;
END;
$$;
