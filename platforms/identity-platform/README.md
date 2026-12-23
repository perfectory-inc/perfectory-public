---
status: current
owner: identity-platform
doc_type: README
last_reviewed: 2026-12-23
---

# Identity Platform

직원(Staff)·서비스 신원의 인증과 policy decision API 를 담당하는 수평 플랫폼.
Staff 로그인/세션, workload(service) identity 발급·검증, 그리고 다른 영역이
소비하는 인가 정책 결정(policy decision)을 이 영역이 소유한다. B2C 회원은
여기 것이 아니다 — 플랫폼의 회원 API(`foundation-member-api`)가 가진다.

구성: `services/identity-api` (세션·정책 결정 API), `services/identity-policy-worker`
(Identity outbox 이벤트 발행 워커), `crates/{staff-identity, service-identity, authorization, ...}`,
`tools/{identity-database-migrator, identity-service-provisioner}`. Cargo workspace 멤버의 정본은
[`Cargo.toml`](./Cargo.toml)이다.

## 책임 트리

```text
identity-platform/
├── crates/staff-identity/       직원 세션·ZITADEL subject 연결
├── crates/service-identity/     workload 자격 검증·서비스 호출 인가
├── crates/authorization/        role·정책 결정
├── services/identity-api        HTTP API
├── services/identity-policy-worker  outbox 이벤트 발행 워커
└── tools/                       DB 마이그레이터·workload 주체 프로비저너
```

## Quick start

```bash
cp .env.example .env   # placeholder 값을 로컬 시크릿으로 교체
docker compose up
```

컨테이너 스모크 검증:

```bash
bash scripts/compose-smoke.sh -- start-all
```

## API

- OpenAPI 스펙: [generated/openapi/identity.v1.json](./generated/openapi/identity.v1.json)
- 모든 경로는 `/identity/v1/...` 네임스페이스를 사용한다.
- 헬스체크: `/healthz` (liveness) · `/readyz` (readiness)

## 직원 로그인 아이디

직원은 회사 메일 주소로 로그인합니다. 직원 로그인 정책이 메일 로그인을 켜 두고, 더니어와 Cloudflare Access 는 직원 조직(`urn:zitadel:iam:org:id`)만 찾게 요청합니다. 그래서 회원 쪽에 같은 주소가 있어도 섞이지 않습니다.

사장 계정은 Zitadel 설치가 `owner@<조직 도메인>` 으로 만듭니다. 사장의 회사 메일 주소는 개인정보라 저장소에 두지 않고, 비공개 자리 `perfectory-platform/identity-staff-owner`(`{"email": ...}`)에 둡니다. 신원 설정 작업이 이 주소를 읽어 사장 아이디와 인증된 메일로 한 번 바꿉니다. 자리가 비어 있으면 아무것도 바꾸지 않습니다(계약 `identity.staff_owner_reason`).

## Zitadel 판을 올리고 되돌리기

Zitadel 과 로그인 화면은 늘 같은 판으로 함께 올립니다. 버전과 digest 는 `infra/aws/identity.tf` 의 `zitadel_pins`, `tools/technology-versions.contract.json`, 계약 `images.mirrors` 세 곳에서 같이 바꿉니다.

- 올리기 전에 릴리스 노트의 "Upgrade notes" 와 `cmd/setup` 의 차이를 봅니다. 표가 바뀌면 되돌리는 길이 달라집니다.
- 표가 그대로면 되돌리기는 앞 커밋을 되돌려 다시 배포하는 것뿐입니다. v4.21.0 → v4.23.2 가 그렇습니다. 올린 뒤의 데이터로 v4.21.0 을 다시 띄워 비밀번호와 인증 앱 로그인이 되는 것을 확인했습니다(2026-12-23, 로컬).
- 데이터까지 되돌려야 하면 RDS 의 시점 복원(35일)을 씁니다. 그래서 올리기 직전 시각을 착지 기록에 적습니다.

메일 링크(초대, 비밀번호 재설정)는 요청한 브라우저에서 한 시간 안에 열어야 원래 앱으로 돌아갑니다. 그 밖에는 비밀번호를 정한 뒤 기본 주소로 갑니다. 직원은 더니어, 회원은 공짱 첫 화면입니다(`infra/identity-zitadel` 의 `default_redirect_uri`).

## 직원 비상 계정

직원의 2단계 인증은 선택입니다(`config/staff-login-policy.v1.json`, 사장 결정 12-21). 등록한 사람은 로그인마다 그 수단을 써야 하므로, 사장이 2단계 수단을 잃으면 사장 계정이 잠깁니다. 이를 막는 것이 비상 계정입니다(규모 장부 S29, 계약 `identity.break_glass`).

| 항목 | 내용 |
| :--- | :--- |
| 계정 | 직원 조직의 사람 사용자 `break-glass`. 인스턴스 소유자(`IAM_OWNER`)라 콘솔에서 누구의 인증 수단이든 되돌릴 수 있습니다. 평소에는 쓰지 않습니다 |
| 2단계 | 비밀번호(40자)와 TOTP 비밀값을 AWS 가 만들어 Secrets Manager `perfectory-platform/identity-break-glass` 에 둡니다. 설정 작업이 사용자를 만들 때 둘을 함께 넣으므로(쓰기 전용, 상태 파일에 남지 않음) 등록하는 손 단계가 없습니다 |
| 경보 | Zitadel 콘솔은 ECS Exec 포트 포워딩으로만 열리므로, 쓰려면 AWS 접근이 먼저 필요합니다. 사람(루트·IAM 사용자·Identity Center 역할)이 이 비밀을 읽으면 그 자체가 사용이고, 곧바로 Slack 에 급한 경보가 갑니다(`infra/aws/identity-break-glass.tf`). 설정 작업이 시작할 때 읽는 것은 역할의 읽기라 경보를 내지 않습니다 |
| 교체 | 계약의 `identity.break_glass.generation` 을 1 올리면 새 비밀번호·TOTP 와 새 사용자가 만들어집니다 |

쓸 때의 순서(사장 손 단계는 이것뿐이고, 평소에는 없습니다):

1. AWS 에 로그인(IAM Identity Center)해 Secrets Manager 의 `perfectory-platform/identity-break-glass` 값을 봅니다. 이때 Slack 경보가 갑니다.
2. 휴대폰 인증 앱에서 「키 직접 입력」으로 `totp_secret` 을 더합니다.
3. 직원이 Zitadel 을 관리하는 길(ECS Exec 포트 포워딩)로 Zitadel 콘솔을 열고, `break-glass` 와 `password`, 인증 앱의 6자리로 로그인합니다.
4. 사용자 → 잠긴 계정 → 인증 수단에서 잃어버린 OTP·패스키를 지웁니다. 그 사람은 다음 로그인 때 새 2단계를 등록합니다.
5. 끝나면 `identity.break_glass.generation` 을 1 올려 커밋합니다(읽힌 비밀번호와 TOTP 를 버림).

2단계 수단을 둘 이상 두라는 안내는 지금 로그인 화면에도 정책에도 없습니다. Zitadel v4.23 로그인 정책은 수단의 개수를 요구하거나 권하는 설정이 없고, Login V2 는 수단이 하나도 없을 때만 등록 화면을 띄웁니다(`apps/login` 의 `choose-second-factor-to-setup`). 복구 코드는 API(`GenerateRecoveryCodes`)에만 있고 Login V2 로그인 화면에서는 쓸 수 없습니다.

## 규칙

- 모노레포 공통 규칙: 루트 [AGENTS.md](../../AGENTS.md)
