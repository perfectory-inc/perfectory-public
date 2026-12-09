# ADR 0648: 작업자의 운영 점검은 AWS 의 점검 작업으로 돈다 — 비공개 perfectory-ops 의 main 이 OIDC 로 띄우고 결과는 비공개 실행 기록에 남으며, 읽는 쪽은 모두 운영 읽기 묶음 하나를 쓴다

- Status: Accepted
- Date: 2026-12-10

## Context

노트북의 AWS SSO 세션이 끝나면 작업자의 운영 점검이 몇 시간씩 멈췄다. W121g 의 T17 표 비교, W136 의 실행 증명, W137b 3b 의 카탈로그 읽기가 그랬다.
작업자가 SSO 로 하던 읽기는 다섯 갈래다(2026-12-09 재고):

| 점검 | 지금 하는 법 |
|---|---|
| T17 표 비교 | `probe.sh operator lake-compare`. 수용 작업을 띄우는데, 이 작업은 조정자의 실행 역할과 쓰기 가능한 창고 자격으로 돈다 |
| Dagster 실행 이력 | SSM 포트 포워드 뒤 GraphQL |
| CloudWatch 로그와 Logs Insights | 작업자의 손 도구 |
| ECS·작업 정의·Cost Explorer 읽기 | 작업자의 손 도구 |
| Lakekeeper 스냅숏 속성 | 수용 작업 |

R2 Bronze 표본은 로그인이 아니라 `.env.local` 의 만료 없는 R2 읽기 열쇠로 읽는다.

이 길을 정할 때 걸리는 사실은 다음과 같다.

- 공개 저장소(perfectory-public)의 실행 기록과 아티팩트는 공개다. 행 수준 결과(지명·PNU·행 값)는 그곳에 실을 수 없다.
- 비공개 저장소 perfectory-ops 는 GitHub Free 조직에 있다. GitHub 문서에 따르면 Free 의 비공개 저장소는 환경(브랜치 규칙·환경 비밀)을 둘 수 없다. 저장소 규칙과 브랜치 보호 API 도 "Upgrade to GitHub Pro" 로 거부된다(403, 2026-12-10 실측). 그래서 환경 주체(`environment:<이름>`)를 쓰면 어느 브랜치의 실행이든 그 토큰을 받는다.
- perfectory-ops 의 OIDC 주체는 공개 저장소처럼 불변 주체다(`use_immutable_subject`, 실측): `repo:perfectory-inc@306911903/perfectory-ops@1421644466`.
- Free 조직의 비공개 Actions 시간은 한 달에 2,000분이다. 조직 예산은 0 이고 넘으면 실행을 멈춘다(`tools/github/billing-budget-policy.json`). perfectory-ops 는 11월에 28분, 12월 1~9일에 8분을 썼다.
- 천장(`perfectory-ci-ceiling`)은 CI 역할을 넘기는 `iam:PassRole` 만 막는다. 일하는 역할을 넘기는 것은 역할 정책이 정한다. 천장은 크기의 88%를 쓰고 있다.
- 조정자의 결정(2026-12-09·10): 길은 workflow_dispatch(main)·OIDC 역할·명시적인 읽기 전용 작업 권한·Lakekeeper 읽기 주체·감사 기록으로 한다. 결과는 비공개 perfectory-ops 의 실행 요약과 아티팩트에 둔다(노트북에 데이터 열쇠를 두지 않는다). 워크플로는 작업을 기다리지 않는다. 0층은 PR 하나로 한다. probe.sh 의 읽기 단계는 이 묶음 안에서 은퇴한다.
- 통합 콘솔 더니어도 나중에 AWS 정보(작업 상태·로그·비용)를 자기 서버 역할로 직접 읽는다. 더니어는 이 워크플로를 거치지 않는다(조정자 2026-12-10).

## Decision

1. **한 길.** 작업자의 읽기 점검은 다음 순서로만 돈다. 노트북의 SSO 세션과 데이터 열쇠는 어디에도 쓰지 않는다.
   1. 작업자가 `gh` 로 perfectory-ops 의 `workflow_dispatch` 를 main 에서 부른다.
   2. 그 잡이 OIDC 로 역할 `perfectory-ci-check` 를 맡는다.
   3. 그 역할이 ECS 일회성 작업 `perfectory-platform-check` 를 띄운다. 작업은 릴리스의 코드 위치 이미지로 돌므로, 실행되는 코드는 언제나 공개 저장소에 병합된 코드다.
   4. 작업이 결과를 자기 로그 그룹에 쓴다.
   5. 다음 실행이 그 로그를 읽어 비공개 실행 요약과 아티팩트(짧은 보존)로 낸다.
   6. 작업자는 그것을 `gh` 로 읽는다.
2. **워크플로는 기다리지 않는다.** 띄우는 실행은 작업을 띄우고 작업 id 를 요약에 적은 뒤 끝난다. 결과는 그 id 를 받은 `collect` 실행이 줍는다. 아직 돌고 있으면 그렇다고 적고 끝난다. 점검 하나는 실행 둘이고, 잡마다 분 단위로 올림하므로 청구 2분이다. 무료 한도 2,000분에서 지금 쓰는 약 30분을 빼면 한 달에 약 980번 점검할 수 있다. 넘으면 예산 0 정책이 실행을 멈춘다. 돈은 나가지 않는다.
3. **신뢰는 main 의 ref 주체다.** 역할은 `repo:perfectory-inc@306911903/perfectory-ops@1421644466:ref:refs/heads/main` 하나만 믿는다(계약 `ci.check`, `infra/aws-ci-root/check.tf`). GitHub 토큰은 이 주체를 main 의 실행에만 준다. 승인된 설계의 "환경" 은 Free 의 비공개 저장소에서 브랜치를 묶지 못한다(Context). 그래서 ref 주체가 그 일을 대신한다.
4. **역할이 할 수 있는 최대치는 0층이 정한다.** perfectory-ops 의 main 에는 PR 관문이 없다. 그래서 0층의 거부 정책 `check_guard` 가 역할에 붙어 아래 일 말고는 모두 거부한다. 1층(`infra/aws-ci`)은 같은 것을 허용할 뿐이다.
   - 점검 작업 정의 가족만 띄운다. 플랫폼 클러스터에서만 띄운다.
   - 점검 작업의 두 역할(작업 역할·실행 역할)만 `ecs-tasks` 에 넘긴다. 작업 역할을 덮어쓰는 것도 PassRole 이므로 다른 역할로는 돌 수 없다.
   - 태그는 RunTask 때만 단다.
   - 로그는 점검 로그 그룹만 읽는다.
   - 띄울 서브넷과 보안 그룹을 찾는다.

   이 가드는 천장에 넣지 않는다. 천장은 일하는 역할의 PassRole 을 막지 않으므로 천장에 빠진 PassRole 은 없다. 이 역할만의 한도는 ai_node_guard 처럼 0층이 붙이는 정책으로 둔다. IAM 파이프라인 역할은 이 정책을 떼지 못한다(NeverDetachTheFixedLayersPolicies).
5. **점검이 읽는 범위의 끝은 점검 작업 역할이다.** 작업의 명령은 실행 때 덮어쓸 수 있고 IAM 에는 그것을 거는 조건이 없다. 그래서 읽기 전용은 점검 작업 역할이 지킨다. 그 역할은 아래 6의 읽기 묶음과 자기 Lakekeeper 주체의 비밀 하나만 가진다. ReadOnlyAccess 는 붙이지 않는다(상태 버킷·다른 비밀을 읽지 않는다).
6. **운영 읽기 묶음은 하나다.** 읽기 전용 독자가 무엇을 읽나를 한 번만 정의한다. 읽는 쪽(점검 작업, 뒤의 더니어 서버)은 같은 것을 붙인다. 복사하는 것은 없다.
   - AWS: 고객 관리형 정책 `perfectory-platform-reader` (`infra/aws`) 하나. 명시 허용만 둔다:
     - 플랫폼 로그 그룹의 로그 읽기(이벤트·Logs Insights)
     - ECS·CloudWatch 경보와 지표의 제어면 읽기
     - Cost Explorer 읽기
     - vend 별칭 `reader`(R2 의 읽기 전용 자격) 호출
   - Lakekeeper: 역할 `reader` 하나. 창고의 읽기 권한(describe·select)만 가진다.
   - 신원은 읽는 쪽마다 따로 둔다. 각 쪽은 자기 AWS 역할에 같은 정책을 붙이고, 자기 Lakekeeper 주체(Cognito 앱 클라이언트)를 같은 Lakekeeper 역할에 배정한다. 점검은 작업 역할 `perfectory-platform-check` 와 주체 `checker` 를 쓴다. 더니어는 자기 서버 역할과 주체를 쓴다. 읽는 쪽마다 따로 두는 것은 자기 주체의 비밀을 읽는 문장 하나뿐이다.
7. **점검 목록은 계약이다.** 각 점검은 이름·인자 꼴·출력 꼴을 계약에 적는다. 새 점검은 공개 저장소의 PR 로만 더한다. 첫 묶음은 다음과 같다.
   - `lake-compare`, `lake-diff-rows`(T17)
   - `lake-snapshot`
   - `dagster-runs`(GraphQL query 연산만)
   - `logs-query`
   - `aws-describe`

   비밀 값은 내지 않는다.
8. **감사.** 다음 셋이 점검 하나를 처음부터 끝까지 잇는다.
   - perfectory-ops 의 실행 기록: 누가, 어떤 입력으로, 어느 커밋에서 불렀나
   - CloudTrail: 역할 맡기의 주체와 세션 이름 `prod-check-<run id>`, RunTask 의 startedBy
   - 점검의 로그
9. **은퇴.** 점검이 실측으로 통과하면 `probe.sh` 와 수용 작업의 읽기 단계(`lake-compare`, `lake-diff-rows`)를 지운다. 쓰기 단계는 이 길의 범위 밖이라 남는다. `.env.local` 의 R2 읽기 열쇠는 Bronze 표본도 점검으로 돌게 되면 은퇴한다.

## Consequences

- **PR 순서.**
  1. 이 PR: 0층(역할·신뢰·가드), 계약 `ci.check`, 이 ADR. 병합 뒤 조정자가 SSO 로 적용한다.
  2. 1층과 플랫폼(CI 가 적용):
     - 역할 정책
     - 점검 작업 정의·두 역할·로그 그룹(짧은 보존)·보안 그룹
     - 읽기 묶음 정책
     - vend 별칭 `reader`
     - Lakekeeper 역할 `reader` 와 주체 `checker`
  3. 코드: 점검 실행기와 시험, probe 읽기 단계의 은퇴.
  4. perfectory-ops 의 워크플로.
- **비용.**
  - 이 PR 이 새로 만드는 것(IAM 역할 하나, 관리형 정책 하나, 붙임 둘)은 0 USD 다.
  - 뒤 PR 의 Fargate Spot·로그·Cognito 토큰은 쓰는 만큼 든다. 한 달에 점검 200번과 T17 30번이면 약 2~4 USD 다.
  - 비공개 Actions 시간은 무료 한도 안이다(결정 2).
- **한계.** perfectory-ops 의 main 에 쓸 수 있는 사람은 점검을 띄울 수 있다. 그 사람이 할 수 있는 것의 끝은 결정 4의 가드와 결정 5의 작업 역할이다. 조직이 Team 플랜이 되면 환경과 브랜치 규칙을 더할 수 있다. 그때도 주체는 그대로 둔다.
- 더니어는 결정 6의 묶음을 붙인다. 새 읽기 권한이 필요하면 그 묶음을 고치고, 점검과 더니어가 함께 받는다.
