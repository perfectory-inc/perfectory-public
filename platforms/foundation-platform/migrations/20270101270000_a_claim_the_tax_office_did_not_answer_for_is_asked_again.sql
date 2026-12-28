-- A claim to a business the tax office did not answer for is kept as its member wrote it and asked again. Until it answers
-- no one joins by it: only staff may take it, by its certificate, which then stands for every field.
-- When it is asked next; none once it answered or staff let its member in. One staff refused before it answered keeps it:
-- other papers may make that wait again.
ALTER TABLE member.claim ADD COLUMN ask_again_at timestamptz;
-- squawk-ignore ban-drop-constraint -- a widening: what the release before this one writes, the new one takes
ALTER TABLE member.claim DROP CONSTRAINT a_certificate_stands_for_what_was_not_confirmed,
    ADD CONSTRAINT a_certificate_stands_for_what_was_not_confirmed CHECK (state = 'refused' OR ask_again_at IS NOT NULL
        OR cardinality(unconfirmed) = 0 OR certificate_id IS NOT NULL) NOT VALID,
    ADD CONSTRAINT no_one_joins_by_a_claim_the_tax_office_did_not_answer_for
        CHECK (ask_again_at IS NULL OR (kind = 'business' AND state <> 'joined')) NOT VALID;
-- The lane is started for its address once the tax office answered: its member may put the address right until then.
CREATE OR REPLACE FUNCTION member.address_head() RETURNS text
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = member, pg_temp AS $$
    SELECT (SELECT count(*) FROM member.claim WHERE address IS NOT NULL AND ask_again_at IS NULL)
         + (SELECT count(*) FROM member.document_reading WHERE address IS NOT NULL) || ':'
        || coalesce(greatest((SELECT max(recorded_at) FROM member.claim WHERE address IS NOT NULL AND ask_again_at IS NULL),
                             (SELECT max(finished_at) FROM member.document_reading WHERE address IS NOT NULL))::text, '')
$$;
