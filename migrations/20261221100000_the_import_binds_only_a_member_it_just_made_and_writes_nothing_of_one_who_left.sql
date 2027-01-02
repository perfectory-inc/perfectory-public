-- Two holds on the old Gongzzang members' import (security review 2026-12-20).
--
-- A gongzzang_import row binds only a member made in the same transaction, one with no version or contact yet: a
-- member who signed up, or one made before, cannot be tied to an old user's row and so handed to the import role.
-- The import role writes nothing of a member whose newest version left: an erased member's contact, consent or CI HMAC
-- is not written again. The leaving itself is the newest version's successor, written while it had not left.
-- Additive: no row an old check accepted is refused but these.

CREATE FUNCTION member.import_binds_only_a_new_member() RETURNS trigger
LANGUAGE plpgsql SET search_path = member, pg_temp AS $$
BEGIN
    IF EXISTS (SELECT FROM member.member_version WHERE member_id = NEW.member_id)
       OR EXISTS (SELECT FROM member.contact_version WHERE member_id = NEW.member_id) THEN
        RAISE EXCEPTION 'an old user is bound only to the member the import makes for it'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER import_binds_only_a_new_member BEFORE INSERT ON member.gongzzang_import
    FOR EACH ROW EXECUTE FUNCTION member.import_binds_only_a_new_member();

CREATE OR REPLACE FUNCTION member.import_writes_only_its_members() RETURNS trigger
LANGUAGE plpgsql SET search_path = member, pg_temp AS $$
BEGIN
    IF session_user = 'foundation_member_import' THEN
        IF NOT EXISTS (SELECT FROM member.gongzzang_import WHERE member_id = NEW.member_id) THEN
            RAISE EXCEPTION 'the import role writes only the members it imported'
                USING ERRCODE = 'insufficient_privilege';
        END IF;
        IF (SELECT left_at IS NOT NULL FROM member.member_version WHERE member_id = NEW.member_id
            ORDER BY version DESC LIMIT 1) THEN
            RAISE EXCEPTION 'the import role writes nothing of a member who left'
                USING ERRCODE = 'insufficient_privilege';
        END IF;
    END IF;
    RETURN NEW;
END;
$$;
