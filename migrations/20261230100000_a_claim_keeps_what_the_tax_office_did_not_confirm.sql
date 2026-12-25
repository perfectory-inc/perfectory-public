-- A business claim whose number, opening date and 대표 the tax office confirms is kept though it does not confirm the
-- trade name, the address or the 법인등록번호: the member's certificate stands for those fields.
ALTER TABLE member.business_claim
    -- The fields the tax office did not confirm, by the contract's names (BusinessRequest unconfirmed).
    ADD COLUMN unconfirmed text[] NOT NULL DEFAULT '{}',
    -- Whether the certificate was not read to say one of them: staff look at the photo (outcome unconfirmed).
    ADD COLUMN certificate_unread boolean NOT NULL DEFAULT false;

-- A widening, not a contract step: every row the old check accepted, this accepts.
-- squawk-ignore ban-drop-constraint
ALTER TABLE member.business_claim_decision DROP CONSTRAINT business_claim_decision_outcome_check,
    ADD CONSTRAINT business_claim_decision_outcome_check
        CHECK (outcome IN ('joined', 'broker_office', 'represented', 'address_unchecked', 'named_in_building',
                           'delegated', 'unconfirmed'));
