# ADR 0637: Cloudflare 배포와 엣지 적용은 GitHub Actions 에서 좁은 계정 토큰으로 돌고, 엣지 상태는 KMS 로 암호화한다

- Status: Accepted
- Date: 2026-12-03
- Amends: [ADR-0175](./0175-workers-deploy-themselves-after-the-host-deploys-main.md)(Worker 는 호스트가 배포한다 → CI 가
  배포한다, P4c), [ADR-0436](./0436-the-consoles-cloudflare-edge-is-opentofu-applied-by-the-host-with-the-existing-account-token-and-the-allowlist-is-the-identity-staff-list.md)
  (엣지 설정은 호스트가 계정 토큰 하나로 적용한다 → 콘솔 엣지만 호스트에 남는다),
  [ADR-0461](./0461-korean-visitors-enter-through-a-cloudfront-front-door-in-seoul-in-a-separate-aws-account-applied-by-the-host.md)
  (서울 앞문을 호스트가 IAM 사용자 키로 적용한다 → CI 가 OIDC 역할로 적용한다, 예산 알림은 경보 주제로)
- Builds on: [ADR-0616](./0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md),
  [ADR-0625](./0625-ai-server-runs-only-collection-and-what-it-needs-by-one-host-scope-switch-and-a-class-computed-from-the-pipeline-graph.md)(호스트는 물러난다),
  [ADR-0627](./0627-the-aws-stacks-are-applied-from-main-by-github-oidc-roles-under-a-permissions-boundary-and-the-ci-identity-is-applied-only-by-sso.md)
  (AWS 스택은 main 만 들어가는 환경에서 적용한다)

## Context

2026-12-02 감사(CI·배포 #3·#5)가 짚었다. Cloudflare 쪽 배포와 적용은 아직 사무실 호스트에 있다.

- Worker 6개를 배포한다(`worker_autodeploy.py`).
- OpenTofu 스택 셋을 적용한다(`edge_settings.py`):
  - `infra/edge`: 콘솔 터널과 Access
  - `infra/shape-ledger`
  - `infra/cdn`
- 둘 다 사용자 토큰 하나로 돈다. 그 토큰은 거의 모든 것을 고칠 수 있다.

AWS 스택은 이미 GitHub Actions 에서 OIDC 로 적용한다(ADR-0627). 호스트는 물러난다(ADR-0625).

호스트에 묶인 곳은 셋이다.

1. `infra/edge` 는 허용 목록을 호스트의 identity DB 에서 SQL 로 읽는다. 터널 토큰은 호스트 비밀에 다시 쓴다.
2. 엣지 상태의 암호구는 호스트에만 있다.
3. 서울 앞문은 IAM 사용자 키로 적용한다. 그 예산 알림은 호스트 DB 의 직원 이메일로 간다.

2026-11-23 앞문 적용이 메모리로 죽으며 남긴 상태 잠금 때문에, 그 뒤 9일 동안 모든 적용이 실패하고 조용히 건너뛰었다(W119).

## Decision

1. **엣지 스택은 `.github/workflows/cloudflare-apply.yml` 이 적용한다.**
   - aws-apply 와 같은 모양이다: main 의 release 빌드 뒤, 또는 손 실행. 적용하는 커밋은 `aws-stack.py target` 이 고르는
     main 의 최신 release 다.
   - 스크립트는 `scripts/deploy/aws-stack.py` 하나다. 엣지 스택은 계약 `config/aws-platform.contract.json`
     `ci.cloudflare.stacks` 에 있다(지금 `shape-ledger`, `cdn`; lakehouse 버킷은 W119 의 #1860 뒤). `ci.stacks` 와 따로 둔다:
     풀 리퀘스트는 `ci.stacks` 를 계획 역할로 계획하는데, 그 역할은 Cloudflare 토큰도 상태 키도 없다.
   - 환경 `cloudflare-prod`(main 만, 관리자 우회 없음, `tools/github/environments.json`)에서 돈다.
   - 스택마다 작업 하나, 동시 실행 묶음 하나다. 실패하면 플랫폼 경보 주제로 알린다.
   - 날마다 같은 작업이 적용 대신 계획한다(`-detailed-exitcode`). 계획이 비어 있지 않으면 실패한다: 대시보드 수정(표류)이나
     수렴하지 못한 적용이 조용히 지나가지 않는다.
   - 공개 저장소라 PR 에서 엣지 계획을 보이지 않는다. PR 과 병합 큐는 엣지 모듈을 자격 없이 `tofu validate` 한다.
2. **토큰은 목적마다 좁은 계정(account-owned) 토큰 하나다.** 사장이 대시보드에서 만들고 환경 비밀에 넣는다. 이름은 ADR-0247 이다.
   - `perfectory-ci-workers-deploy`
     - 계정: Workers Scripts Edit, D1 Edit, Account Settings Read
     - perfectory.io 존: Workers Routes Edit, Zone Read(사장 12-03: 플랫폼은 perfectory.io. gongzzang.app 별칭은 #1940 이 뗐다)
   - `perfectory-ci-edge-apply`
     - 계정: Workers R2 Storage Edit, Workers Scripts Read, Account Settings Read
     - perfectory.io 존: Zone Read, DNS Edit, Zone Settings Edit, Zone WAF Edit
   - `perfectory-ci-tofu-state`: R2 토큰, 상태 버킷 하나의 Object Read & Write. S3 키 쌍은 토큰 id 와 값의 SHA-256 이다.
   - 환경 비밀: `PERFECTORY_CI_WORKERS_DEPLOY_TOKEN`, `PERFECTORY_CI_EDGE_APPLY_TOKEN`, `PERFECTORY_CI_TOFU_STATE_TOKEN_ID`,
     `PERFECTORY_CI_TOFU_STATE_TOKEN`, `CLOUDFLARE_ACCOUNT_ID`.
   - 공개 워크플로는 비밀을 읽지 않는다는 규칙(`tools/conftest/workflow`)의 예외는 이 파일의 이 이름들뿐이고, 그 환경에
     들어가는 작업에서만이다.
   - 옛 사용자 토큰은 CI 배포가 초록이 된 뒤 사장이 폐기한다.
3. **AWS 쪽은 OIDC 역할이다.** `perfectory-ci-cloudflare`(091109217099, 환경 `cloudflare-prod` 만 믿음, 1시간)가 앞문
   적용 정책(`infra/cdn/apply-policy.json`)을 갖는다. 앞문 계정은 플랫폼 계정과 같고, `infra/cdn` 의 AWS 공급자는 그 계정만
   받는다(`allowed_account_ids`). 키 변수는 없다: 자격은 호출자의 것이다(CI 는 역할, 노트북은 SSO). IAM 사용자
   `perfectory-cdn-apply` 와 그 키, 호스트 비밀 묶음 `aws-cdn` 은 없앤다.
4. **엣지 상태는 KMS 키 `alias/perfectory-edge-state` 로 암호화한다.**
   - 재암호화는 OpenTofu 의 fallback 으로 했다(P4a, #1885): 호스트 적용이 한 번 새 키로 다시 썼다.
   - 그 뒤 두 모듈에서 암호구와 fallback 을 뺀다. 암호구는 아무도 옮기지 않았다.
   - 백엔드의 R2 키 쌍은 작업 디렉터리의 backend 설정 파일(0600, 끝나면 지움)에 둔다. AWS_ 환경은 역할의 것이고 KMS 가
     쓴다. OpenTofu v1.13.10 의 S3 백엔드는 세션 토큰을 자기 `token` 설정에서만 받으므로 역할의 토큰이 R2 키 쌍에 섞이지
     않는다(`internal/backend/remote-state/s3/backend.go`, aws-sdk-go-base v2.0.0-beta.74 `aws_config.go`).
5. **앞문 예산 알림은 경보 주제 `perfectory-platform-alarms` 로 간다**(Slack, AWS Chatbot). 주제 ARN 은 모듈이 계약에서 만든다.
   직원 이메일을 GitHub 에 두지 않는다.
6. **콘솔 엣지(`infra/edge`)는 더니어가 호스트를 떠날 때 함께 옮긴다.** 그때까지 호스트의 암호구로 호스트가 적용한다.
7. **Worker 배포(P4c)는 `cloudflare-apply.yml` 의 `workers` 작업이다.**
   - wrangler-action 은 쓰지 않는다. 호스트가 쓰던 드라이버(`worker_autodeploy.py ci`)가 그대로 배포한다. Wrangler 는 각
     게이트웨이 잠금파일의 것이고 `corepack pnpm exec wrangler` 로 돈다. 액션 허용 목록에 더하는 것은 없다.
   - 배포할 Worker 는 운영 Worker 의 서빙 버전이 정한다. 그 메시지 `autodeploy <commit>` 이 기록이다.
     - 그 커밋과 HEAD 사이에 입력(Markdown 제외)이 바뀌었거나, 그 커밋을 모르면 배포한다.
     - HEAD 가 그 커밋의 조상이면(더 새 릴리스가 서빙 중) 배포하지 않는다.
     - 다시 시도는 다음 릴리스다. GitHub 실행이 기록이고 시도 횟수·상태 디렉터리는 없다.
   - 릴리스와 수동 실행만 배포한다. 날마다 도는 일정 실행은 Worker 를 배포하지 않는다.
   - by-PNU Worker 의 배포 뒤 확인은 capabilities 와 엣지 탐침(GET 두 번, ADR-0327)이다. 서빙 모니터는 호스트에 남는다(매시).
   - 탐침의 게이트 표본은 호스트의 서빙 모니터가 매시 R2 `control/by-pnu-gate-sample/<lane>/<UTC>-<sha12>.json` 에 쌓는다
     (이름순 최신, 덮어쓰지 않음, ADR-0626 의 control 구역). CI 는 vend Lambda 별칭 `by-pnu-smoke` 의 짧은 자격으로
     읽는다. 그 별칭은 이 접두어 읽기 전용이고 쓰기 자격은 받지 않는다.
   - 표본이 없는 레인은 pack-only 로 태어나 아직 전환되지 않은 레인만 capabilities 확인으로 넘어간다. 다른 레인은 그
     Worker 가 실패한다.
   - 같은 PR 에서 호스트의 `worker_autodeploy.py` 는 꺼진다(`main()`). 호스트 유닛, 호스트 토큰, 호스트 경로 코드는 그
     릴리스가 운영에 오른 뒤 지운다. 첫 CI 배포가 초록이 되면 사장이 호스트 토큰을 폐기한다.
8. **잠금, 메모리, 실패(W119 의 규칙을 CI 에서)**
   - 남은 상태 잠금은 세 가지가 다 맞을 때만 풀고, 기록한다: 주인이 GitHub 러너(`runner@…`)다, 이 실행이 이 워크플로의
     동시 실행 묶음을 쥐고 있다, 이 워크플로의 다른 실행이 진행 중이 아니다. 그러면 주인의 실행은 끝났다. 노트북의 SSO
     적용이 쥔 잠금은 그대로 오류다.
   - SIGKILL(종료 137)로 죽은 OpenTofu 는 메모리로 죽었을 가능성으로 이름 붙인다. 적용마다 가장 큰 프로세스의 메모리 정점을 남긴다.
   - 건너뛰지 않는다: 비밀이 없으면 이름을 대고 실패한다.
9. **단계**
   - P4a: 상태 재암호화(호스트 경로, #1885).
   - P4b: 엣지 스택을 CI 로 옮긴다. 같은 PR 에서 호스트가 그 스택 적용을 멈추고, fallback 과 임시 키 사용자를 뺀다.
   - P4c: Worker 배포를 CI 로 옮긴다(7). 같은 PR 에서 호스트 배포를 멈춘다.

## Consequences

- 호스트는 콘솔 엣지 말고는 Cloudflare 에 쓰지 않는다(P4c 뒤).
- 토큰 하나가 새도 그 목적의 권한만 잃는다.
- 오래 사는 AWS 키가 없다.
- P4b 가 병합된 뒤 CI 신원 스택(`infra/aws-ci`)은 키 정책에서 임시 사용자 문장이 빠진다. 그 스택은 SSO 만 적용한다
  (ADR-0627): 적용 전까지 aws-apply 의 CI 신원 확인이 실패한다.
- IAM 사용자 `perfectory-cdn-apply` 는 어느 스택도 관리하지 않는다. 첫 CI 적용이 초록이 된 뒤 계정 관리자(SSO)가 지운다.
  호스트의 옛 `aws-cdn.env` 는 그 키와 함께 쓸모가 없어진다.
- 토큰 권한 둘(Worker 업로드의 R2 읽기, 존 커스텀 규칙의 정확한 이름)은 검증하지 못했다. 첫 CI 실행의 403 이 빠진 묶음을
  알려 주면 사장이 그 하나를 더한다.

## 2026-12-05 덧붙임: 신원 엣지 스택 `infra/identity-edge` (W130, 코디네이터 결정 D1·A)

- 신원(Zitadel + identity-api)은 제 ECS 서비스다(사장 12-04: 공짱 회원도 로그인한다). 공개 발급자는 `https://id.perfectory.io`
  (`identity-runtime-endpoints.contract.json` 의 `public_issuer`)이고, 신원 태스크의 cloudflared 곁 컨테이너가 원격 관리 터널로 잇는다.
- 새 CI 엣지 스택이 터널, 그 경로 하나(발급자 → 태스크 안 Zitadel 8080, 마지막은 `http_status:404`), 서비스가 설 때만 DNS 이름
  (계약 `identity.serving`), 요율 제한 규칙 하나(무료 플랜: 규칙 하나·10초·주소별·경로만, `/oauth/v2/`·`/ui/login`)를 만든다.
- 터널 토큰은 이 스택이 만드는 Secrets Manager 비밀 `perfectory-platform/identity-tunnel` 에 쓰기 전용으로 넣는다. 역할
  `perfectory-ci-cloudflare` 는 그 비밀 하나만 만들고 값을 넣을 수 있고 값을 읽지 않는다(aws-ci, SSO 적용).
- 엣지 적용 토큰 `perfectory-ci-edge-apply` 에 계정 권한 "Cloudflare Tunnel: Edit" 을 더한다(사장 단계 하나; 터널 토큰 데이터 소스는
  Tunnel Write 만 받는다). 같은 권한으로 콘솔 터널도 나중에 호스트를 떠날 수 있다.
- 터널로는 계약 `identity.public_paths` 의 경로(로그인 V1·V2, OIDC·OAuth 와 그 키, 발견 문서, 로그인 자산, 외부 IdP 콜백)만 간다.
  나머지 경로(관리·admin·system API, Zitadel 콘솔)는 가장자리에서 404 다(보안 검토). 그리고 cloudflared 는 원점으로 HTTP/2 를 강제하지 못하므로(Zitadel 문서) gRPC 관리 API 와
  Zitadel Terraform 공급자는 SSM 포트 포워딩으로 간다.

## 덧붙임 2026-12-10: 엣지 적용 토큰의 실제 권한 (W130c)

위 결정 2 의 `perfectory-ci-edge-apply` 권한 목록은 낡았다. 코디네이터가 2026-12-10 16:33 KST 에 사장 대시보드에서 확인한 실물 권한을 아래에 적는다. 토큰 값은 바뀌지 않았다.
- 계정 권한
  - Workers R2 Storage Write
  - Cloudflare Tunnel Write
  - Access: Service Tokens Write
  - Workers Scripts Read
  - Account Settings Read
  - Access: Apps and Policies Write: 그 전부터 있었다.
  - Access: Organizations, Identity Providers, and Groups Write: 이날 더했다. 콘솔 엣지를 호스트에서 이 스택으로 import 하고 IdP 를 Zitadel 로 바꾸는 데 쓴다(root ADR-0436 2026-12-10 덧붙임).
- perfectory.io 존 권한
  - Zone WAF Write
  - Zone Settings Write
  - Zone Read
  - DNS Write

## 덧붙임 2026-12-16: 호스트의 콘솔 엣지 적용을 지운다 (W142b)

결정 6 의 "그때"가 왔다. 2026-12-10 에 `infra/identity-edge` 가 콘솔 엣지(조직·IdP·정책·앱·터널·경로·DNS)를 import 로 받았다(W130c, cloudflare-apply 48512170205). 그 뒤 호스트의 `infra/edge` 는 같은 객체를 다른 상태로 쥔 두 번째 적용 길이었다. 그래서 `infra/edge`, `scripts/deploy/edge_settings.py`, `foundation-edge-settings.service`, 그 런타임 비밀 묶음(`console-tunnel`·`edge-settings`), 컨테이너 크기, 이미지 핀을 지웠다. `foundation-autodeploy.sh` 는 그 유닛을 시작하지도 기다리지도 않는다. 이제 모든 엣지 스택은 `cloudflare-apply.yml` 이 적용한다. `identity-edge` 는 콘솔 터널 토큰을 이름으로 다시 읽지 않고, 자기가 가진 터널에서 읽는다. R2 상태 버킷의 `edge/terraform.tfstate` 는 읽는 곳 없는 객체로 남는다.
