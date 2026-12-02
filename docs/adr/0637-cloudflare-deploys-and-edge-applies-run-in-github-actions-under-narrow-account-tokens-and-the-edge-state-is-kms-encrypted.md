# ADR 0637: Cloudflare 배포와 엣지 적용은 GitHub Actions 에서 좁은 계정 토큰으로 돌고, 엣지 상태는 KMS 로 암호화한다

- Status: Accepted
- Date: 2026-12-02
- Amends: [ADR-0175](./0175-workers-deploy-themselves-after-the-host-deploys-main.md)(Worker 는 호스트가 배포한다 → CI 가
  배포한다), [ADR-0436](./0436-the-consoles-cloudflare-edge-is-opentofu-applied-by-the-host-with-the-existing-account-token-and-the-allowlist-is-the-identity-staff-list.md)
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

## Decision

1. **적용과 배포는 `cloudflare-apply.yml` 이 한다.**
   - aws-apply 와 같은 모양이다: main 의 release 뒤, 또는 손 실행.
   - 환경 `cloudflare-prod`(main 만, 관리자 우회 없음, `tools/github/environments.json`)에서 돈다.
   - 스택마다 동시 실행 묶음 하나다. 실패하면 플랫폼 경보 주제로 알린다.
2. **토큰은 목적마다 좁은 계정(account-owned) 토큰 하나다.** 사장이 대시보드에서 만들고 환경 비밀에 넣는다. 이름은 ADR-0247 이다.
   - `perfectory-ci-workers-deploy`
     - 계정: Workers Scripts Edit, D1 Edit, Account Settings Read
     - perfectory.io·gongzzang.app 존: Workers Routes Edit, Zone Read
   - `perfectory-ci-edge-apply`
     - 계정: Workers R2 Storage Edit, Workers Scripts Read, Account Settings Read
     - perfectory.io 존: Zone Read, DNS Edit, Zone Settings Edit, Zone WAF Edit
   - `perfectory-ci-tofu-state`: R2 토큰, 상태 버킷 하나의 Object Read & Write
   - 옛 사용자 토큰은 CI 배포가 초록이 된 뒤 사장이 폐기한다.
3. **AWS 쪽은 OIDC 역할이다.** `perfectory-ci-cloudflare`(091109217099, 환경 `cloudflare-prod` 만 믿음, 1시간)가 앞문
   적용 정책(`infra/cdn/apply-policy.json`)을 갖는다. 앞문 계정은 플랫폼 계정과 같다. IAM 사용자 `perfectory-cdn-apply`
   와 그 키는 지운다.
4. **엣지 상태는 KMS 키 `alias/perfectory-edge-state` 로 암호화한다.**
   - 재암호화는 OpenTofu 의 fallback 으로 한다.
   - 호스트 적용이 한 번 새 키로 다시 쓴다(키 사용권은 그동안만 IAM 사용자에게).
   - 그 뒤 CI 는 KMS 만 쓴다.
   - 암호구는 아무도 옮기지 않는다.
5. **앞문 예산 알림은 경보 주제 `perfectory-platform-alarms` 로 간다**(Slack, AWS Chatbot). 직원 이메일을 GitHub 에 두지 않는다.
6. **콘솔 엣지(`infra/edge`)는 더니어가 호스트를 떠날 때 함께 옮긴다.** 그때까지 호스트의 암호구로 호스트가 적용한다.
7. **by-PNU Worker 의 배포 뒤 확인**
   - CI 에서는 capabilities 와 엣지 탐침을 읽는다.
   - 서빙 모니터 부분은 vend Lambda 별칭 `by-pnu-smoke` 의 짧은 읽기 자격으로 R2 를 읽는다. 게이트 표본을 R2 로 옮긴 뒤에 켠다.
8. **잠금과 실패**
   - 남은 상태 잠금은 그 주인이 끝난 워크플로 실행의 러너일 때만 풀고, 기록한다.
   - 수렴하지 않는 모듈은 건너뛰지 않고 실패한다. 종료 137 은 메모리로 죽었을 가능성으로 이름 붙인다(W119, #1879).
9. **단계**
   - P4a: 상태 재암호화(호스트 경로).
   - P4b: 엣지 스택을 CI 로 옮긴다. 같은 PR 에서 호스트가 그 스택 적용을 멈춘다.
   - P4c: Worker 배포를 CI 로 옮긴다(wrangler-action). 같은 PR 에서 호스트 배포를 멈춘다.

## Consequences

- 호스트는 콘솔 엣지 말고는 Cloudflare 에 쓰지 않는다.
- 토큰 하나가 새도 그 목적의 권한만 잃는다.
- 오래 사는 AWS 키가 없다.
- 공개 저장소라 PR 에서 계획을 보이지 않는다. 날마다 계획(`-detailed-exitcode`)으로 표류를 알린다.
