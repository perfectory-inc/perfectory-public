# ADR 0644: AWS 의 Zitadel 은 VPC 안의 일회성 OpenTofu 작업이 구성한다 — 상태는 Postgres, 암호문으로

- Status: Accepted
- Date: 2026-12-09

## Context

- 사장 D2(2026-12-08): AWS 의 새 Zitadel v4 는 Terraform zitadel 공급자로 구성한다. ADR-0641 은 "어디서 돌지는 그 PR 에서 정한다"고 남겼다.
- 데이터 호스트의 구성은 `configure-zitadel.sh` 가 한다. 프로젝트, `principal_kind` 클레임 액션, 작업 주체마다 기계 사용자 하나, 직원 콘솔 OIDC 앱, 조직 로그인 정책을 만든다.
- 실측과 제약:
  - Zitadel 의 관리 API 는 엣지에 없다. identity-edge 는 공개 경로만 연다. 그래서 GitHub 러너나 노트북에서는 닿지 않는다.
  - 적용 역할에는 `ssm:StartSession` 이 없다. 버킷을 만들 권한(`s3:CreateBucket`)도 없다.
  - 작업 역할의 경계(workload boundary)는 플랫폼 상태 버킷의 S3 를 모두 막는다(`NoState`).
  - CI 스택의 키 정책은 키 사용을 서비스 경유(`kms:ViaService`)로만 내준다(ADR-0640). OpenTofu 의 `aws_kms` 키 공급자는 KMS 를 바로 부르므로 쓸 수 없다.
  - 상태에는 콘솔의 client secret 이 들어간다.
- 노트북 Docker 에서 v4.21.0 새 인스턴스에 이 구성을 적용해 보았다(2026-12-09). 9개가 생겼고, 새 디렉터리에서 다시 plan 하니 변경이 없었다. 상태 행은 `encrypted_data` 였고 평문 자원이 없었다.

## Decision

1. **구성은 `infra/identity-zitadel` 이다.** 공급자는 zitadel 3.8.8 하나이고, 잠금 파일에 linux arm64·amd64 해시가 있다. 입력은 모두 `TF_VAR_` 로 들어온다. 정책 파일들(`staff-console-applications`, `staff-login-policy`, `workload-principal-policy`, `principal-kind.js`)은 원본을 그대로 읽는다.
   - 콘솔은 https 원점의 것만 만든다. `dev_mode` 인 loopback 콘솔은 호스트 SSH 터널용이다.
   - 로그인 정책은 다섯 결정만 정책 파일에서 오고, 나머지는 v4.21.0 인스턴스 기본값(실측)이다. 자원이 부분 정책을 받지 않기 때문이다.
   - 신뢰 도메인은 넣지 않는다. 더니어가 로그인 화면을 제 원점에서 중계하는지는 직원 평면 PR 에서 정한다.
2. **플랫폼 스택이 VPC 안의 일회성 작업으로 적용한다(`identity-config.tf`).** 구성 파일, 잠금 파일, 입력이 작업 정의의 환경에 실린다. 그래서 무엇이 바뀌든 새 개정이 되고, 그 개정이 작업을 다시 돌린다. 작업은 setup 작업 뒤, identity 서비스 앞에 돈다. 서비스는 작업이 다시 돌 때마다 새로 배포된다.
   - 첫 컨테이너는 작업 자신의 Zitadel 이다(`zitadel start`, 서비스와 같은 DB·마스터키). Zitadel 프로세스는 DB 를 함께 쓴다.
   - 둘째 컨테이너(OpenTofu 1.13.11 미러)가 Zitadel 이 healthy 가 된 뒤 `init -lockfile=readonly` → `apply` → `output results` 를 한다.
   - 셋째 컨테이너(AWS CLI)가 결과를 `identity.secrets.results` 에 넣는다. 결과는 프로젝트 id(identity-api 의 audience), 콘솔 client, 제공자의 바인딩 문서다.
   - 이 비밀에 쓰는 것은 이 작업 역할 하나뿐이다.
   - 셋째 컨테이너가 끝나면 작업이 끝나고, 작업의 Zitadel 은 멈춤 신호에 0 으로 끝난다(`server shutdown gracefully`, v4.21.0 실측 2026-12-09). `pre-deploy.sh` 는 모든 컨테이너의 0 을 본다.
3. **Zitadel 에는 작업 안의 localhost 로 닿는다.** 서비스 앞에 돌아야 identity-api 가 시작할 때 결과(audience)가 있다. 서비스의 Zitadel 을 부르면 순서가 거꾸로 묶인다. 그래서 VPC 안 누구도 Zitadel 포트에 닿지 않는다(사설 이름도, 들어오는 규칙도 없다). 공급자는 평문 HTTP 로 붙고, `x-zitadel-instance-host` 에 발급자 이름을 싣는다.
4. **상태는 Postgres 다.** OpenTofu 의 `pg` 백엔드를 쓰고, 플랫폼 인스턴스의 `zitadel_config` 데이터베이스(그 로그인 전용)에 둔다.
   - 부트스트랩 작업이 이 DB 와 로그인을 만든다.
   - Zitadel 데이터와 그 구성 상태가 인스턴스 백업의 같은 시점에 함께 남는다.
   - 상태는 `identity.secrets.config` 의 passphrase 로 OpenTofu 가 암호화한다(pbkdf2 + aes_gcm, enforced). 이 비밀은 버전 1 에 고정한다. 새 passphrase 로는 옛 상태를 읽지 못하기 때문이다.

## Consequences

- 새 월 비용(서울, 계산값):

  | 항목 | 월 USD |
  |---|---|
  | Secrets Manager 2개(`identity-config`, `identity-zitadel`) | 0.80 |
  | 구성 작업(0.25 vCPU, 바뀔 때만 수 분) | 0.01 이하 |
  | 보안 그룹 1개(터널 7844 나가기), DB 하나(기존 인스턴스 안) | 0 |
  | **합계** | **약 0.8** |

- 데이터 호스트의 `configure-zitadel.sh` 는 호스트 Zitadel 이 은퇴할 때 함께 없어진다(W127 계획 §2.4).
- 다음 단계는 identity-api 다. 감사(audience)는 이 결과의 `project_id` 이고, 바인딩은 `bindings` 다.
- 구성 작업이 실패하면 apply 가 실패한다(`pre-deploy.sh`). 그러면 같은 개정이 다음 apply 에서 다시 돈다. 로그는 `/perfectory-platform/identity` 에 남는다. 계획 출력에서 비밀 값은 sensitive 로 가려진다.

## 2026-12-09 덧붙임: identity 원장은 덤프·복원으로 옮기고, 직원 한 명을 새 Zitadel 에 다시 잇는다 (W130, 사장 D2)

- **결론:** 호스트 identity DB 의 원장 표 다섯 개를 한 번 `pg_dump` 로 떠서 R2 에 둔다. AWS 의 일회성 태스크가 직원 콘솔 창에서 그것을 복원한다.
  같은 트랜잭션에서 직원 한 명의 Zitadel subject 를 새 Zitadel 의 소유자로 바꾸고, 표마다 호스트가 센 개수와 AWS 개수를 맞춰 본다.
- **실측(2026-12-09, 호스트 identity DB, 읽기만):** 마이그레이션 5개 중 3개가 적용돼 있다.
  `staff` 1, `staff_role` 1, `service_principal` 4, `service_capability_grant_record` 4, `outbox_event` 1, `staff_session` 21, `revoked_jti` 0.
- **옮기는 것:** 위의 앞 다섯 표다. `staff_session`·`revoked_jti` 는 옛 Zitadel 토큰의 것이라 남긴다(사장 D2: 소유자는 다시 가입한다).
- **호스트 쪽:** 호스트 작업 `bronze_ledger_export` 가 표 묶음 내보내기 다음에 `scripts/ops/identity-ledger-export.sh` 를 돈다.
  - 내보내는 것은 `pg_dump --data-only --format=custom` 와 표마다 센 개수다. 덤프 앞뒤로 세어 다르면 아무것도 쓰지 않고 실패한다.
  - 위치는 `control/evidence/ledger_move/<날짜>-identity-ledger.dump` 와 `.counts.json` 이다. 만들기만 한다(`If-None-Match: *`). 개수 파일이 있으면 다시 쓰지 않는다.
- **AWS 쪽:** `infra/aws/identity-ledger.tf` 의 태스크 `perfectory-platform-identity-ledger` 다.
  `identity_ledger_export`(내보내기 이름)와 `identity_ledger_sha256`(덤프의 sha256)이 둘 다 있을 때만, 그 값이 바뀔 때만 돈다. 직원 콘솔 창 전에는 둘 다 null 이다.
  - **덤프는 고정한 바이트만 복원한다.** 복원은 덤프에 든 것을 표 소유자로 실행한다. 그런데 내보내기 자리는 다른 호스트 작업도 가진 레이크하우스 쓰기 키로 쓸 수 있다.
    그래서 창의 변경이 덤프를 읽어 보고 그 sha256 을 이름 옆에 적는다. `fetch` 는 그 값과 다른 바이트를 넘기지 않는다.
    개수 파일은 고정하지 않는다. 개수가 바뀌면 복원의 비교가 실패할 뿐이다.
  1. `fetch` 는 코드 위치 이미지로 돈다. 원장 들이기의 발급자 별칭(내보내기 읽기만)으로 R2 에서 가져온다(`identity_ledger.py`).
  2. `restore` 는 Postgres 이미지에서 identity 이전자(표 소유자)로 돈다. `identity-ledger-restore.sql` 이 한 트랜잭션에서 다음을 한다.
     비어 있으면 복원하고 다시 잇고, 주체마다 첫 기록(`baseline_backfill`, 마이그레이션 20261016130000 과 같다)을 남긴다.
     어느 쪽이든 표마다 개수가 내보내기와 같고 직원이 소유자 subject 에 이어져 있어야 한다. 아니면 되돌리고 실패한다.
     같은 복원 위에서 다시 돌면 통과한다.
- **다시 잇기:** 새 subject 는 구성 결과의 `owner_subject` 다. identity-zitadel 의 `zitadel_human_users`(설정 작업이 만든 소유자 사용자 이름, EQUALS)에서 온다.
  `identity.staff.zitadel_subject` 를 바꾸고 `version` 을 올린다. 옛 subject 는 R2 의 만들기만 한 덤프에 남는다.
  내보내기의 직원이 한 명이 아니면 가져오기부터 실패한다(어느 직원을 이을지는 사람이 정한다).
- **암호화:** 덤프는 R2 저장 암호화뿐이다. 담긴 것은 직원 한 명의 이메일·이름, 주체 id, 권한·이벤트 기록이다. 비밀·토큰·세션은 없다.
  표 묶음 내보내기와 같은 자리, 같은 권한이다. 야간 identity 백업(gpg)은 쓸 수 없다. 그 암호는 호스트에만 있다.
- **새 월 비용(서울, 계산값):**

  | 항목 | 월 USD |
  |---|---|
  | IAM 역할 2개·정책, 태스크 정의(무료) | 0 |
  | 일회성 태스크(0.25 vCPU·1 GB, 한 번 몇 분) | 0.01 이하 |
  | R2 객체 2개(수 KB) | 0 |
  | **합계** | **약 0** |

- **정리:** 호스트 단계는 정리 장부에 있다. 지우는 조건은 둘이다: AWS 복원의 개수가 맞았다는 것을 확인하고, 호스트 identity 가 은퇴한다.

## 덧붙임 2026-12-10: 2차 인증은 사장이 원할 때 등록한다 (W130c, 사장 선택)

- **사장 선택(2026-12-10):** "2차 인증은 나중에 하겠다." DNS 를 옮긴 뒤에도 사장은 등록 없이 로그인할 수 있어야 한다.
- 조직 로그인 정책의 `force_mfa` 를 `false` 로 둔다(`platforms/identity-platform/config/staff-login-policy.v1.json`, 정본 한 곳).
  AWS 구성 태스크(`infra/identity-zitadel`)와 호스트 `configure-zitadel.sh` 가 같은 파일을 읽는다.
- **안내 화면은 없다.** Zitadel v4.21.0 의 로그인 앱(`apps/login/src/lib/server/mfa-helper.ts`)에서 '건너뛸 수 있는 등록 안내'
  분기(`mfaInitSkipLifetime`)는 `shouldEnforceMFA` 가 참일 때만 닿는데, 그 앞 분기가 같은 조건으로 강제 등록을 먼저 띄운다.
  upstream 주석도 이 분기를 "unreachable" 이라고 적었다. 그래서 강제하지 않는 정책에서는 안내 없이 로그인된다.
  우리 손으로 안내를 만들지 않는다. 등록은 Zitadel 계정 화면에서 한다.
- **되돌림:** 사람 직원 계정마다 2차 인증 수단이 하나 이상 생기면 `force_mfa` 를 다시 `true` 로 돌린다. 날짜 조건은 없다(정리 장부).
- 옛 호스트 Zitadel 의 사람 계정 2개는 2차 인증 수단이 0개였다(12-10 실측, 종류별 개수만 셈). 그래서 이 선택은 지금 상태를 그대로 옮긴다.

## 덧붙임 2026-12-10: 덤프로 옮기는 원장은 계약 하나, audit 체인이 두 번째 (W130c)

- `config/ledger-dumps.contract.json` 이 덤프·복원으로 옮기는 원장을 한 곳에 적는다. 원장마다 DB(compose 서비스), 스키마, 표, 남기는 표, 고정 개수, 사실(SQL 값 하나), 창(`export`)을 적는다.
  - 호스트: `scripts/ops/ledger-dump-export.sh <ledger>`. identity 전용 스크립트를 대신하며, `bronze-ledger-export.sh` 가 계약의 원장마다 부른다.
  - AWS: `orchestration/dagster/aws/ledger_dump.py fetch <ledger>`. identity 전용 가져오기를 대신하며, 12-09 의 첫 형식 내보내기도 읽는다.
- **audit 체인**(`audit-ledger`, W130 P3, W136 와 합의): `audit.event·digest·digest_witness·import_cursor` 를 옮긴다.
  - `audit.source` 는 두 원장의 마이그레이션이 같은 값을 심으므로 남긴다.
  - 사실 `event_rows_sha256` 을 덤프 앞뒤로 센다.
  - 복원(`infra/aws/audit-ledger.tf`, `audit-ledger-restore.sql`)은 migrator 로 빈 체인에만, 표의 사용자 트리거를 끈 채 넣는다. 호스트 스냅숏은 호스트 클러스터의 것이기 때문이다.
  - 넣은 뒤 개수와 해시를 비교하고, 마지막에 `audit.record_move`(W136 의 마이그레이션)로 호스트 epoch 를 닫는다.
  - 창(`export` true)과 고정(`audit_ledger_export`·`sha256`)은 P3 에서 정한다. 그 전에 W136 의 마이그레이션이 RDS 에 올라가 있어야 하고, 호스트 audit 쓰기를 멈춘 뒤 마지막 digest 와 증인을 만들어야 한다.

## 덧붙임 2026-12-10 (2): 사장 비밀번호는 KMS 봉투 암호화로 한 번 옮긴다 (W130c, 코디네이터 결정 B)

- 이유: 사장이 AWS Zitadel 에 지금 비밀번호 그대로 로그인해야 한다. 옛 Zitadel 에는 메일(SMTP)이 없어 비밀번호 재설정 메일을 보낼 수 없다.
  - 옛 호스트 Zitadel(v2.65)은 비밀번호를 bcrypt 해시로 이벤트 저장소에 둔다.
  - v4.21 의 UpdateHumanUser 가 `hashed_password` 를 받는다.
- 원칙: 자격 해시는 레이크하우스 버킷에 평문으로 잠깐이라도 두지 않는다.
- 방법(`config/owner-password-move.contract.json`):
  - 열쇠: AWS KMS RSA_4096 키(`infra/aws/owner-password.tf`). 공개 반쪽은 키를 만든 apply 뒤 SSO 로 한 번 읽어 계약에 커밋한다. 공개키는 비밀이 아니다.
  - 호스트(`scripts/ops/owner-password-export.sh`, bronze_ledger_export 가 부름):
    - staff 원장의 한 사람의 최신 bcrypt 해시를 psql 에서 openssl 로 바로 흘려, RSAES-OAEP-SHA256 으로 암호화한다.
    - 암호문만 `control/evidence/ledger_move/owner-password/` 에 create-only 로 쓴다.
  - AWS 일회성 작업: 제 Zitadel 과 `owner_password.py set` 으로 이뤄진다.
    - 고정한 sha256 과 맞는지 확인하고, 그 역할만 쓸 수 있는 kms:Decrypt 로 푼다.
    - bcrypt 모양인지 확인한 뒤 관리자 토큰으로 사장(owner_subject)의 비밀번호에 넣는다.
    - 넣은 뒤 암호문을 지운다. 지우기는 vendor 별칭 `owner_password_move` 로 하며, 그 권한은 이 접두사 하나뿐이다.
  - 값은 로그, 오류, 디스크 어디에도 남기지 않는다.
- 창: 계약의 `public_key` 가 null 인 동안 호스트는 아무것도 내보내지 않는다. `owner_password_export`·`sha256` 이 null 인 동안 AWS 는 아무것도 하지 않는다.
- 키는 AWS 로그인이 되면 삭제 예약한다(정리 원장).

## 덧붙임 2026-12-10 (3): 사장 주소도 같은 이전에서, 인증된 채로 (W130c)

- 사장 결정(2026-12-10): AWS Zitadel 사장 계정의 이메일은 사장 개인 회사 계정이다. 비밀번호 이전 one-off(`owner_password.py set`)가 같은 UpdateHumanUser 요청에서 주소를 `isVerified: true` 로 넣는다. 인증 코드는 보내지 않으므로 사장이 할 일은 없다.
- 주소는 개인정보이고 이 저장소는 공개다. 그래서 값은 Secrets Manager `perfectory-platform/identity-owner-email`(계약 `email_secret`)에만 둔다. 스택은 빈 비밀만 만들고, 코디네이터가 SSO 로 한 번 쓴다. 읽는 것은 이전 태스크의 실행 역할뿐이다. 비어 있거나 주소 하나가 아니면 아무것도 바꾸지 않는다. 오류 문장에 주소를 넣지 않는다.
- 회사 공용 관리 계정은 나중에 2FA 를 건 비상용 계정으로 둔다(정리 원장 행). 이번 전환에는 넣지 않는다.
- 비용(월, 계산): 비밀 하나 0.40 USD.

## 덧붙임 (4) 2026-12-10: 원장 복원이 직원을 `<nil>` 에 연결했다 — 바로잡기와 그 기록 (W130c)

- 무엇이 일어났나
  - identity 설정의 소유자 조회(`zitadel_human_users`, `owner` 정확 일치)는 사람을 찾지 못했다. Zitadel 첫 인스턴스는 `owner@<조직 IAM 도메인>` 으로 저장한다(`cmd/setup/03.go`).
  - 그래서 결과 비밀의 `owner_subject` 는 처음부터 JSON null 이었다.
  - ECS 는 비밀 JSON 키 값을 `fmt.Sprintf("%v")` 로 넣는다(amazon-ecs-agent `agent/asm/asm.go`). null 은 `<nil>` 이 된다.
  - 12-10 01:05Z 복원의 빈 값 거부(`''`, `'null'`)는 이를 지나쳤다. 그 결과 직원 한 명이 `<nil>` 에 연결됐다.
- 고친 것
  - 조회는 두 형태를 정확 일치로 찾는다. 합쳐 정확히 1명이 아니면 plan 이 멈춘다.
  - 설정 store 는 숫자 id 가 아닌 결과를 저장하지 않는다.
  - 복원 SQL 은 숫자 id 만 받는다.
- 바로잡기
  - `identity_ledger_correction` 고정값으로 복원 작업을 한 번 더 돌린다.
  - 이미 복원된 원장에서는 사용자가 아닌 subject 에 연결된 직원만 소유자 subject 로 다시 연결한다(version+1).
  - 같은 문장으로 outbox 에 새 이벤트 `identity.staff.subject_relinked.v1` 을 남긴다. 이전 subject 는 부류만 남기고 값은 남기지 않는다.
  - 직원 행은 현재 subject 만 갖고 이력 표가 없다. 그래서 이 이벤트가 변경의 추가 기록이다(코디네이터 조건).
  - 검사는 이 이벤트를 뺀 outbox 개수로 내보내기와 맞춘다.

## 덧붙임 (5) 2026-12-11: 이전의 끝 — 로그인 관문 뒤에만 키 삭제 (W130d)

- 코디네이터 결정(2026-12-11): 12-11 사장 로그인 근거로 진행한다. 키 삭제는 자동 관문 뒤에만 하며, 관문은 fail-closed 다.
- 관문: `owner_password.py signed-in`
  - 제 Zitadel 과 함께 도는 one-off(`infra/aws/owner-password.tf`)다. 설정 태스크와 같은 모양이다.
  - Admin API ListEvents 로 사장 subject 의 최신 `user.human.password.check.succeeded` 를 찾는다. 없으면 실패한다.
  - 사장 비밀번호가 맞았다는 Zitadel 자신의 기록이다. 이름·주소는 출력하지 않는다.
- 키: OpenTofu 는 키와 별칭을 `removed`(destroy = false)로 잊는다. plan 에서 지우면 관문과 상관없이 지워지기 때문이다.
  - 같은 단계가 관문이 0 으로 끝난 뒤에만 삭제를 예약한다(7일, 그 안에 취소 가능). 그다음 별칭을 지운다.
  - 관문이 실패하면 apply 가 실패하고, 단계는 tainted 로 남아 다음 apply 가 다시 묻는다.
- 걷어낸 것: 호스트 내보내기 스크립트, 이전 계약, `set` 경로, 복호화 권한, vendor 별칭 `owner_password_move`, 사장 주소 비밀(읽는 곳이 없다).
- 남는 것: 관문 태스크와 그 단계, `owner_password.py`. 삭제가 예약되면 정리 원장 행에 따라 지운다.
- 비용: 비밀 하나(-0.40 USD/월)와 KMS 키 하나(-1 USD/월)가 준다.
