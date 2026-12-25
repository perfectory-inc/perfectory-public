-- The listing store's head, as the code server's observer reads it (contract collect.observed_sources listing_store):
-- how many version events the listing service has written and the newest one's time. It moves with each new version,
-- and when an erasure deletes events, so the lane that loads the versions into the lakehouse runs on that change alone.
-- The observer's role executes this and reads nothing else.
CREATE FUNCTION catalog.listing_version_head() RETURNS text
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = catalog, pg_temp AS $$
    SELECT count(*) || ':' || coalesce(max(occurred_at)::text, '')
    FROM catalog.outbox_event
    WHERE type = 'listing.version.appended.v1'
$$;

REVOKE ALL ON FUNCTION catalog.listing_version_head() FROM PUBLIC;
