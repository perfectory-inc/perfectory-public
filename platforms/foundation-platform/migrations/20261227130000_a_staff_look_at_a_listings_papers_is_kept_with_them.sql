-- Which of a direct listing's papers staff opened, and when: the listing service asks whether its title deed was opened
-- in the review it publishes from (the listing's real_ownership_verified). One row a paper a look, beside the look's
-- audit event; it goes with the paper it is of.

CREATE TABLE member.listing_document_look (
    document_id uuid NOT NULL,
    listing_id uuid NOT NULL,
    staff_subject text NOT NULL CHECK (length(btrim(staff_subject)) > 0),
    looked_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (document_id, listing_id, looked_at),
    FOREIGN KEY (document_id, listing_id) REFERENCES member.listing_document (document_id, listing_id) ON DELETE CASCADE
);

CREATE INDEX listing_document_look_listing ON member.listing_document_look (listing_id);
