-- The member service tells a listing's owner what review made of it and that someone took an interest in it. It
-- reads the listing service's version events (`listing.version.appended.v1`, whose payload carries the version's
-- owner) through this view alone: never the listing store, and the listing service writes nothing of a member.
CREATE VIEW catalog.listing_version_event AS
SELECT event_id,
    payload->>'listing_id' AS listing_id,
    (payload->>'version')::integer AS version,
    payload->>'status' AS status,
    (payload->>'owner_member_id')::uuid AS owner_member_id,
    occurred_at
FROM catalog.outbox_event
WHERE type = 'listing.version.appended.v1';

-- The member service's two reads: the recent versions, and a listing's versions by id.
CREATE INDEX outbox_listing_version_recent ON catalog.outbox_event (occurred_at)
    WHERE type = 'listing.version.appended.v1';
CREATE INDEX outbox_listing_version_of ON catalog.outbox_event ((payload->>'listing_id'), ((payload->>'version')::integer))
    WHERE type = 'listing.version.appended.v1';
