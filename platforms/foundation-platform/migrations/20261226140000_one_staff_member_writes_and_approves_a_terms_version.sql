-- The owner (2026-12-21): there is one staff member, so whoever wrote a terms revision may approve it, the imported
-- drafts included. Approval still waits until nothing is left to confirm (【확인 필요】, 법률 검토 전 초안) and is of the
-- latest revision; who wrote and who approved each revision stays in its rows and the audit.
CREATE FUNCTION member.decision_is_of_a_ready_revision() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    latest member.consent_terms_draft;
BEGIN
    SELECT * INTO latest FROM member.consent_terms_draft_current WHERE draft_id = NEW.draft_id;
    IF latest.revision IS DISTINCT FROM NEW.revision THEN
        RAISE EXCEPTION 'draft % is decided on its latest revision', NEW.draft_id;
    END IF;
    IF NEW.decision = 'approved'
        AND (latest.body::text LIKE '%확인 필요%' OR latest.body::text LIKE '%법률 검토 전 초안%') THEN
        RAISE EXCEPTION 'draft % still has a value to confirm', NEW.draft_id;
    END IF;
    RETURN NEW;
END
$$;

DROP TRIGGER consent_terms_decision_is_two_peoples ON member.consent_terms_decision;
CREATE TRIGGER consent_terms_decision_is_of_a_ready_revision BEFORE INSERT ON member.consent_terms_decision
    FOR EACH ROW EXECUTE FUNCTION member.decision_is_of_a_ready_revision();
DROP FUNCTION member.decision_is_two_peoples();
