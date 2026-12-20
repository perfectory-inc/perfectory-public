-- A business claim left to staff (represented: another member already represents the business; address_unchecked:
-- its address could not be compared and something says broker) is decided by staff once, on the documents they
-- check (EGM review item 3, 2026-12-21): approved, its member joins the business beside its representatives (the
-- membership version carries the memo); refused, they hold no place. The first representative stays either way.
CREATE TABLE member.business_claim_review (
    claim_id uuid PRIMARY KEY REFERENCES member.business_claim (claim_id),
    approved boolean NOT NULL,
    staff_subject text NOT NULL CHECK (length(btrim(staff_subject)) > 0),
    staff_evidence text NOT NULL CHECK (length(btrim(staff_evidence)) > 0),
    reviewed_at timestamptz NOT NULL DEFAULT now()
);

-- A roster name compares with every space removed (EGM review item 7): rows loaded before keep a space between the
-- parts and the roster is append-only, so the lookups compare the key without its spaces, by these.
CREATE INDEX real_estate_broker_member_current_license_nospace
    ON member.real_estate_broker_member (replace(name_key, ' ', ''), license_key) WHERE retired_by_load_id IS NULL;
CREATE INDEX real_estate_broker_member_current_registration_nospace
    ON member.real_estate_broker_member (replace(name_key, ' ', ''), registration_key) WHERE retired_by_load_id IS NULL;
