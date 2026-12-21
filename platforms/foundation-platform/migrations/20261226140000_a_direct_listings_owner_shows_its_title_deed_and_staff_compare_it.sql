-- A direct listing's owner is checked by staff on the title deed (등기사항증명서) its lister uploads (owner 2026-12-21):
-- we never fetch a deed. The deed, and an agent's power of attorney and seal certificate, are member documents beside the
-- member's key (member.broker_document); each names the listing it was uploaded for.
--
-- - listing_document, the member service's: the listings a document was uploaded for, and the Textract job reading a
--   deed (several pages, read from the member bucket where it is kept).
-- - title_deed_reading, the member service's: what the deed says, once read: its location, each owner's keyed name hash
--   (never the name) and a corporation's registration number, with the card's boxes.
-- - title_deed_place, the lane business_claim_place's (the runtime role): the place the one resolver gave the location.
--
-- A business claim keeps the keyed hash of the 대표 name the tax office confirmed, which staff's card compares with a
-- deed's owners, and the corporation's registration number the tax office confirmed with it. An identity verification
-- keeps the keyed hash of the name the agency returned (never the name a member typed), the lister's side of the card;
-- one recorded before has none.
-- The erasure run deletes a leaving member's rows with their documents (member_activity).

CREATE TABLE member.listing_document (
    document_id uuid NOT NULL REFERENCES member.broker_document (document_id),
    listing_id uuid NOT NULL,
    textract_job text CHECK (length(textract_job) > 0),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (document_id, listing_id)
);

CREATE INDEX listing_document_listing ON member.listing_document (listing_id);

CREATE TABLE member.title_deed_reading (
    document_id uuid PRIMARY KEY REFERENCES member.broker_document (document_id),
    -- Why nothing was read (Textract refused it, its job failed or was gone), else none.
    unread_reason text CHECK (length(btrim(unread_reason)) > 0),
    address text CHECK (length(btrim(address)) BETWEEN 1 AND 300),
    owner_hashes bytea[] NOT NULL DEFAULT '{}',
    corp_nos text[] NOT NULL DEFAULT '{}' CHECK (array_to_string(corp_nos, ',') ~ '^([0-9]{13}(,[0-9]{13})*)?$'),
    evidence jsonb NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(evidence) = 'array'),
    recorded_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE member.title_deed_place (
    document_id uuid PRIMARY KEY REFERENCES member.title_deed_reading (document_id),
    pnu text CHECK (pnu ~ '^[0-9]{19}$'),
    place_id text CHECK (length(btrim(place_id)) > 0),
    place_unresolved_reason text,
    placed_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT a_place_or_why_not CHECK ((place_id IS NULL) <> (place_unresolved_reason IS NULL))
);

ALTER TABLE member.identity_verification ADD COLUMN name_hash bytea;

ALTER TABLE member.business_claim
    ADD COLUMN representative_hash bytea,
    ADD COLUMN corp_no text CHECK (corp_no ~ '^[0-9]{13}$');

-- The lane's observer sees a deed's location waiting as it sees a claim's.
CREATE OR REPLACE FUNCTION member.business_claim_head() RETURNS text
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = member, pg_temp AS $$
    SELECT (SELECT count(*) FROM member.business_claim) + (SELECT count(*) FROM member.title_deed_reading) || ':'
        || coalesce(greatest((SELECT max(recorded_at) FROM member.business_claim),
                             (SELECT max(recorded_at) FROM member.title_deed_reading))::text, '')
$$;
