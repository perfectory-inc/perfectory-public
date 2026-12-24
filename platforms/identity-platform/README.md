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

## 띄우기

운영과 같은 이미지·역할·권한으로 Zitadel, 이 API, 그 옆의 서비스를 함께 띄우는 것은 저장소 루트의
[`e2e/run.sh`](../../e2e/run.sh) 하나다. 이미지를 굽는 정의는 저장소 루트의 `docker-bake.json` 이다.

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

## Zitadel 토큰과 쿠키 열쇠

설정 작업, 로그인 화면, 회원 API 는 저마다 Zitadel 토큰을 씁니다. 두 달(계약 `identity.zitadel.token_months`)마다 날마다 도는 aws-apply 가 새 토큰을 만들어 넣고 서비스를 다시 띄웁니다. 앞 토큰은 넉 달 더 살므로 손으로 할 일이 없습니다. aws-apply 가 넉 달 넘게 멈춰 있으면 토큰이 모두 끝나 설정 작업이 들어가지 못합니다.

**토큰이 샜으면 두 번 배포합니다.** 계약 `identity.zitadel.token_early` 를 1 올려 배포하면 모든 토큰이 새로 나오고, 서비스가 새 토큰으로 뜬 뒤 1 더 올려 배포하면 샌 토큰이 지워집니다. 올린 숫자는 되돌리지 않습니다.

로그인 쿠키는 `perfectory-platform/identity-login-cookie` 로 서명합니다. 이 값을 바꾸면 모두 한 번 다시 로그인합니다.

## 모두 로그아웃

계약 `identity.sign_outs` 에 한 줄을 더해 배포하면, 신원 설정 작업이 그 조직의 모든 사람을 한 번 로그아웃시킵니다. 비밀번호와 계정은 그대로이고, 모두 다시 로그인하면 됩니다.

```json
{"who": "members", "asked": "2026-12-25T09:00:00Z"}
```

- `who` 는 `staff`(직원)나 `members`(회원)입니다. 둘 다면 두 줄을 씁니다. `staff` 는 계약의 `setup_users_gone` 이 켜진 뒤에만 됩니다.
- `asked` 는 지금 시각(UTC)입니다. 하루가 지난 줄은 아무 일도 하지 않습니다.
- 이미 받은 접근 토큰이 끝날 때까지(`infra/identity-zitadel` 의 `access_token_lifetime`) 몇 분은 더 들어와 있을 수 있습니다. 직원 콘솔 앞의 Cloudflare Access 는 따로이고, Cloudflare 에서 끊습니다.
- 됐는지는 설정 작업의 로그가 말합니다: `sign-out: everyone of members is signed out`.
- **백업에서 DB 를 되살린 뒤에는 두 줄을 꼭 넣습니다.** 끝났던 로그인도 같이 되살아나기 때문입니다.

## 직원이 못 들어올 때

직원은 비밀번호만으로 로그인합니다. 2단계(인증 앱, 패스키)는 원하는 사람만 등록하고, 등록한 사람은 로그인마다 그 수단을 씁니다(`config/staff-login-policy.v1.json`). 그래서 인증 앱을 잃은 직원과 잠긴 직원에게는 돌아오는 길이 필요합니다. 비밀번호를 잊은 사람은 로그인 화면의 재설정 메일로 스스로 돌아옵니다.

**먼저 쓸 길은 커밋 한 줄입니다.** 계약 `identity.recoveries` 에 한 줄을 더해 배포하면 신원 설정 작업이 한 번만 합니다. 비밀번호와 계정은 그대로입니다.

```json
{"user": "owner", "do": "remove_second_factors", "asked": "2026-12-25T09:00:00Z"}
```

- `user` 는 `owner`(사장) 아니면 Zitadel 사용자 번호입니다. 공개 저장소이니 이름과 메일을 적지 않습니다. 번호는 아래 명령의 `ListUsers` 가 보여 줍니다.
- `do` 는 `remove_second_factors`(2단계 전부 지우기)나 `unlock`(잠금 풀기)입니다. 둘 다 필요하면 두 줄을 씁니다.
- `asked` 는 지금 시각(UTC)입니다. 하루가 지난 줄은 아무 일도 하지 않으므로 남겨 두어도 되고, 다시 필요하면 새 시각으로 한 줄을 더합니다.
- 됐는지는 설정 작업의 로그가 말합니다: `recovery: <번호> had 1 second factors and has none now`, `recovery: <번호> is not locked`.

**배포가 멈춰 있으면 손으로 합니다.** AWS 관리자로 로그인할 수 있는 사람만 할 수 있습니다. AWS 로그인은 AWS 자체 계정이라 Zitadel 이 멈춰도 됩니다. AWS CLI 와 Session Manager 플러그인, `jq` 가 있는 Git Bash 에서 차례대로 합니다.

1. 로그인하고, 신원 서비스의 Exec 을 켜고, 새 작업이 뜨면 길을 엽니다. 이 창은 열어 둡니다.

```bash
export AWS_PROFILE=<관리자 프로필> AWS_REGION=ap-northeast-2 C=perfectory-platform N=perfectory-platform-identity
aws sso login
aws ecs update-service --cluster $C --service $N --enable-execute-command --force-new-deployment --query service.status
aws ecs wait services-stable --cluster $C --services $N
TASK=$(aws ecs list-tasks --cluster $C --service-name $N --query 'taskArns[0]' --output text)
RUNTIME=$(aws ecs describe-tasks --cluster $C --tasks "$TASK" --query "tasks[0].containers[?name=='zitadel'].runtimeId" --output text)
aws ssm start-session --target "ecs:${C}_${TASK##*/}_$RUNTIME" --document-name AWS-StartPortForwardingSession --parameters portNumber=8080,localPortNumber=18090
```

2. 다른 창에서 그 사람의 번호를 찾고, 2단계를 지우거나 잠금을 풉니다. 관리 토큰은 화면에 찍지 않습니다. 이 토큰을 읽으면 Slack 에 경보가 울립니다. 정상입니다.

```bash
export AWS_PROFILE=<관리자 프로필> AWS_REGION=ap-northeast-2
TOKEN=$(aws secretsmanager get-secret-value --secret-id perfectory-platform/identity-tokens --query SecretString --output text | jq -r .admin)
call() { curl -sS --fail-with-body -H "Authorization: Bearer $TOKEN" -H 'x-zitadel-instance-host: accounts.perfectory.io' -H 'Content-Type: application/json' -d "$2" "http://localhost:18090/zitadel.user.v2.UserService/$1"; }
call ListUsers '{"queries":[{"loginNameQuery":{"loginName":"<로그인 이름>"}}]}' | jq -r '.result[] | .userId + " " + .state'
call ListAuthenticationFactors '{"userId":"<번호>"}' | jq -c '.result[]?'
call RemoveTOTP '{"userId":"<번호>"}'                        # 인증 앱
call RemoveU2F '{"userId":"<번호>","u2fId":"<바로 위의 id>"}'  # 보안 키
call UnlockUser '{"userId":"<번호>"}'                        # 잠긴 계정
```

3. 첫 창을 닫고(Ctrl+C) Exec 을 끕니다.

```bash
aws ecs update-service --cluster $C --service $N --disable-execute-command --force-new-deployment --query service.status
```

`x-zitadel-instance-host` 를 빼면 Zitadel 은 `Instance not found` 라고 답합니다. 같은 까닭으로 이 길에서 브라우저로 여는 Zitadel 콘솔은 빈 화면입니다.

2단계 수단을 둘 이상 두라는 안내는 지금 로그인 화면에도 정책에도 없습니다. Zitadel v4.23 로그인 정책은 수단의 개수를 요구하거나 권하는 설정이 없고, Login V2 는 수단이 하나도 없을 때만 등록 화면을 띄웁니다(`apps/login` 의 `choose-second-factor-to-setup`). 복구 코드는 API(`GenerateRecoveryCodes`)에만 있고 Login V2 로그인 화면에서는 쓸 수 없습니다.

## 규칙

- 모노레포 공통 규칙: 루트 [AGENTS.md](../../AGENTS.md)
