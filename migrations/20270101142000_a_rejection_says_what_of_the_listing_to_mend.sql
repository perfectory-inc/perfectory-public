-- What of the listing the reviewer pointed at, beside their words; null for one of before.
CREATE OR REPLACE VIEW listing.rejection_reason AS
SELECT object_id AS listing_id,
    (after->>'version')::integer AS version,
    reason,
    after->'to_mend' AS to_mend
FROM listing.audit_event
WHERE source = 'listing' AND object_type = 'listing' AND action = 'listing.reject';
