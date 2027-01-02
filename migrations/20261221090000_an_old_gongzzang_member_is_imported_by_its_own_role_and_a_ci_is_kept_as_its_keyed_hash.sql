-- A member's identity verification (본인인증) and the old Gongzzang members' import (config/gongzzang-member-import.contract.json).
--
-- identity_verification holds the HMAC of the CI a verification returned, under the member lookup KMS key: never the CI
-- itself. One member per person, so a second account of the same person is found by the same value.
--
-- gongzzang_import names each member the import made, by the old service's user id and nothing more: a run finds the
-- members it made before, appends what changed and a leaving for one the old service no longer holds as active. It is
-- one-off and goes with the import's code after the final run.
--
-- The import writes as its own role, foundation_member_import, which only appends (infra/aws/foundation-runtime-grants-aws.sql),
-- and a trigger holds it to the members it made. Its audit events are the new source member_import.
-- Additive: no row an old check accepted is refused.

CREATE TABLE member.identity_verification (
    member_id uuid PRIMARY KEY REFERENCES member.member (member_id),
    ci_hmac bytea NOT NULL UNIQUE CHECK (length(ci_hmac) = 32),
    verified_at timestamptz NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT now()
);

-- left_identity is what a leaving keeps of it (rejoin_check, config/privacy-retention.contract.json): the erasure run copies
-- the HMAC with the leaving's time before it deletes the verification, so a rejoining finds the same value; the period's
-- expiry deletes the row 365 days after left_at. Never the CI, a name or a contact.
CREATE TABLE member.left_identity (
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    ci_hmac bytea NOT NULL CHECK (length(ci_hmac) = 32),
    left_at timestamptz NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (member_id, ci_hmac)
);
CREATE INDEX left_identity_by_hmac ON member.left_identity (ci_hmac);

CREATE TABLE member.gongzzang_import (
    gongzzang_user_id uuid PRIMARY KEY,
    member_id uuid NOT NULL UNIQUE REFERENCES member.member (member_id),
    recorded_at timestamptz NOT NULL DEFAULT now()
);

CREATE FUNCTION member.import_writes_only_its_members() RETURNS trigger
LANGUAGE plpgsql SET search_path = member, pg_temp AS $$
BEGIN
    IF session_user = 'foundation_member_import'
       AND NOT EXISTS (SELECT FROM member.gongzzang_import WHERE member_id = NEW.member_id) THEN
        RAISE EXCEPTION 'the import role writes only the members it imported'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER import_writes_only_its_members BEFORE INSERT ON member.member_version
    FOR EACH ROW EXECUTE FUNCTION member.import_writes_only_its_members();
CREATE TRIGGER import_writes_only_its_members BEFORE INSERT ON member.contact_version
    FOR EACH ROW EXECUTE FUNCTION member.import_writes_only_its_members();
CREATE TRIGGER import_writes_only_its_members BEFORE INSERT ON member.consent
    FOR EACH ROW EXECUTE FUNCTION member.import_writes_only_its_members();
CREATE TRIGGER import_writes_only_its_members BEFORE INSERT ON member.identity_verification
    FOR EACH ROW EXECUTE FUNCTION member.import_writes_only_its_members();

INSERT INTO audit.source (source, writer_role, verifies_actor) VALUES ('member_import', 'foundation_member_import', false);

-- A widening, not a contract step: every row the old check accepted, this one accepts.
-- squawk-ignore ban-drop-constraint
ALTER TABLE audit.event DROP CONSTRAINT event_source_check,
    ADD CONSTRAINT event_source_check
        CHECK (source IN ('dawneer', 'audit', 'github', 'merge_queue', 'deploy', 'host_command', 'repo_settings',
                          'identity', 'aws', 'member', 'listing', 'erasure', 'member_import')) NOT VALID;
