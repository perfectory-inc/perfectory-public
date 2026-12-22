-- The list, the map and the filter read the listing database alone.
--
-- listing.shown_listing holds one row per listing the public may see: the listing whose newest published, paused or
-- closed version is a published one. A trigger moves it with each version, in the writer's transaction, so a list
-- never reads the versions to find the newest, and a draft under review never hides the published one. `fields` is
-- the version's scalar values alone (what a filter compares); the whole document stays in listing.listing_version.
--
-- listing.listing_place holds one row per PNU a listing names, whatever its stage: the parcel's current PNU, its
-- place, its marker point and its filter attributes. The lakehouse is their record; the lane listing_place_load
-- writes them here, and a table emptied and loaded again is the same table. The trigger adds the row of a new PNU
-- (updated_at null: not looked for yet), the lane fills it, and removes the row no listing names any more.
CREATE TABLE listing.shown_listing (
    listing_id uuid PRIMARY KEY,
    version integer NOT NULL,
    visibility text,
    primary_pnu text,
    fields jsonb NOT NULL,
    FOREIGN KEY (listing_id, version) REFERENCES listing.listing_version (listing_id, version) ON DELETE CASCADE
);
CREATE INDEX shown_listing_primary_pnu ON listing.shown_listing (primary_pnu);

CREATE TABLE listing.listing_place (
    primary_pnu text PRIMARY KEY CHECK (primary_pnu ~ '^[0-9]{19}$'),
    wanted_at timestamptz NOT NULL DEFAULT now(),
    current_pnu text CHECK (current_pnu ~ '^[0-9]{19}$'),
    place_id text,
    point public.geometry(Point, 4326),
    attributes jsonb NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(attributes) = 'object'),
    -- no_parcel: no served parcel has this PNU. no_marker: the parcel is served and has no point.
    missing_reason text CHECK (missing_reason IN ('no_parcel', 'no_marker')),
    updated_at timestamptz,
    CHECK ((point IS NULL AND updated_at IS NOT NULL) = (missing_reason IS NOT NULL))
);
CREATE INDEX listing_place_point ON listing.listing_place USING gist (point);

-- The tables' snapshots the rows were last read at: while they stand, a run reads the new PNUs alone.
CREATE TABLE listing.listing_place_read (
    only_row boolean PRIMARY KEY DEFAULT true CHECK (only_row),
    pins text NOT NULL,
    read_at timestamptz NOT NULL DEFAULT now()
);

CREATE FUNCTION listing.scalar_fields(document jsonb) RETURNS jsonb
LANGUAGE sql IMMUTABLE AS $$
    SELECT coalesce(jsonb_object_agg(key, value), '{}'::jsonb)
      FROM jsonb_each(document)
     WHERE jsonb_typeof(value) NOT IN ('object', 'array', 'null')
$$;

-- SECURITY DEFINER: each role that appends a version (the listing service, the erasure, the hold, the import) moves
-- the two tables by appending, and holds no right to write them.
CREATE FUNCTION listing.a_version_moves_what_is_shown() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
BEGIN
    IF NEW.primary_pnu IS NOT NULL THEN
        INSERT INTO listing.listing_place (primary_pnu) VALUES (NEW.primary_pnu) ON CONFLICT DO NOTHING;
    END IF;
    IF NEW.status = 'published' THEN
        INSERT INTO listing.shown_listing (listing_id, version, visibility, primary_pnu, fields)
        VALUES (NEW.listing_id, NEW.version, NEW.attributes ->> 'visibility', NEW.primary_pnu,
                listing.scalar_fields(NEW.attributes || jsonb_build_object('primary_pnu', NEW.primary_pnu)))
        ON CONFLICT (listing_id) DO UPDATE SET version = EXCLUDED.version, visibility = EXCLUDED.visibility,
            primary_pnu = EXCLUDED.primary_pnu, fields = EXCLUDED.fields;
    ELSIF NEW.status IN ('paused', 'closed') THEN
        DELETE FROM listing.shown_listing WHERE listing_id = NEW.listing_id;
    END IF;
    RETURN NULL;
END;
$$;
CREATE TRIGGER a_version_moves_what_is_shown AFTER INSERT ON listing.listing_version
    FOR EACH ROW EXECUTE FUNCTION listing.a_version_moves_what_is_shown();

INSERT INTO listing.shown_listing (listing_id, version, visibility, primary_pnu, fields)
SELECT listing_id, version, attributes ->> 'visibility', primary_pnu,
       listing.scalar_fields(attributes || jsonb_build_object('primary_pnu', primary_pnu))
  FROM (SELECT DISTINCT ON (listing_id) * FROM listing.listing_version
         WHERE status IN ('published', 'paused', 'closed') ORDER BY listing_id, version DESC) AS newest
 WHERE status = 'published';
INSERT INTO listing.listing_place (primary_pnu)
SELECT primary_pnu FROM listing.listing_current WHERE primary_pnu IS NOT NULL
UNION SELECT primary_pnu FROM listing.shown_listing WHERE primary_pnu IS NOT NULL;

-- The listings `audience` sees, each with where it is: the one statement of the visibility rule. The list, the count,
-- the map's tiles, one listing's read and the photos the edge serves all read it. `public` is seen by anyone,
-- `verified_business` by that audience alone; `private`, and a version that names no visibility, by none here.
-- A plain SQL function with no setting of its own, so the planner takes it into the query that names it.
CREATE FUNCTION listing.listed(audience text)
RETURNS TABLE (listing_id uuid, version integer, fields jsonb, point public.geometry, place jsonb)
LANGUAGE sql STABLE AS $$
    SELECT s.listing_id, s.version, s.fields, p.point, coalesce(p.attributes, '{}'::jsonb)
      FROM listing.shown_listing AS s LEFT JOIN listing.listing_place AS p USING (primary_pnu)
     WHERE s.visibility = 'public' OR (s.visibility = 'verified_business' AND audience = 'verified_business')
$$;

-- The head the code server observes (contract collect.observed_sources listing_places): it moves when a listing names a
-- PNU no listing named before, and not when one is edited, reviewed or closed.
CREATE FUNCTION listing.listing_place_head() RETURNS text
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
    SELECT count(*) || ':' || coalesce(max(wanted_at)::text, '') FROM listing.listing_place
$$;
REVOKE ALL ON FUNCTION listing.listing_place_head() FROM PUBLIC;
