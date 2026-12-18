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
   3. 그 역할이 실행기 `perfectory-platform-check` 를 시작한다. 실행기는 Step Functions 의 ECS RunTask 통합(`ecs:runTask.sync`)이다.
   4. 실행기가 ECS 일회성 작업 `perfectory-platform-check` 를 띄운다. 작업은 릴리스의 코드 위치 이미지로 돌므로, 실행되는 코드는 언제나 공개 저장소에 병합된 코드다.
   5. 작업이 결과를 자기 로그 그룹에 쓴다.
   6. 다음 실행이 실행기의 실행 기록과 그 로그를 읽어, 비공개 실행 요약과 아티팩트(짧은 보존)로 낸다.
   7. 작업자는 그것을 `gh` 로 읽는다.
2. **워크플로는 기다리지 않는다.** 띄우는 실행은 실행기를 `prod-check-<run id>` 라는 이름으로 시작하고 끝난다. 결과는 그 run id 를 받은 `collect` 실행이 줍는다. 아직 돌고 있으면 그렇다고 적고 끝난다. 점검 하나는 실행 둘이고, 잡마다 분 단위로 올림하므로 청구 2분이다. 무료 한도 2,000분에서 지금 쓰는 약 30분을 빼면 한 달에 약 980번 점검할 수 있다. 넘으면 예산 0 정책이 실행을 멈춘다. 돈은 나가지 않는다.
3. **신뢰는 main 의 ref 주체다.** 역할은 `repo:perfectory-inc@306911903/perfectory-ops@1421644466:ref:refs/heads/main` 하나만 믿는다(계약 `ci.check`, `infra/aws-ci-root/check.tf`). GitHub 토큰은 이 주체를 main 의 실행에만 준다. 승인된 설계의 "환경" 은 Free 의 비공개 저장소에서 브랜치를 묶지 못한다(Context). 그래서 ref 주체가 그 일을 대신한다.
4. **역할이 할 수 있는 최대치는 0층이 정한다.** perfectory-ops 의 main 에는 PR 관문이 없다. 그래서 0층의 거부 정책 `check_guard` 가 역할에 붙어 아래 셋 말고는 모두 거부한다. 1층(`infra/aws-ci`)은 같은 것을 허용할 뿐이다.
   - 실행기 하나를 시작한다(`states:StartExecution`).
   - 그 실행기의 실행을 읽는다(`states:DescribeExecution`).
   - 점검 로그 그룹을 읽는다(`logs:GetLogEvents`).

   역할은 RunTask 도 PassRole 도 부르지 않는다. RunTask 를 부르는 쪽은 컨테이너의 명령·환경·역할을 덮어쓸 수 있고, IAM 에는 덮어쓰기에 거는 조건이 없다. 이 가드는 천장에 넣지 않는다. 천장은 일하는 역할의 PassRole 을 막지 않으므로 천장에 빠진 PassRole 은 없다. 이 역할만의 한도는 ai_node_guard 처럼 0층이 붙이는 정책으로 둔다. IAM 파이프라인 역할은 이 정책을 떼지 못한다(NeverDetachTheFixedLayersPolicies).
5. **선언된 점검만 돈다.** 실행기의 정의(`infra/aws`, 병합된 코드만 바꾼다)가 나머지를 고정한다.
   - 작업 정의, 비공개 서브넷, 점검 보안 그룹, 공개 IP 없음, 용량 공급자를 고정한다.
   - 계약의 점검 목록에 있는 이름만 받는다(Choice 상태). 그 밖의 이름은 실패로 끝난다.
   - 작업에 넣는 것은 그 점검의 이름과 인자뿐이다. 환경·역할·자원은 덮어쓰지 않는다.
   - 작업의 진입점(entryPoint)은 점검 실행기다. RunTask 는 진입점을 덮어쓰지 못한다. 실행기는 이름과 인자를 계약의 꼴로 다시 검사한다.

   **읽는 범위의 끝은 점검 작업 역할이다.** 그 역할은 아래 6의 읽기 묶음과 자기 Lakekeeper 주체의 비밀 하나만 가진다. ReadOnlyAccess 는 붙이지 않는다(상태 버킷·다른 비밀을 읽지 않는다).
6. **운영 읽기 묶음은 하나다.** 읽기 전용 독자가 무엇을 읽나를 한 번만 정의한다. 읽는 쪽(점검 작업, 뒤의 더니어 서버)은 같은 것을 붙인다. 복사하는 것은 없다.
   - AWS: 고객 관리형 정책 `perfectory-platform-reader` (`infra/aws`) 하나. 명시 허용만 둔다:
     - 플랫폼 로그 그룹의 로그 읽기(이벤트·Logs Insights)
     - ECS·CloudWatch 경보와 지표의 제어면 읽기
     - Cost Explorer 읽기
     - vend 별칭 `reader`(R2 의 읽기 전용 자격) 호출
   - Lakekeeper: 읽기 주체 목록 하나(계약). 목록의 주체는 선언된 모든 표에 select 를 받는다. 관리 주체가 모든 표에 write 를 받는 것과 같은 꼴이다(`infra/aws-lakekeeper/reconciler.tf`). 표가 새로 선언되면 읽는 쪽 모두가 함께 받는다.
   - 신원은 읽는 쪽마다 따로 둔다. 각 쪽은 자기 AWS 역할에 같은 정책을 붙이고, 자기 Lakekeeper 주체(Cognito 앱 클라이언트)를 읽기 주체 목록에 올린다. 점검은 작업 역할 `perfectory-platform-check` 와 주체 `checker` 를 쓴다. 더니어는 자기 서버 역할과 주체를 쓴다. 읽는 쪽마다 따로 두는 것은 자기 주체의 비밀을 읽는 문장 하나뿐이다.
7. **점검 목록은 계약이다.** 각 점검은 이름·인자 꼴·출력 꼴을 계약에 적는다. 새 점검은 공개 저장소의 PR 로만 더한다. 첫 묶음은 다음과 같다.
   - `lake-compare`, `lake-diff-rows`(T17)
   - `lake-snapshot`
   - `dagster-runs`(GraphQL query 연산만)
   - `logs-query`
   - `aws-describe`

   비밀 값은 내지 않는다.
8. **감사.** 다음 셋이 점검 하나를 처음부터 끝까지 잇는다.
   - perfectory-ops 의 실행 기록: 누가, 어떤 입력으로, 어느 커밋에서 불렀나
   - CloudTrail: 역할 맡기의 주체와 세션 이름 `prod-check-<run id>`, 실행기의 실행 이름(같은 run id)과 그 실행이 띄운 작업
   - 점검의 로그
9. **은퇴.** 점검이 실측으로 통과하면 `probe.sh` 와 수용 작업의 읽기 단계(`lake-compare`, `lake-diff-rows`)를 지운다. 쓰기 단계는 이 길의 범위 밖이라 남는다. `.env.local` 의 R2 읽기 열쇠는 Bronze 표본도 점검으로 돌게 되면 은퇴한다.

## Consequences

- **PR 순서.**
  1. 이 PR: 0층(역할·신뢰·가드), 계약 `ci.check`, 이 ADR. 병합 뒤 조정자가 SSO 로 적용한다.
  2. 1층과 플랫폼(CI 가 적용):
     - 역할 정책
     - 실행기(상태 기계와 그 역할)
     - 점검 작업 정의·두 역할·로그 그룹(짧은 보존)·보안 그룹
     - 읽기 묶음 정책
     - vend 별칭 `reader`
     - Lakekeeper 읽기 주체 목록과 주체 `checker`
  3. 코드: 점검 실행기와 시험, probe 읽기 단계의 은퇴.
  4. perfectory-ops 의 워크플로.
- **비용.**
  - 이 PR 이 새로 만드는 것(IAM 역할 하나, 관리형 정책 하나, 붙임 둘)은 0 USD 다.
  - 실행기는 Standard 상태 기계다. 상태 전이 1,000번에 0.025 USD 이고 점검 하나는 전이 몇 번이라, 한 달 1,000번이어도 0.1 USD 아래다.
  - 뒤 PR 의 Fargate Spot·로그·Cognito 토큰은 쓰는 만큼 든다. 한 달에 점검 200번과 T17 30번이면 약 2~4 USD 다.
  - 비공개 Actions 시간은 무료 한도 안이다(결정 2).
- **한계.** perfectory-ops 의 main 에 쓸 수 있는 사람은 선언된 점검을 아무 인자로나 띄울 수 있다. 그 사람이 할 수 있는 것의 끝은 결정 4의 가드, 결정 5의 실행기와 작업 역할이다. 조직이 Team 플랜이 되면 환경과 브랜치 규칙을 더할 수 있다. 그때도 주체는 그대로 둔다.
- 더니어는 결정 6의 묶음을 붙인다. 새 읽기 권한이 필요하면 그 묶음을 고치고, 점검과 더니어가 함께 받는다.

> 2026-12-12 덧붙임 (W134d, 코디네이터 결정): 검사 `r2-list` 를 더한다. serving 영역(`config/naming.contract.json` areas.serving, `serving/`)의 한 접두사 아래 객체 수와 바이트를 앞쪽 경로 조각(`depth`)별로 센다. 재굽기 비용 측정용이다.
> R2 자격은 플랫폼의 유일한 경로인 자격 발급기(root ADR-0623 §2)에서 받는다. 검사 전용 읽기 별칭 `prod-check-r2-list` 하나(contract checks.r2_list)가 serving 접두사에만 object-read-only 를 발급하고 쓰기는 주지 않는다. 그 별칭은 check 작업 역할만 invoke 한다.
> 자격은 작업 안에만 있고, 행에는 접두사·개수·바이트만 담긴다. 적용은 ci 층(SSO)에서 코디네이터가 한다.

> 2026-12-15 덧붙임 (W136, 사장 승인 B): prod-check 의 잡은 GitHub 호스트 러너가 아니라 이 계정의 CodeBuild 호스트 GitHub Actions 러너에서 돈다(계약 `ci.check.runner`, `infra/aws-ci-root` check-runner.tf).
> 원인: Free 조직의 동시 잡 20개를 공개 저장소의 CI 가 함께 쓴다. 12-15 에 공개 CI 가 그것을 채워(대기 82) start 잡이 몇 시간 러너를 못 받았다. 분 한도(12월 1,233/2,000)나 GitHub 장애는 아니었다. 자가 호스트 러너는 그 한도 밖이다.
> 러너는 0층이다. perfectory-ops 의 main 에는 PR 관문이 없으므로, 거기서 도는 것을 CI 스택의 병합된 변경이 넓히지 못하게 한다(가드 `NeverTheCheckRunner`·`NeverTheCheckRunnersLog`).
> 러너의 역할은 자기 빌드 로그 쓰기와 연결 사용뿐이다. 점검이 읽는 것은 그대로 점검 역할(OIDC, main 만)과 점검 작업의 것이다. 그래서 다른 브랜치의 잡이 러너에 와도 읽을 수 있는 것이 없다.
> 가장 작은 ARM(arm1.small, 서울 빌드 분당 0.00385 USD), 잡마다 새 컨테이너, VPC·특권 모드 없음, 동시 2개, 대기 5분 뒤 버림이다. 서울에는 Lambda 컴퓨트가 없다. 월 예산 경보 10 USD(`infra/aws` main.tf)를 따로 둔다.
> GitHub 연결은 CodeConnections(AWS Connector for GitHub 앱)라 저장된 토큰이 없다. 처음 한 번 조직 소유자가 콘솔에서 대기 중인 연결을 끝내고 앱을 perfectory-ops 에만 설치한다.
> 사장은 이것을 개발 기간용으로 본다(계약 `removable: true`). 지울 때는 check-runner.tf·예산·가드 문장을 지우고 prod-check 를 호스트 러너로 돌린다. 한 주 뒤 실제 비용을 보고한다.

> 2026-12-18 덧붙임 (코디네이터 결정): 점검 `launch-run` 을 더한다. 승인된 Dagster 실행 하나를 사장 SSO 없이 띄운다. 이 날 스레드 셋이 실행 하나씩을 띄우려고 SSO 를 기다렸다.
> 길은 이 ADR 의 것 그대로다. perfectory-ops 의 prod-check(`-f check=launch-run -f args='{"lane": …, "sido": "36", "reason": …}'`)가 실행기를 띄우고, 점검 작업이 이미 닿는 Dagster 웹서버의 GraphQL 로 `launchRun` 한 번을 보낸다.
> 그래서 perfectory-ops 가 맡는 역할(`infra/aws-ci` check.tf, 고정 층 `aws-ci-root`)도 작업 역할도 바뀌지 않는다. 계약 `checks.names` 에 이름 하나가 늘 뿐이고, 실행기의 Choice 는 platform 층(CI 적용)이 다시 만든다.
> 이로써 점검은 더는 모두 읽기만 하는 것이 아니다. `launch-run` 하나가 쓰기이고, 쓰는 것은 실행 하나를 띄우는 것뿐이다. 다른 점검의 GraphQL 은 그대로 질의뿐이다.
> 막는 것은 입력 검사다(`prod_check.py` launch_run). 12월 규칙(사장 2026-12-17: 사람이 띄우는 AWS 실행은 시도 하나)에 맞춘다.
> - 레인은 계약 `checks.launch.lanes` 의 것뿐이다. 명령이 실행 꼬리표의 시도(`collect_lane.SIDO_TAG` → `<env_prefix>_SIDO`)로 좁혀지는 레인만 싣는다: 법정동 짝짓기(lineage_stewardship), 장소 연결(gold_place_link_versions_build), 검색 색인(search_name_index_sync). 다른 레인은 꼬리표를 무시하고 전국을 돈다. 시험(test_aws_prod_check)이 실린 레인마다 그 명령의 설정 읽기를 확인한다.
> - 시도는 두 자리 하나다. 없거나 여럿이면 거절한다.
> - 사유는 한 줄이며 실행 꼬리표(`perfectory-platform/operator-reason`)로 남는다. `approved: true` 이면 같은 사유로 승인 꼬리표(`collect_lane.APPROVED_TAG`)를 붙인다. 그러면 새 코드 판 때문에 멈춘 레인도 그 시도만 돈다. 시도 하나의 실행은 전국 표를 만들지 않는다(definitions.first_build_environment).
> - 같은 잡의 실행이 이미 대기·진행 중이면 거절한다.
> 한계는 결정 문단의 한계와 같다. perfectory-ops 의 main 에 쓸 수 있는 사람은 목록의 레인을 시도 하나로 띄울 수 있다. 그 실행의 승인은 사람(사장·코디네이터)이 하고, 기술로 막는 것은 위의 범위다. 1월에 전국 실행을 열 때 이 목록과 시도 검사를 다시 본다.
> 같은 날 뒤 덧붙임 (코디네이터 결정): 시도 단위가 아닌 작은 레인도 띄운다. `checks.launch.lanes` 가 레인마다 범위를 적는 한 곳이 된다.
> - `sido`: 위와 같다.
> - `whole`: 전국 한 번이 작은 레인이다. 비용 상한 `max_cost_usd` 와 승인(`approved`: 누가·언제·왜)이 계약에 있어야 실린다. 시도는 받지 않는다.
> - 남용 막이: whole 레인은 이 길로 하루 한 번 성공까지다(실행 꼬리표 `perfectory-platform/launched-by=launch-run` 으로 센다; 2026-12-18 코디네이터: 실패·취소된 실행은 그 하루를 쓰지 않고 따로 하루 세 번까지 다시 띄운다 — 각 실행이 `dagster/max_runtime` 으로 승인 비용에 묶이니 실패의 비용은 많아야 승인액 세 배. 숫자는 계약 `checks.launch.whole_per_day` 한 곳). 재시도는 없다(`dagster/max_retries=0`). 승인된 비용을 그 크기의 온디맨드 시간 값으로 나눈 시간이 지나면 Dagster 실행 감시가 실패시킨다(`dagster/max_runtime`). 그래서 승인 금액이 실제 상한이다. run worker 의 작은 작업은 셈에 넣지 않는다.
> - 첫 셋(코디네이터 승인): legal_dong_code_current 첫 채움(0.01 USD), silver_refresh_real_estate_broker_member 1회(약 0.04, 상한 0.08), gongzzang_listing_import 사진(0.05).
> 덧붙임 2026-12-18 (SSOT 2): `asset-checks` — 선언된 표 하나의 Dagster 자산 검사 하나의 최근 평가(실행·상태·시각·판정·메타데이터, 예: `contract_key_unique` 의 중복 키 표본)를 읽는다(`table`, `check`, `limit` 1-20). 질의 하나뿐이고 아무것도 바꾸지 않는다.
> 덧붙임 2026-12-18 (스레드 3, 시도 파티션 조각 2): `sido` 레인의 시도는 실행 꼬리표가 아니라 실행 설정(`ops.<레인>.config.sido`, `sido_partitions.RunScope`)으로 보낸다 — `collect_lane.SIDO_TAG` 는 없어졌다. 새 범위 `partition`: 시도로 나뉜 레인(`sido_partitions.partitioned`)은 그 시도 파티션 하나(`dagster/partition`)를 돌린다.
