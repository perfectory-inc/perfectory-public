---
status: current
owner: identity-platform
doc_type: README
last_reviewed: 2026-12-21
---

# Identity Platform

직원(Staff)·서비스 신원의 인증과 policy decision API 를 담당하는 수평 플랫폼.
Staff 로그인/세션, workload(service) identity 발급·검증, 그리고 다른 영역이
소비하는 인가 정책 결정(policy decision)을 이 영역이 소유한다. 제품(예:
Gongzzang)의 B2C 사용자 인증은 여기 소관이 아니다 — 각 제품이 소유한다.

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

## 직원 비상 계정

직원의 2단계 인증은 선택입니다(`config/staff-login-policy.v1.json`, 사장 결정 12-21). 등록한 사람은 로그인마다 그 수단을 써야 하므로, 사장이 2단계 수단이나 패스키를 모두 잃으면 사장 계정이 잠깁니다. 이를 막는 것이 비상 계정입니다(규모 장부 S29, 계약 `identity.break_glass`).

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
4. 사용자 → 잠긴 계정 → 인증 수단에서 잃어버린 OTP·패스키를 지웁니다. OTP 를 잃은 사람은 다음 로그인 때 새 2단계를 등록합니다. 패스키를 잃은 사람에게는 아래 「직원 패스키」의 등록 링크를 보냅니다.
5. 끝나면 `identity.break_glass.generation` 을 1 올려 커밋합니다(읽힌 비밀번호와 TOTP 를 버림).

2단계 수단을 둘 이상 두라는 안내는 지금 로그인 화면에도 정책에도 없습니다. Zitadel v4.21 로그인 정책은 수단의 개수를 요구하거나 권하는 설정이 없고, Login V2 는 수단이 하나도 없을 때만 등록 화면을 띄웁니다(`apps/login` 의 `choose-second-factor-to-setup`). 복구 코드는 API(`GenerateRecoveryCodes`)에만 있고 Login V2 로그인 화면에서는 쓸 수 없습니다.

## 직원 패스키

직원은 비밀번호 대신 패스키(기기의 지문·얼굴·PIN)로 로그인합니다. 사장, 기존 직원, 새 직원이 모두 같은 길을 씁니다. 스위치는 계약 `identity.staff_passkeys.run` 하나이고, 지금은 꺼져 있습니다(`null`).

스위치에 시각(예: `2027-01-05T10:00Z`)을 넣어 커밋하면 배포가 한 번 실행합니다(`infra/aws/staff-passkeys.tf`). 비상 계정을 뺀 직원마다 상태를 보고 다음 하나를 합니다. 로그에는 사람 수만 남습니다.

| 상태 | 하는 일 |
| :--- | :--- |
| 패스키가 2개보다 적음 | 모자라는 수만큼 등록 링크를 메일로 보냅니다. 링크 하나로 기기 하나를 등록하고, 1시간 동안 쓸 수 있습니다 |
| 패스키 2개로 각각 따로 로그인했고 비밀번호가 있음 | 비밀번호를 아무도 모르는 무작위 값으로 바꿉니다 |
| 패스키는 2개인데 아직 각각 로그인하지 않음 | 그대로 둡니다. 다음 실행 때 다시 봅니다. 등록 직후의 자동 로그인은 세지 않습니다 |

스위치를 켜 둔 동안에는 직원 로그인 화면에 「비밀번호 재설정」이 없습니다. 패스키 로그인은 12시간마다 다시 합니다.

- **새 직원**: 관리자가 Zitadel 콘솔에서 인증된 메일 주소로 사용자를 만듭니다. 비밀번호를 넣거나 초대 메일을 보내지 않습니다. 그다음 `run` 을 새 시각으로 바꿔 커밋하면 등록 링크 두 개가 갑니다. 콘솔의 「패스키 링크 보내기」는 옛 로그인 화면으로 연결되므로 쓰지 않습니다.
- **기기 하나를 잃음**: 남은 기기로 로그인할 수 있습니다. 관리자가 잃은 패스키를 지우고 `run` 을 바꾸면 링크가 하나 갑니다.
- **기기 둘을 모두 잃음**: 위 비상 계정 순서로 패스키를 지우고 `run` 을 바꿉니다. 링크가 두 개 갑니다.

로그인 화면에는 주소별 요청 제한(10초에 30번, 계약 `identity.rate_limit`)이 걸립니다. 비밀번호를 여러 번 틀려도 계정을 잠그지는 않습니다. 이 제한이 「개인정보의 안전성 확보조치 기준」 제5조 6항의 "필요한 조치"로 충분하다는 것은 우리 해석이며, 법률 확인을 받지 않았습니다. 비상 계정도 공개 로그인 화면에서는 같은 제한을 받습니다. 포트 포워딩으로 여는 콘솔 로그인에는 이 제한이 없고, AWS 로그인이 먼저 필요합니다.

## 규칙

- 모노레포 공통 규칙: 루트 [AGENTS.md](../../AGENTS.md)
