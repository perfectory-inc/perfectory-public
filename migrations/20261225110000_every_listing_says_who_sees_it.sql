-- Every listing says who sees it: the contract's visibility, required from now. Each listing whose newest version
-- names none is its next version naming it, verified_business where the old flag business_member_only held it to
-- business members and public otherwise (the public read served it to anyone until now), the flag gone. Appended with
-- its outbox event as the service appends a version, so the lakehouse's history and the list's copy have it too; no
-- version is rewritten. A listing whose newest is a draft over a published version keeps that version unseen until
-- its revision is published.
WITH appended AS (
    INSERT INTO listing.listing_version
        (listing_id, version, status, published_at, updated_at, primary_pnu, place_id, contract, attributes,
         owner_member_id, brokerage_id, business_id)
    SELECT listing_id, version + 1, status, published_at, now(), primary_pnu, place_id, contract,
        (attributes - 'business_member_only') || jsonb_build_object('visibility',
            CASE WHEN attributes->'business_member_only' = 'true'::jsonb THEN 'verified_business' ELSE 'public' END),
        owner_member_id, brokerage_id, business_id
    FROM listing.listing_current
    WHERE NOT attributes ? 'visibility'
    RETURNING *
)
INSERT INTO listing.outbox_event (event_id, type, payload, occurred_at)
SELECT gen_random_uuid(), 'listing.version.appended.v1', jsonb_build_object('listing_id', listing_id, 'version', version,
    'status', status, 'contract', contract, 'recorded_at', recorded_at, 'owner_member_id', owner_member_id,
    'listing', jsonb_build_object('listing_id', listing_id, 'status', status, 'version', version,
        'published_at', published_at, 'updated_at', updated_at, 'primary_pnu', primary_pnu, 'place_id', place_id)
        || attributes), recorded_at
FROM appended;
