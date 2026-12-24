-- The same photo sent again is answered with what was read of it before, neither paid for nor counted again. What the
-- rules that read it were (the SHA-256 of their source, services/foundation-member-api certificate.rs) is kept beside
-- it: a certificate read by other rules, or before this column, is read again.
ALTER TABLE member.business_certificate
    ADD COLUMN read_rules text CHECK (read_rules ~ '^[0-9a-f]{64}$');

-- The certificate a claim's fields were filled from, none when they were written by hand or before this column.
ALTER TABLE member.business_claim
    ADD COLUMN certificate_id uuid REFERENCES member.business_certificate (certificate_id);

-- Whether the paper went to staff without being sent to the reader, the day's reading being used up: its pages are none
-- of the day's.
ALTER TABLE member.paper_masking
    ADD COLUMN held boolean NOT NULL DEFAULT false;
