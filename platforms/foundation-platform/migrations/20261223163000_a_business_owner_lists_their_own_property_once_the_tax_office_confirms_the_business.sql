-- A business owner who is no broker lists their own property (owner 2026-12-20, direct deals): a business is a second
-- kind of membership, shaped like a broker office's. The business's 대표 joins it when the National Tax Service confirms
-- the business number, its opening date and the 대표's name (the identity verification's name, compared and never kept),
-- and the business is open (`verified_by` 'nts'); or staff put them in on the documents they checked (`verified_by`
-- 'staff', with who and the memo). No new state: a membership version is active or not. A listing names the business it
-- is offered by (listing.listing_version.business_id), as a broker's names its office.
--
-- A refused business claim is counted in member.brokerage_claim_failure with an office claim's: one daily limit for a
-- member's claims (config/member.contract.json x-member.claims). The erasure run deletes a leaving member's versions,
-- the memo with them.
-- Additive: no row an old check accepted is refused.

CREATE TABLE member.business (
    business_id uuid PRIMARY KEY,
    business_no text NOT NULL UNIQUE CHECK (business_no ~ '^[0-9]{10}$'),
    recorded_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE member.business_membership_version (
    business_id uuid NOT NULL REFERENCES member.business (business_id),
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    version integer NOT NULL CHECK (version >= 1),
    active boolean NOT NULL,
    verified_by text NOT NULL CHECK (verified_by IN ('nts', 'staff')),
    staff_subject text CHECK (length(btrim(staff_subject)) > 0),
    staff_evidence text CHECK (length(btrim(staff_evidence)) BETWEEN 1 AND 2000),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (business_id, member_id, version),
    CONSTRAINT a_staff_decision_names_who_and_why
        CHECK ((verified_by = 'staff') = (staff_subject IS NOT NULL AND staff_evidence IS NOT NULL))
);

CREATE VIEW member.business_membership_current AS
SELECT DISTINCT ON (business_id, member_id) *
FROM member.business_membership_version
ORDER BY business_id, member_id, version DESC;

CREATE INDEX business_membership_version_member ON member.business_membership_version (member_id);

ALTER TABLE listing.listing_version ADD COLUMN business_id uuid;

-- The view's `*` was expanded when it was made: made again, it carries the new column.
CREATE OR REPLACE VIEW listing.listing_current AS
SELECT DISTINCT ON (listing_id) *
FROM listing.listing_version
ORDER BY listing_id, version DESC;

-- The listing erasure role's closing copies the version before, its business too.
CREATE OR REPLACE FUNCTION listing.eraser_appends_only_a_closing() RETURNS trigger
LANGUAGE plpgsql SET search_path = listing, pg_temp AS $$
BEGIN
    IF session_user = 'foundation_listing_eraser' AND (NEW.status <> 'closed' OR NOT EXISTS (
        SELECT FROM listing.listing_version prior
         WHERE prior.listing_id = NEW.listing_id AND prior.version = NEW.version - 1
           AND prior.contract = NEW.contract
           AND prior.published_at IS NOT DISTINCT FROM NEW.published_at
           AND prior.owner_member_id IS NOT DISTINCT FROM NEW.owner_member_id
           AND prior.brokerage_id IS NOT DISTINCT FROM NEW.brokerage_id
           AND prior.business_id IS NOT DISTINCT FROM NEW.business_id
           AND prior.primary_pnu IS NOT DISTINCT FROM NEW.primary_pnu
           AND prior.place_id IS NOT DISTINCT FROM NEW.place_id
           AND prior.attributes = NEW.attributes)) THEN
        RAISE EXCEPTION 'the listing erasure role appends only a closing copied from the version before'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    RETURN NEW;
END;
$$;
