-- One member with a confirmed business, as an identity verification and the tax office's 진위확인 would have made them:
-- both ask a real person. Everything after this goes through the screens. The business number is one the tax office
-- gives to nobody.
\set ON_ERROR_STOP on
BEGIN;
INSERT INTO member.member (member_id, zitadel_sub) VALUES ('00000000-0000-7000-8000-000000000001', :'subject');
INSERT INTO member.contact_version (contact_id, version, member_id)
VALUES ('00000000-0000-7000-8000-000000000002', 1, '00000000-0000-7000-8000-000000000001');
INSERT INTO member.member_version (member_id, version, kind, contact_id)
VALUES ('00000000-0000-7000-8000-000000000001', 1, 'person', '00000000-0000-7000-8000-000000000002');
INSERT INTO member.synthetic_member (member_id, kind) VALUES ('00000000-0000-7000-8000-000000000001', 'load');
INSERT INTO member.business (business_id, business_no) VALUES ('00000000-0000-7000-8000-000000000003', '0000000000');
INSERT INTO member.business_membership_version (business_id, member_id, version, active, verified_by)
VALUES ('00000000-0000-7000-8000-000000000003', '00000000-0000-7000-8000-000000000001', 1, true, 'nts');
COMMIT;
