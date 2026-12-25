-- Everything an identity verification (본인인증) gave of a member is kept, sealed with the member's own key: a row for
-- each time they verified, the old Gongzzang's one too. The name and the phone it gave become the member's contact
-- (member.contact_version), the one place of a member's name: a claim compares the name written on it with that one,
-- for a member who has a row here. The rows go with the verification they are of, when the member is erased.
CREATE TABLE member.identity_record (
    record_id   uuid PRIMARY KEY,
    member_id   uuid NOT NULL REFERENCES member.identity_verification (member_id) ON DELETE CASCADE,
    agency      text NOT NULL CHECK (agency <> ''),
    given       bytea NOT NULL CHECK (length(given) > 0),
    recorded_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX identity_record_member ON member.identity_record (member_id);
CREATE TRIGGER import_writes_only_its_members BEFORE INSERT ON member.identity_record
    FOR EACH ROW EXECUTE FUNCTION member.import_writes_only_its_members();

-- The old Gongzzang's import follows its copy only while a contact is as it wrote it: once the member verified or
-- changed it here, it is theirs. No contact was changed here before this column.
ALTER TABLE member.contact_version ADD COLUMN by_import boolean NOT NULL DEFAULT false;
UPDATE member.contact_version c SET by_import = true
  FROM member.gongzzang_import g WHERE g.member_id = c.member_id AND NOT g.merged;
ALTER TABLE member.contact_version ALTER COLUMN by_import SET DEFAULT (session_user = 'foundation_member_import');
CREATE OR REPLACE VIEW member.contact_current AS
SELECT DISTINCT ON (contact_id) *
FROM member.contact_version
ORDER BY contact_id, version DESC;
