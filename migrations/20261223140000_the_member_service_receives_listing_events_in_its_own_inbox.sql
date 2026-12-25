-- The member service tells a listing's owner of a review and of an interest taken from the listing service's version
-- events, and reads them from its own inbox (scale-ledger S82: every service reads only its own schema): the outbox
-- relay delivers each listing.version.appended.v1 of listing.outbox_event here, once by its event id, as a message
-- broker delivers to a consumer's inbox. What the member service needs of an event, nothing of the listing itself.
CREATE TABLE member.listing_event (
    event_id uuid PRIMARY KEY,
    listing_id text NOT NULL,
    version integer NOT NULL,
    status text NOT NULL,
    owner_member_id uuid NOT NULL,
    occurred_at timestamptz NOT NULL,
    received_at timestamptz NOT NULL DEFAULT now()
);
-- A version's event before it (a review follows in_review) and a listing's newest (its owner).
CREATE INDEX listing_event_of ON member.listing_event (listing_id, version);
-- A leaving owner's events go with their other activity (config/privacy-retention.contract.json member_activity).
CREATE INDEX listing_event_owner ON member.listing_event (owner_member_id);

-- The events so far, as the view the member service read gave them.
INSERT INTO member.listing_event (event_id, listing_id, version, status, owner_member_id, occurred_at)
SELECT event_id, listing_id, version, status, owner_member_id, occurred_at FROM listing.listing_version_event
WHERE listing_id IS NOT NULL AND version IS NOT NULL AND status IS NOT NULL AND owner_member_id IS NOT NULL;

-- Its one reader, the member service, reads member.listing_event from this release.
-- squawk-ignore ban-drop-view
DROP VIEW listing.listing_version_event;
