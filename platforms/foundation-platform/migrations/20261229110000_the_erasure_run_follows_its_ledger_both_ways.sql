-- The erasure ledger holds a member's return beside their leaving (config/privacy-retention.contract.json ledger), and
-- the run makes the store say what its newest record says. So the erasure role may append a return too: a version like
-- the one before it, but its left_at set where that was empty or empty where it was set.

CREATE FUNCTION member.erase_appends_only_a_leaving_or_a_return() RETURNS trigger
LANGUAGE plpgsql SET search_path = member, pg_temp AS $$
BEGIN
    IF session_user = 'foundation_member_erase' AND NOT EXISTS (
        SELECT FROM member.member_version prior
         WHERE prior.member_id = NEW.member_id AND prior.version = NEW.version - 1
           AND prior.kind = NEW.kind AND prior.contact_id IS NOT DISTINCT FROM NEW.contact_id
           AND (prior.left_at IS NULL) <> (NEW.left_at IS NULL)) THEN
        RAISE EXCEPTION 'the erasure role appends only a leaving or a return copied from the version before'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    RETURN NEW;
END;
$$;

-- squawk-ignore ban-drop-trigger -- the one below takes its place in this transaction and lets through all it let through
DROP TRIGGER erase_appends_only_a_leaving ON member.member_version;
-- squawk-ignore ban-drop-function -- only that trigger called it
DROP FUNCTION member.erase_appends_only_a_leaving();
CREATE TRIGGER erase_appends_only_a_leaving_or_a_return BEFORE INSERT ON member.member_version
    FOR EACH ROW EXECUTE FUNCTION member.erase_appends_only_a_leaving_or_a_return();
