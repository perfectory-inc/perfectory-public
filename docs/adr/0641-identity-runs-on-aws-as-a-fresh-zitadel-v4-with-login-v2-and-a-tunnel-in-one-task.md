# ADR 0641: 신원은 AWS 에서 새 Zitadel v4 로 선다 — Zitadel·Login V2·터널이 한 태스크, 첫 토큰은 setup 작업만 쓴다

- Status: Accepted
- Date: 2026-12-08

## Context

- 사장 결정(2026-12-04, W127 계획 §10): 신원(Zitadel + identity-api)은 자기 ECS 서비스로 옮긴다. DB 는 당분간 플랫폼 RDS 안, 출시 때 Multi-AZ.
- 코디네이터 D1·D3: 발급자는 `https://id.perfectory.io`, cloudflared 를 곁에 둔다. 서비스 하나는 0.25 vCPU / 0.5 GB ARM 이다.
- 사장 D2(2026-12-08): AWS 에 **새 Zitadel v4** 를 세운다. 구성은 Terraform zitadel 공급자로 한다. 직원 계정 하나(사장)는 2차 인증까지 다시 등록한다. identity 직원 subject 는 마이그레이션 하나로 다시 잇는다. 옛 Zitadel DB 덤프는 암호화해 R2 에 둔다(덧붙이기만). 마스터키는 옮기지 않고, v2 에서 v4 로 판올림하는 사슬도 밟지 않는다.
- 실측(2026-12-08, 노트북 Docker, v4.21.0):
  - `init` → `setup` → `start` 를 거쳐 Login V2 까지 떴다. FirstInstance 의 두 토큰(관리 기계 사용자, Login V2 클라이언트)은 setup 이 지정 경로에 썼다.
  - 메모리는 Zitadel 80 → 91 MiB, Login V2 76 → 135 MiB 였다(로그인 화면 30회 렌더 뒤).
  - 관리 API 는 `Host` 가 발급자 이름(포트가 붙어도 됨)이거나 `x-zitadel-instance-host` 가 있을 때만 응답했다. `Host: localhost` 이면 404 였다.
- 두 이미지(`ghcr.io/zitadel/zitadel`, `zitadel-login`) v4.21.0 은 linux/arm64 를 낸다. Zitadel 이미지에는 셸이 없다.

## Decision

1. **한 태스크, 세 컨테이너.** Zitadel(`start --tlsMode external`, 평문 HTTP 8080), Login V2(3000), cloudflared 를 넣는다. TLS 는 Cloudflare 에서 끝난다. 크기는 계약 `identity.service.size`(256/512)다. 실측 합계는 약 250 MiB 다.
2. **엣지가 길을 나눈다.** infra/identity-edge 의 ingress 는 이 순서다.
   - `identity.service.login_path`(`/ui/v2/login`) → 3000
   - 나머지 공개 경로 → 8080
   - 그 밖 → 404
   두 규칙 모두 `..`·`%`·`\` 를 막는 같은 꼬리(`safe_rest`)를 쓴다. 관리·콘솔·gRPC 는 ECS Exec 포트 포워딩으로만 쓴다. 이때 `Host: id.perfectory.io:<포트>` 를 붙인다.
3. **DB 두 개는 부트스트랩 작업이 만든다.** 기존 부트스트랩 작업(`identity-bootstrap.sql`)이 `zitadel`(그 로그인이 소유)과 `identity` 를 만든다. 역할은 호스트와 같은 이름이다. RDS 마스터가 이름 붙일 수 없는 SUPERUSER·REPLICATION·BYPASSRLS 는 뺀다. identity 장부의 접근 목록·마이그레이션·권한·역할 점검은 identity migrate 작업이 호스트와 같은 순서로 돈다(open → migrate → grants → finalize). identity-platform 의 SQL 파일을 그대로 쓴다.
4. **Zitadel setup 은 일회성 작업이다.** Zitadel 이미지가 바뀔 때마다 `init` → `setup` 이 돈다(Zitadel 문서: init 은 수명에 한 번, setup 은 판마다). 첫 실행만 인스턴스를 만든다. 이때 조직, 사장 계정(첫 비밀번호는 생성값이고 첫 로그인 때 바뀐다), Terraform 기계 사용자, Login V2 클라이언트가 생긴다. 두 토큰은 태스크 볼륨에서 마지막 컨테이너가 `identity.secrets.tokens` 에 넣는다. 둘 다 있거나 둘 다 없어야 하고, 하나만 있으면 실패한다.
   - 비밀을 쓰는 역할은 이 작업의 역할 하나뿐이고, 그 비밀 하나에만 쓴다(`test_aws_identity_service.py`).
   - 서비스는 Login V2 토큰만 받는다. 관리 토큰과 첫 비밀번호는 받지 않는다.
5. **마스터키는 한 번만 쓴다.** `identity.secrets.masterkey` 는 버전 1 에 고정한다. 새 버전은 인스턴스 데이터를 읽을 수 없게 만들기 때문이다. 이 값으로 서비스가 다시 뜨는 일은 없다. AWS 밖 보관은 사장의 나중 단계(key escrow)다.
6. **릴리스 이미지가 있어야 돈다.** 도는 것(작업 정의·역할·서비스·일회성 실행)은 모두 `var.identity_image` 가 있을 때만 생긴다. 그 이미지를 만든 릴리스가 Zitadel·Login V2·cloudflared·AWS CLI 를 미러했기 때문이다(`images.mirrors`). Zitadel 두 이미지는 identity.tf 에 다이제스트로 고정하고, 버전 계약과 같은지 이미지 가드가 본다.

## Consequences

- 새 월 비용(서울, 계산값):

  | 항목 | 월 USD |
  |---|---|
  | Fargate ARM 0.25 vCPU / 0.5 GB × 730 h | 7.20 |
  | Secrets Manager 4개 | 1.60 |
  | 로그(30일 보관) | 0.5 이하 |
  | **합계** | **약 9.3** |

  DB 는 기존 인스턴스 안이라 0 이다. 일회성 작업 비용은 무시할 만하다.
- 다음 단계는 이렇다.
  1. Terraform zitadel 구성: 프로젝트, Dawneer 앱, 로그인 정책(2차 인증 필수), 기계 사용자. 공급자는 포트 포워딩과 Host 이름으로 붙는다. 적용 역할에는 `ssm:StartSession` 이 없으므로 어디서 돌지는 그 PR 에서 정한다.
  2. identity-api 컨테이너: 감사(audience)가 그 프로젝트이므로 구성 뒤에 넣는다.
  3. identity 장부 이동(덤프/복원, 전후 건수)과 직원 subject 다시 잇기.
  4. 직원 평면 서비스.
  5. `identity.serving` 으로 DNS 를 켠다.
- setup 이 인스턴스를 만들고 토큰 저장이 실패하면 다시 돌려도 토큰이 다시 생기지 않는다. 그때는 ECS Exec 으로 콘솔에 들어가 두 사용자의 토큰을 새로 만들어 넣는다(런북).
- 호스트의 Zitadel v2.65.1 은 직원 평면을 옮길 때까지 그대로 둔다. 은퇴 목록은 W127 계획 §2.4 를 따른다.

## 덧붙임 2026-12-10: 직원 평면과 identity-api 의 사설 이름 (W130c)

- 직원 평면은 제 ECS 서비스다(사장 12-04 Q1). 태스크 하나에 foundation-api(릴리스의 runtime 이미지)와 더니어(console 이미지)를 두고, 호스트의 `compose.console.yml` 처럼 둘 다 태스크의 루프백에서 듣는다. 크기 0.25 vCPU / 1 GB ARM, 사설 서브넷(공인 주소 없음). 계약 블록 `staff`, 코드 `infra/aws/staff.tf`.
- identity-api 는 플랫폼 사설 이름공간(Cloud Map)에 `staff.identity_api_name` 으로 등록된다. identity 보안 그룹이 들이는 것은 직원 평면 그룹에서 오는 api 포트 하나뿐이다. Zitadel 포트는 여전히 아무도 못 들어온다.
- 더니어의 세션 로그인 `dawneer_session` 과 `tower_sessions.session` 표는 AWS 부트스트랩이 호스트와 같은 모양으로 만든다. 더니어의 OIDC 클라이언트는 구성 결과의 최상위 키 `<이름>_client_id`·`<이름>_client_secret` 이다(ECS 의 json-key 는 최상위만 읽는다).
- 더니어는 시작할 때 발급자의 디스커버리 문서를 읽고, 없으면 멈춘다. 그래서 서비스는 `identity.serving` 이 켜진 뒤에만 돈다. 창(W130 P3) 전까지는 밖에서 닿는 길이 없다(터널 없음, 포트 없음). 콘솔 터널·지도 편집 토큰·운영자 스위치의 Dagster 길은 창에서 더한다.
- 비용(월, 계산): Fargate ARM 0.25 vCPU × 0.03725 × 730 = 6.80, 1 GB × 0.00409 × 730 = 2.99, Cloud Map 등록 하나 0.10, 비밀 하나 0.40, 로그 0.5 이하. 합계 약 10.8 USD.

## 덧붙임 2026-12-10 (2): identity-api 는 직원 태스크의 루프백으로 (W130c)

- 바로 위 덧붙임의 사설 이름(Cloud Map) 연결을 거둔다. 첫 직원 태스크들(05:41~05:58Z)은 모두 `Error: identity authorization is unavailable` 로 시작하자마자 끝났다. foundation-api 는 identity 주소를 HTTPS 이거나 루프백일 때만 받는다(`identity_token_verifier.rs` `parse_secure_endpoint_url`, fail-closed). `http://identity.<이름공간>:18082` 는 둘 다 아니었다.
- 이 가드는 그대로 둔다. 대신 identity-api 를 직원 태스크의 컨테이너(`identity`)로 옮겨 `127.0.0.1:18082` 에서 듣게 한다. 호스트에서 foundation-api 가 `http://127.0.0.1:18082` 를 부르는 것과 같은 모양이다. 베어러 토큰이 태스크 밖 망으로 나가지 않는다.
- 그래서 identity 태스크는 Zitadel·Login V2·cloudflared 세 컨테이너가 된다. Cloud Map 등록 `identity`, identity 그룹의 인그레스, 직원 그룹의 이그레스(18082)는 지운다. identity 보안 그룹으로는 아무것도 들어오지 않는다. 계약 `staff.identity_api_name` 도 지운다.
- 직원 실행 역할은 identity DB 비밀(`identity.secrets.database`)을 읽어 identity-api 의 비밀번호를 넣는다. 이 비밀에는 identity 의 다른 역할 비밀번호도 있지만, 실행 역할은 ECS 에이전트만 쓴다. identity 서비스의 실행 역할이 이미 같은 비밀을 읽고 있었다. 비밀번호가 바뀌면 직원 서비스도 다시 시작한다(triggers `database_password`).
- 비용(월, 계산): Cloud Map 등록 하나(0.10)가 빠진다. identity-api 는 직원 태스크의 1 GB 안에서 돈다. Fargate 증감은 없다.
