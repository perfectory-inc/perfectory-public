-- 20270101270000 added these to what is written from then on; now every claim holds to them.
ALTER TABLE member.claim VALIDATE CONSTRAINT a_certificate_stands_for_what_was_not_confirmed;
ALTER TABLE member.claim VALIDATE CONSTRAINT no_one_joins_by_a_claim_the_tax_office_did_not_answer_for;
