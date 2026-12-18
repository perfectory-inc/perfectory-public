# ADR 0661: 출시 전 main 은 직접 push 를 받고, 검사는 push 뒤에 돈다 — 머지 큐와 필수 검사는 없다

- Status: Accepted
- Date: 2026-12-17
- Supersedes: [ADR-0155](./0155-ci-and-release-builds-reuse-content-addressed-dependency-builds.md)의 병합 판정(머지 큐) 부분,
  [ADR-0211](./0211-the-merge-queue-merges-a-batch-whose-head-is-green.md),
  [ADR-0552](./0552-the-merge-queue-merges-a-pull-request-only-when-its-own-queue-run-is-green.md),
  [ADR-0553](./0553-a-fix-for-main-or-the-deploy-goes-to-the-front-of-the-queue-without-emptying-it-and-a-run-the-queue-dropped-is-cancelled.md),
  [ADR-0585](./0585-a-ready-pull-request-enters-the-merge-queue-through-github-auto-merge-not-a-script-on-a-laptop.md)

## Context

12-16 사장 결정으로 출시 전에는 PR 을 쓰지 않는다. 작업은 `w/<작업>` 가지에 push 해 영향받는 검사가
초록인 것을 보고, rebase 해서 main 에 직접 push 한다. 그날 GitHub 의 main 규칙에서 머지 큐·PR 규칙·필수 검사를
손으로 뺐지만 `tools/github/main-ruleset.json` 과 그것을 지키는 가드는 그대로였다. 그래서 매일 밤
`dependency-advisories` 의 Repository drift 가 "`rules` differs from tools/github" 로 빨갛게 끝났다.

12-17 사장은 필수 검사를 켜지 않기로 했다(B). 대신 main push 도 그 push 가 main 을 옮긴 범위의 검사를 돌리고
(`scripts/ci/change_scope.py`, 6d21317354), 빨강은 `main_health.py` 가 범인 후보를 찾아 Slack 으로 알린다.
빨강을 낸 스레드가 그날 고친다.

## Decision

1. main 규칙(`tools/github/main-ruleset.json`)은 `deletion`, `non_fast_forward`, `required_linear_history` 셋만 둔다.
   머지 큐, PR 규칙, 필수 검사는 없다. 파일이 정본이고 GitHub 은 그것을 따른다(`configure-public-repository.sh`).
   손으로 바꾼 GitHub 규칙은 Repository drift 가 잡는다.
2. `scripts/guard/public-github-policy.sh` 는 main 규칙이 정확히 그 셋인지 본다. 워크플로 정책
   (`tools/conftest/workflow`)은 더 이상 규칙의 필수 검사 목록과 워크플로의 `required/*` 잡을 맞대지 않는다.
   `required/*` 잡은 각 워크플로의 마지막 판정으로 남는다(`main_health.py` 가 그 이름을 읽는다).
3. main push 는 그 push 가 main 을 옮긴 범위의 검사를 돌리고, 같은 main 의 뒤 push 가 앞 push 의 검사를 취소하지 않는다.
4. 출시 때 PR·머지 큐로 돌아가면 새 ADR 로 이것을 대체한다. 그때까지 임시 구조로 두지 않는다.

## Consequences

- Repository drift 가 다시 초록이 된다.
- 머지 큐 전용 도구(큐 앞에 세우는 스크립트, 큐가 버린 실행 취소, 그 설명)는 읽는 곳이 없어 지운다.
- 깨진 커밋이 main 에 먼저 들어갈 수 있다. 그 대가로 대기가 없고, 범인은 push 하나로 좁혀진다.

## 덧붙임 2026-12-18: 검사 나누기

사장 12-18 CI 속도: `w/` push 는 빠른 검사(fmt, lint, 바뀐 크레이트의 단위시험, 가드)만 돈다. 무거운 잡은
`tools/ci/change-scope.json` 의 `postsubmit` 목록 한 곳에 적고, 그 잡은 main push(와 손 실행·밤 실행)에서만 돈다.
목록에 통째로 적힌 워크플로는 `push:` 가 main 뿐이고, `change_scope.py check` 가 목록과 워크플로를 맞춘다.
그 전까지 main push 도 `w/` push 처럼 PR 로 읽혀서, 머지 큐가 없어진 뒤 게이트와 Postgres 통합 잡이 어느 push 에서도
돌지 않았다. 이것을 같이 고쳤다.

## 덧붙임 2026-12-18: AWS plan 은 작업 가지 push 에서

PR 이 없으니 aws-plan 의 plan 역할(읽기 전용)은 이 저장소의 `refs/heads/w/*` push 를 믿는다(계약
`ci.plan.branch_ref`, `infra/aws-ci-root/roles.tf`). PR·머지 큐 조건은 뺐다. 새 노출이 아니다. 작업 가지에 push 할
수 있는 사람은 main 에도 push 할 수 있고, main 의 apply 역할(plan 역할의 상위)이 몇 분 뒤 그 변경을 돌린다.
fork 는 이 저장소의 가지를 push 하지 못한다. 신뢰는 ADR-0640 에 따라 SSO apply 로만 바뀐다.

## 덧붙임 2026-12-18: 자동 되돌리기

사장 승인(12-18). main push 검사가 빨갛고 `main_health.py` 의 범인 찾기가 커밋 하나를 확실히 특정하면, `main-health.yml` 의
`revert` 잡이 그 커밋의 revert 커밋을 main 에 push 하고 Slack 알림에 되돌린 커밋과 작업 가지를 적는다(`scripts/ci/revert_culprit.py`).
확실하다는 것은 빨간 잡마다 영향 범위 안의 후보가 정확히 하나이고 나머지는 범위 밖이며, 그런 잡들이 모두 같은 커밋을 가리킬 때다.
멈춘 잡·범인 없는 잡은 판단에 넣지 않고, 후보 여럿·범위 모름·러너 오류·한도 오류·취소는 알림만 한다. revert 의 revert 는 하지 않고,
같은 커밋은 한 번만 되돌리며(main 에 "This reverts commit <sha>" 가 있으면 멈춤), 충돌이나 push 거절은 경고만 남긴다.
revert 는 워크플로 토큰으로 push 되어 push 워크플로를 시작하지 않으므로, 같은 잡이 빨간 워크플로를 main 에서 workflow_dispatch 로 다시 돌린다.
저장소에 contents: write 를 쥔 잡은 이 하나뿐이다(워크플로 정책 `main_revert_job`). 되돌려진 가지의 스레드는 고쳐서 다시 올린다.

## 덧붙임 2026-12-18: Rust 잡 둘로

Foundation CI 의 Rust 잡은 러너 둘로 나눈다(사장 12-18 CI 속도). `lint` 는 fmt·clippy 와 바이너리를 만드는 확인(OpenAPI, 정적 릴리스
툴체인), `test` 는 Rust 시험이다. 나누는 값은 `XTASK_CARGO_STEP` 하나이고 xtask 가 엄격히 읽으며, 한쪽만 도는 워크플로는 xtask 시험이
막는다. 전 크레이트를 고른 같은 변경에서 한 잡 632초가 둘 중 느린 쪽 459초가 됐다. 대가는 Rust push 마다 러너 잡 하나다. 착지 뒤 24시간의
러너 대기 p50·p90 과 모든 가지의 끝 시각을 착지 전 24시간과 한 번 비교해 어느 쪽이든 늘었으면 되돌린다.

## 덧붙임 2026-12-18: merge_group 처리 삭제

워크플로의 `merge_group` 트리거와 스크립트의 머지 큐 분기는 지웠다(b12c350317). 출시 뒤 머지 큐를 다시 켜면 이 ADR 을 대체하는 ADR 과
함께 새로 붙인다(트리거 한 줄과 범위 판정). GitHub 룰셋의 `gh-readonly-queue` 제외(`tools/github/non-main-branch-firewall.json`)는
살아 있는 룰셋의 선언이라 관리자 적용과 함께 뺀다.

## 덧붙임 2026-12-18: push 단위 범인과 빠른 판정

12-18 한 push(커밋 5개)가 main 을 깨뜨렸는데 자동 되돌리기가 돌지 않았다. main-health 는 릴리스 빌드 뒤에만 돌아 범위가 push 여럿(11커밋)이었고,
모든 커밋이 영향 범위 안이라 확실한 범인이 없었다. 그래서 둘을 고친다. main-health 는 change-scope 의 게이트 워크플로 중 main push 로 도는 것이
실패하면 바로 돈다(성공은 지켜보지 않는다. 빨강을 지우는 것은 릴리스 빌드 뒤의 실행). 후보마다 그것을 main 에 올린 push(GitHub 저장소 활동)를
붙이고, 영향 범위 안의 후보를 가진 push 가 하나이면 그 push 의 커밋 전부를 revert 커밋 하나로 되돌린다. 작업 가지는 한 번에 push 하고 main 의
push 검사는 push 마다 판정하므로 push 가 깨뜨린 단위다(커밋 이분 탐색은 하지 않는다). 새 빠른 cargo check 잡은 만들지 않았다. Foundation CI 의 main
push 가 이미 sha 마다(취소 없음) 바뀐 크레이트와 그 역의존까지 검사하고 이번 깨짐도 잡았다. 작업 가지 시간은 바뀌지 않는다.

## 덧붙임 2026-12-18 — Rust 잡 둘로 나누기를 되돌린다

6e329f2b53(Rust 잡 lint·test 둘로)을 되돌린다. 착지 때 정한 조건(러너 대기나 끝 시각이 늘면 되돌림)이 착지 뒤
5시간 만에 분명히 넘었다. 같은 길이 구간(착지 전 5시간 대 뒤 5시간, push 실행만)에서 Foundation CI 잡의 러너 대기
p50 80→333초·p90 533→1,100초, w/ 시도 끝 p50 13.0→22.3분, main SHA 끝 p50 28.5→39.4분. push 수는 약 30% 늘었을 뿐이라
대기 증가가 그보다 훨씬 크다. Rust 잡 자체는 약 9.5→7분으로 줄었지만, 무료 러너의 동시 한도 안에서는 잡 수가
늘어난 대가가 더 컸다. w/ push 하나가 쓰는 러너 잡 약 24개 중 14개가 범위 판정·required 잡이므로, 다음 지렛대는
잡 시간이 아니라 잡 수다.
