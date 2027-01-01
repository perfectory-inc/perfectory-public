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
INSERT INTO member.organization (organization_id, kind) VALUES ('00000000-0000-7000-8000-000000000003', 'business');
INSERT INTO member.workplace (organization_id, registration_number)
VALUES ('00000000-0000-7000-8000-000000000003', '0000000000');
INSERT INTO member.membership_version (organization_id, member_id, version, role, active, verified_through)
VALUES ('00000000-0000-7000-8000-000000000003', '00000000-0000-7000-8000-000000000001', 1, 'representative', true, 'nts');
-- One office on the broker roster: the daily standing run takes an empty roster for a load gone wrong.
WITH load AS (
  INSERT INTO member.real_estate_broker_lookup_load
    (office_snapshot_id, member_snapshot_id, office_watermark, member_watermark, changed_offices, inserted_rows, retired_rows, completes_load)
  VALUES (1, 1, '2099-01-01 00:00:00', '2099-01-01 00:00:00', 1, 1, 0, true) RETURNING id)
INSERT INTO member.real_estate_broker_office
  (sigungu_code, registration_no, registration_key, office_name, status_code, status_name, loaded_by_load_id)
SELECT '99999', '99999-2026-00001', '99999202600001', '합성 중개사무소', '1', '영업중', id FROM load;
-- That office's brokerage takes the members' requests, at this fee and by these terms, published as an approval in the
-- console publishes them. It is open while someone is in it: a broker of its own, whom no one signs in as.
INSERT INTO member.organization (organization_id, kind, sigungu_code, registration_number)
VALUES ('00000000-0000-7000-8000-000000000004', 'brokerage', '99999', '99999-2026-00001');
INSERT INTO member.member (member_id, zitadel_sub) VALUES ('00000000-0000-7000-8000-000000000006', 'broker-e2e');
INSERT INTO member.contact_version (contact_id, version, member_id)
VALUES ('00000000-0000-7000-8000-000000000007', 1, '00000000-0000-7000-8000-000000000006');
INSERT INTO member.member_version (member_id, version, kind, contact_id)
VALUES ('00000000-0000-7000-8000-000000000006', 1, 'person', '00000000-0000-7000-8000-000000000007');
INSERT INTO member.synthetic_member (member_id, kind) VALUES ('00000000-0000-7000-8000-000000000006', 'load');
INSERT INTO member.membership_version (organization_id, member_id, version, role, active, verified_through)
VALUES ('00000000-0000-7000-8000-000000000004', '00000000-0000-7000-8000-000000000006', 1, 'broker', true, 'staff');
INSERT INTO member.deal_notice (version, organization_id, recipient_id, fee_percent)
VALUES (1, '00000000-0000-7000-8000-000000000004', 'brokerage-e2e', 0.5);
INSERT INTO member.consent_terms_draft (draft_id, revision, terms_id, kind, effective_from, body, written_by)
VALUES ('00000000-0000-7000-8000-000000000005', 1, 'third-party-e2e', 'third_party', '2001-01-01',
        '{"terms_id": "third-party-e2e", "kind": "third_party", "title": "합성 제3자 제공", "effective_from": "2001-01-01",
          "major": true, "body": "합성 전문", "refusal_right": "합성 권리", "refusal_consequence": "합성 결과",
          "recipients": [{"recipient_id": "brokerage-e2e", "name": "합성 중개사무소", "purpose": "합성 목적",
                          "items": ["이름", "연락처"], "retention": "합성 기간"}]}', 'seed');
INSERT INTO member.consent_terms_decision (draft_id, revision, decision, decided_by)
VALUES ('00000000-0000-7000-8000-000000000005', 1, 'approved', 'seed');
INSERT INTO member.consent_terms (terms_id, kind, effective_from, body)
SELECT terms_id, kind, effective_from, body FROM member.consent_terms_draft WHERE written_by = 'seed';
-- All but one of the photos the member may upload in a day are asked for: the flow uploads the last.
INSERT INTO listing.photo_upload (upload_id, member_id)
SELECT gen_random_uuid(), '00000000-0000-7000-8000-000000000001' FROM generate_series(2, :photos_a_day);
COMMIT;
