---
status: current
owner: repository-tooling
doc_type: README
last_reviewed: 2026-11-29
---

# 공개 GitHub 저장소 정책

이 디렉터리는 `perfectory-inc/perfectory-public`의 원하는 상태 SSOT다. 파일 내용은 GitHub 저장소·
Actions 권한·보존·fork 승인·저장소 규칙 API에 직접 대응한다. 이 디렉터리를 바꾸고 검증기를 실행하지
않은 채 실제 설정을 직접 수정하지 않는다.

## 최초 공개

최초 공개는 끝났다. `tools/github/repository-identity.json`에 실제 저장소·소유자 식별자가
고정돼 있고 `tools/github/legal-identity.json`의 확인값은 `true`다. 최초 공개에만 쓰던 도구(빈 저장소
bootstrap, 이력 없는 root 계산·공개·잠금·활성화)는 할 일이 끝나 지웠다. 다시 만들어야 하면 git 이력에서
찾는다.

## 설정 적용과 확인

```bash
bash scripts/github/configure-public-repository.sh verify     # 실제 설정이 이 디렉터리와 같은지 읽기만 한다
bash scripts/github/configure-public-repository.sh protect    # main 정책을 다시 적용한다
```

`protect`는 브랜치·태그 방화벽과 고정된 GitHub Actions App의 모든 `required/*` 결과를 확인한 뒤 `main`
정책을 적용하고 다시 읽는다. `environments`와 `selected-actions` 단계는 배포 환경과 Actions 허용 목록을
적용한다. 매일 도는 저장소 설정 드리프트 검사도 `verify`를 부른다.

`integration_id: 15368`은 GitHub Actions App이며 `gh api /apps/github-actions`로 독립적으로 읽을 수
있다. 브랜치 방화벽 우회 actor는 지정된 조직 관리자(`user_id: 253390842`) 하나뿐이다. 태그 방화벽과
`main` ruleset에는 우회 actor가 없다. 자동 보안 수정은 정책상 비활성화한다. 보고서는 공개 issue가 아니라
루트 `SECURITY.md`의 비공개 advisory 채널을 사용한다.

## 공개 후 기능 작업

정본 `main` 이외 브랜치 방화벽은 지정된 조직 관리자가 조직 저장소에 일반 기능
브랜치를 만들 수 있게 한다. 정본 저장소를 복제해 `origin/main`을 권위로 삼고,
정확히 그 커밋에서 로컬 브랜치를 만든 뒤 `origin`으로 푸시하고 `main`을 대상으로
풀 리퀘스트를 연다. 개인 포크는 관리자 작업 흐름에 포함하지 않는다.

공개 저장소를 비공개 워크트리의 원격으로 추가하지 않는다. 공개 복제본에 비공개
원격을 추가하거나 가져오지 않는다. 경계 사이에서 alternates, bundle, graft,
대체 ref, cherry-pick, 공유 객체 저장소를 사용하지 않는다.

GitHub는 public 저장소의 pull-request 생성을 끌 수 없다. `CONTRIBUTING.md`에
따라 외부 코드 기여는 서면 기여·양도 계약이 생길 때까지 받지 않으며, 원치 않는
pull request가 이 정책을 바꾸지 않는다.

## main 에 넣기

출시 전에는 PR·머지 큐·필수 검사가 없다. `w/<작업>` 가지에 push 해 영향받는 검사가 초록인 것을 보고,
rebase 해서 main 에 push 한다. main push 도 그 push 가 옮긴 범위의 검사를 돌리고, 빨강은 `main-health` 가 알린다.

## 출시 날 스위치 (launch gate)

`main-launch-gate.json` 은 두 번째 main 규칙이다: PR(승인 0, squash)·필수 검사·머지 큐(ALLGREEN). 지금은
`"enforcement": "disabled"` 이고, 이 한 단어가 스위치다. 필수 검사 목록은 손으로 고르지 않는다: main-health 가
지켜보는 워크플로(`tools/ci/change-scope.json`) 중 PR 이 도는 것마다 `required/*` 끝 잡 하나이고,
`scripts/guard/public-github-policy.sh` 가 파일과 워크플로가 같은지 본다. 켜는 날:

```bash
# 1. main-launch-gate.json 의 enforcement 를 active 로 바꾼 가지를 지금 방식으로 착지
bash scripts/github/configure-public-repository.sh protect   # 2. 저장소 관리자: 넣고 다시 읽는다
```

켜지면 `ci_wait.py --land` 는 main 의 살아 있는 규칙을 읽어 PR 을 열고 머지 큐에 맡기며, `main-health` 는
되돌리지 않고 알리기만 한다(큐가 무거운 검사까지 먼저 돌리고, 규칙이 워크플로 토큰의 main push 를 거절한다).
끄려면 같은 파일을 `disabled` 로 두고 `protect`.

## Actions 허용 목록

`selected-actions.json` 이 이 저장소에서 돌 수 있는 제3자 action 이다(정확한 SHA 하나씩, `verified_allowed` 꺼짐). 살아 있는 설정은
관리자만 읽고 바꾼다. 그래서 파일에 더한 핀(새 action, Renovate 의 핀 올리기)은 관리자가 아래를 돌리기 전에는 살아 있지 않고, 그동안 그 핀을
쓰는 워크플로의 run 은 `startup_failure` 로 끝나 PR 에 검사 하나 보이지 않는다(#1812 의 `aws-plan`, 2026-12-02). 핀을 더하는 PR 은 병합 전에
관리자가 그 PR 의 파일로 이것을 돌린다. `scripts/ci/repository_drift.py` 가 매일 48시간 안의 시작 못 한 run 을 알린다.

```bash
bash scripts/github/configure-public-repository.sh selected-actions   # 넣고 읽어 본다(저장소 관리자). verify 도 읽어 본다
```

## 배포 환경

`environments.json` 이 저장소의 배포 환경이다. 환경마다 `settings` 는 API 의 요청 본문(대기 시간, 검토자, 관리자의 우회,
배포 가지 규칙의 꼴)이고 `branch_policies` 는 그 환경에 들어올 수 있는 가지다. `aws-platform-prod` 는 AWS 적용 역할을 맡는 잡의 환경이다
(`platforms/foundation-platform/config/aws-platform.contract.json` 의 `ci.environment`): `main` 의 run 만 들어오고, 검토자·대기가 없고(승인은 병합 대기열),
관리자도 우회하지 못한다. `aws-ci-iam` 은 CI 의 역할을 적용하는 IAM 파이프라인 역할을 맡는 잡의 환경이다(`ci.iam.environment`).
규칙은 같고, 다른 잡의 토큰이 그 역할을 맡지 못하도록 따로 둔다. `aws-base-prod` 와 `aws-members-prod` 는 바탕과 회원의 적용 역할을 맡는 잡의 환경이다
(`ci.deployers`).

```bash
bash scripts/github/configure-public-repository.sh environments   # 적용하고 읽어 본다(저장소 관리자). verify 도 환경을 읽어 본다
```

설정을 넣고, 없는 가지 규칙을 더하고, 적히지 않은 가지 규칙을 지운다. 그다음 읽어 온 것이 파일과 같아야 한다.

## 조직 결제 게이트

저장소 구성 도구는 조직 결제를 소유하지 않는다. CI를 켜기 전에 조직 소유자가
다음을 수행해야 한다.

1. Actions artifact storage의 포함 사용량 90%·100% 알림을 활성화한다.
2. `budget_amount: 0`, `prevent_further_usage: true`인 조직 범위
   `ProductPricing/actions` 예산을 정확히 하나 만든다.
3. 같은 0달러 강제 중지 설정의 조직 범위
   `SkuPricing/actions_cache_storage` 예산을 정확히 하나 만든다. Actions 제품
   예산은 이 SKU 예산을 대신할 수 없다.
4. artifact/log 보존 기간이 `tools/github/artifact-retention.json` 값과 같은지 확인한다.
5. artifact/Packages 저장소와 dependency-cache 저장소를 별도로 모니터링한다.

표준 `ubuntu-24.04` runner 실행은 public 저장소에서 무료지만, 더 큰 runner와
요금제 허용량을 넘는 저장소는 무료가 아니다. workflow 정책
(`scripts/guard/check-workflow-policy.sh`)은 문자 그대로 `ubuntu-24.04`·`windows-2022`가 아닌 모든
runner label을 기계적으로 거부하며, 청구 예산이 측정 과금 초과의 강제 중지 장치다.

모든 configurator 모드는 모드별 변경을 수행하기
전에 읽기 전용 조직 Budgets API로 두 예산을 확인한다. 페이지가 나뉘지 않은 완전한
응답 하나만 허용하며, 대상 누락·중복, 잘못된 scope/type/SKU, 0이 아닌 금액,
`prevent_further_usage`가 `true`가 아닌 경우, 잘못된 데이터, `has_next_page: true`를
거부한다. 예산 변경 endpoint는 절대 호출하지 않는다. 현재 청구 사용량이 작다는
사실은 미래 한도를 보장하는 대체 증거가 아니다.

Dependency-cache 저장소는 artifact/GitHub Packages 저장소 풀과 다르다.
configurator는 GitHub REST API 버전 `2026-03-10`으로 저장소 cache 크기·보존
한도만 읽고 cache-limit `PUT`은 절대 보내지 않는다. `200` 응답은
`tools/github/actions-cache-policy.json`의 `max_cache_size_gb`·`max_cache_retention_days` 이하일 때만 허용한다.
유일한 fail-closed 무결제 예외는 요금제가 정확히 같은 파일의 `required_owner_plan_when_unavailable`이고 한도
요청이 같은 파일에 적힌 정확한 HTTP 상태·메시지를 반환하는 조직이다. 이 상태에서는 유료
cache-limit 선택을 막는다. 그 밖의 상태·본문·요금제·더 큰 한도는 모두 공개
실패다.

현재 cache 사용량은 관측값일 뿐 설정된 상한이 아니다. 사용량이 작다는 결과만으로
향후 쓰기가 제한된다고 증명할 수 없다. 검증된 예산 기록과 한도·능력 확인이 모두
필요하다. 다음 문서를 참고한다.
[Budgets REST API](https://docs.github.com/en/rest/billing/budgets?apiVersion=2026-03-10),
[Actions cache REST API](https://docs.github.com/en/rest/actions/cache?apiVersion=2026-03-10)
와 [cache usage limits and eviction policy](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching#usage-limits-and-eviction-policy)를 참고한다.

최상위 pull-request 경로 필터는 금지한다(`scripts/guard/check-workflow-policy.sh`). GitHub가 workflow
전체를 건너뛸 때 필수 check를 pending으로 남길 수 있기 때문이다. push 필터는 허용한다.
`scripts/guard/public-github-policy.sh`가 이 디렉터리와 workflow job 이름,
정확한 서드파티 Action 참조를 서로 대조한다.
