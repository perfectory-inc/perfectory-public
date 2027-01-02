-- Where on a certificate's photo each field was read (config/member.contract.json CertificateEvidence): for every value
-- kept (등록번호, 상호, 개업연월일, 소재지, each 업태·종목), the value, and the box of the Textract LINE it was read from
-- (ratios of the page from its upper-left corner) with that line's confidence (0–100). Staff see the boxes on the photo;
-- the member is asked to check a field read below x-member.certificates.confidence_floor. Never the 대표, the birth
-- date or the certificate's text. A certificate read before this column keeps none.

ALTER TABLE member.business_certificate
    ADD COLUMN evidence jsonb NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(evidence) = 'array');
