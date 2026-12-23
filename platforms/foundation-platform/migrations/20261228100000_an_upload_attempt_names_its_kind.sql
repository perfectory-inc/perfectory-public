-- A document's upload is counted before its photo is kept, as a certificate's is before its paid read, so no
-- transaction is held while the photo is stored: the one table of attempts says which of the two daily limits it is.
-- It names the photo too: one whose document was then not written is found by it and deleted by the daily erasure run.
-- One the photo's store or its reader failed is given back by a row of its own: the attempt still names its photo.
ALTER TABLE member.business_certificate_attempt
    ADD COLUMN kind text NOT NULL DEFAULT 'certificate' CHECK 
        (kind IN ('certificate', 'document', 'certificate_returned', 'document_returned')),
    ADD COLUMN object_key text CHECK (length(btrim(object_key)) > 0),
    ADD CONSTRAINT a_document_names_its_photo CHECK ((kind = 'document') = (object_key IS NOT NULL));
