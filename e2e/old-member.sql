-- Two members of the old service, whose persons it had verified. No phone or resident number is anyone's.
INSERT INTO gz_core.users (id, active, last_name, first_name, email_address, realm, last_modified_at)
VALUES ('00000000-0000-4000-8000-000000000001', true, '홍', '길동', :'login', 'GongzzangPlatform', '2099-01-01'),
       ('00000000-0000-4000-8000-000000000002', true, '홍', '길순', :'unconfirmed', 'GongzzangPlatform', '2099-01-01');
INSERT INTO gz_core.user_pass_verification (user_id, version, ci, verified_name, phone_number, verified_at)
VALUES ('00000000-0000-4000-8000-000000000001', 1, 'synthetic-ci', '홍길동', '010-0000-0000', '2099-01-01'),
       ('00000000-0000-4000-8000-000000000002', 1, 'synthetic-ci-2', '홍길순', '010-0000-0001', '2099-01-01');
