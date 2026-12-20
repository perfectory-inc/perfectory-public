-- A member's report of a published listing and a reviewer's one decision on it (config/listing.contract.json
-- x-listing.report; the listing service's src/report.rs). Both are appended and never rewritten: a report's status is
-- whether it has a decision. The reasons and decisions are the contract's, checked by the service, so no CHECK spells
-- them twice. They are dispute records (config/privacy-retention.contract.json dispute_record): a listing deleted past
-- its own period leaves its reports, which name it by id alone.

CREATE TABLE listing.listing_report (
    report_id uuid PRIMARY KEY,
    listing_id uuid NOT NULL,
    -- The version the reporter saw: what a reviewer compares with the listing now.
    listing_version integer NOT NULL,
    reporter_member_id uuid NOT NULL,
    -- Who the listing named when it was reported: a restriction holds them, and the notifications tell them.
    owner_member_id uuid,
    brokerage_id uuid,
    reason text NOT NULL,
    memo text,
    reported_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX listing_report_by_reporter ON listing.listing_report (reporter_member_id, reported_at);
CREATE INDEX listing_report_of_listing ON listing.listing_report (listing_id, reported_at);

CREATE TABLE listing.listing_report_decision (
    report_id uuid PRIMARY KEY REFERENCES listing.listing_report (report_id) ON DELETE CASCADE,
    decision text NOT NULL,
    -- The reviewer's note: for the staff and the audit, never told to the reporter or the owner.
    note text,
    restrict_until timestamptz,
    -- The reviewer's token subject, as the audit event's actor.
    decided_by text NOT NULL,
    decided_at timestamptz NOT NULL DEFAULT now(),
    CHECK ((decision = 'restrict') = (restrict_until IS NOT NULL))
);

-- The open reports, the oldest first: the review queue.
CREATE INDEX listing_report_waiting ON listing.listing_report (reported_at, report_id);

-- Who may not list or submit, until when: a restrict decision holds the owner and the office its listing named.
CREATE VIEW listing.posting_restriction AS
SELECT r.owner_member_id, r.brokerage_id, d.restrict_until AS until, d.report_id
FROM listing.listing_report AS r
JOIN listing.listing_report_decision AS d USING (report_id)
WHERE d.restrict_until IS NOT NULL;

-- The member service tells the reporter and the owner of a decision from these events alone, never the report store.
CREATE VIEW listing.listing_report_event AS
SELECT event_id,
    (payload->>'report_id')::uuid AS report_id,
    payload->>'listing_id' AS listing_id,
    payload->>'decision' AS decision,
    (payload->>'reporter_member_id')::uuid AS reporter_member_id,
    (payload->>'owner_member_id')::uuid AS owner_member_id,
    occurred_at
FROM listing.outbox_event
WHERE type = 'listing_report.decided.v1';
