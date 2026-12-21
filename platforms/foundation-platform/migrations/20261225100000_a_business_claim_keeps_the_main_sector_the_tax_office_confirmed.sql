-- A business claim's 주업태·주종목 as the tax office confirmed them (진위확인 b_sector·b_type, valid 01), none when the
-- member gave none or the tax office did not confirm them (the claim is then asked again without them). A main sector
-- or item of 부동산 중개 makes the claim a broker office's by itself (x-member.broker_office sector_words): the decision
-- records it as matched by sector, with no roster office.

ALTER TABLE member.business_claim
    ADD COLUMN main_sector text CHECK (length(btrim(main_sector)) BETWEEN 1 AND 100),
    ADD COLUMN main_item text CHECK (length(btrim(main_item)) BETWEEN 1 AND 100);

ALTER TABLE member.business_claim_decision
    DROP CONSTRAINT business_claim_decision_matched_by_check,
    ADD CONSTRAINT business_claim_decision_matched_by_check
        CHECK (matched_by IN ('trade_name', 'representative', 'sector')),
    DROP CONSTRAINT a_broker_office_names_its_office,
    ADD CONSTRAINT a_broker_office_says_by_what CHECK ((outcome = 'broker_office') = (matched_by IS NOT NULL)),
    ADD CONSTRAINT a_roster_match_names_its_office CHECK (
        coalesce(matched_by IN ('trade_name', 'representative'), false)
            = (office_sigungu_code IS NOT NULL AND office_registration_no IS NOT NULL));
