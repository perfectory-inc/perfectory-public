-- The listing events that wait in the outbox, delivered to the member service's inbox as the relay delivers them
-- (services/foundation-api/src/listing_relay.rs), and marked delivered.
INSERT INTO member.listing_event (event_id, listing_id, version, status, owner_member_id, occurred_at)
SELECT event_id, payload->>'listing_id', (payload->>'version')::integer, payload->>'status',
    (payload->>'owner_member_id')::uuid, occurred_at
FROM listing.outbox_event
WHERE published_at IS NULL AND type = 'listing.version.appended.v1'
    AND payload->>'listing_id' IS NOT NULL AND payload->>'version' IS NOT NULL AND payload->>'status' IS NOT NULL
    AND payload->>'owner_member_id' IS NOT NULL
ON CONFLICT DO NOTHING;

INSERT INTO member.listing_report_event (event_id, report_id, listing_id, decision, reporter_member_id, owner_member_id,
    brokerage_id, occurred_at)
SELECT event_id, (payload->>'report_id')::uuid, payload->>'listing_id', payload->>'decision',
    (payload->>'reporter_member_id')::uuid, (payload->>'owner_member_id')::uuid, (payload->>'brokerage_id')::uuid,
    occurred_at
FROM listing.outbox_event
WHERE published_at IS NULL AND type = 'listing_report.decided.v1'
    AND payload->>'report_id' IS NOT NULL AND payload->>'listing_id' IS NOT NULL AND payload->>'decision' IS NOT NULL
    AND payload->>'reporter_member_id' IS NOT NULL
ON CONFLICT DO NOTHING;

UPDATE listing.outbox_event SET published_at = now(), lease_owner = NULL, lease_until = NULL
WHERE published_at IS NULL AND type IN ('listing.version.appended.v1', 'listing_report.decided.v1');
UPDATE catalog.outbox_quarantine SET resolved_at = now(), resolution_kind = 'replayed', updated_at = now(),
    version = version + 1
WHERE source_outbox_table = 'listing.outbox_event' AND resolved_at IS NULL;
