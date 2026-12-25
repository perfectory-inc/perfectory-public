-- A member's papers (certificates, powers of attorney, seal certificates, title deeds) are kept as pictures whose
-- resident registration numbers are painted over past their seventh digit (services/foundation-member-api papers.rs).
-- One row a time a paper was painted, by the service once and by staff as often as they need: the newest is how it
-- stands. It goes with its paper.

CREATE TABLE member.paper_masking (
    masking_id uuid PRIMARY KEY,
    document_id uuid REFERENCES member.broker_document (document_id) ON DELETE CASCADE,
    certificate_id uuid REFERENCES member.business_certificate (certificate_id) ON DELETE CASCADE,
    -- How many pages are kept; none of a paper that did not open.
    pages smallint NOT NULL CHECK (pages >= 0),
    -- The first seven digits of each number painted, sealed with the member's own key; none when it shows none.
    numbers bytea,
    -- Why staff paint it themselves: the reader did not take it, a number still reads, or none was read where one is
    -- asked for. None once it is painted.
    waits_for text CHECK (waits_for IN ('unread', 'still_shown', 'unsure')),
    -- Who painted it; none for the service.
    staff_subject text CHECK (length(btrim(staff_subject)) > 0),
    masked_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT of_one_paper CHECK ((document_id IS NULL) <> (certificate_id IS NULL)),
    CONSTRAINT staff_leave_nothing_waiting CHECK (staff_subject IS NULL OR waits_for IS NULL)
);

CREATE INDEX paper_masking_document ON member.paper_masking (document_id, masked_at);
CREATE INDEX paper_masking_certificate ON member.paper_masking (certificate_id, masked_at);
-- The service paints a paper once.
CREATE UNIQUE INDEX paper_masking_by_the_service ON member.paper_masking (coalesce(document_id, certificate_id))
    WHERE staff_subject IS NULL;
