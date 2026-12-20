-- The old Gongzzang's brokers and business owners join their offices without verifying again (owner's decision
-- 2026-12-21): the members' import puts a member it made in the office the roster finds them at under the old
-- office's registration number and the name their old identity verification returned, or in the business whose 대표
-- they were when the tax office holds it open. Such a version says so (`verified_by` 'gongzzang-import'), and a
-- broker's names the roster row that found them. The import role writes these rows only for the members it made.

-- A widening, not a contract step: the release before this one still writes what it wrote.
-- squawk-ignore ban-drop-constraint
ALTER TABLE member.brokerage_membership_version DROP CONSTRAINT brokerage_membership_version_verified_by_check,
    ADD CONSTRAINT brokerage_membership_version_verified_by_check
        CHECK (verified_by IN ('registry', 'vworld_live', 'staff', 'gongzzang-import'));

-- A roster row is named by a version the roster proved: the roster's own, or the import's roster match.
-- squawk-ignore ban-drop-constraint
ALTER TABLE member.brokerage_membership_version
    DROP CONSTRAINT brokerage_membership_version_verified_roster_member_id_check,
    ADD CONSTRAINT brokerage_membership_version_verified_roster_member_id_check
        CHECK (verified_roster_member_id IS NULL OR verified_by IN ('registry', 'gongzzang-import'));

-- squawk-ignore ban-drop-constraint
ALTER TABLE member.business_membership_version DROP CONSTRAINT business_membership_version_verified_by_check,
    ADD CONSTRAINT business_membership_version_verified_by_check
        CHECK (verified_by IN ('nts', 'staff', 'gongzzang-import'));

CREATE TRIGGER import_writes_only_its_members BEFORE INSERT ON member.brokerage_membership_version
    FOR EACH ROW EXECUTE FUNCTION member.import_writes_only_its_members();
CREATE TRIGGER import_writes_only_its_members BEFORE INSERT ON member.business_membership_version
    FOR EACH ROW EXECUTE FUNCTION member.import_writes_only_its_members();
