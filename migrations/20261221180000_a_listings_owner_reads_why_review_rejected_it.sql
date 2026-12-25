-- A listing's owner reads why review rejected it: the reviewer's reason is in the rejection's audit event (source
-- listing, action listing.reject, its after the rejected version) and nowhere else, so the listing service reads it
-- through this view alone, never the audit chain.
CREATE VIEW listing.rejection_reason AS
SELECT object_id AS listing_id,
    (after->>'version')::integer AS version,
    reason
FROM audit.event
WHERE source = 'listing' AND object_type = 'listing' AND action = 'listing.reject';
