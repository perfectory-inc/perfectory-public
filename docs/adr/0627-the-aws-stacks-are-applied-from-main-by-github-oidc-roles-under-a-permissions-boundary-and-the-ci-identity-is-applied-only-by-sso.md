# ADR 0627: AWS 계정의 스택은 main 의 CI 가 GitHub OIDC 역할로 적용한다 — PR 은 읽기 역할로 계획하고, 적용 역할이 만드는 모든 역할에는 권한 경계가 달리며, CI 의 신원은 SSO 로만 적용한다

- Status: Accepted (코디네이터 결정 2026-11-29, W116 의 물음 Q1~Q6 에 모두 "예") — §1 과 기각한 대안 "CI 가 제 신원 스택도 적용" 은 [ADR-0640](./0640-the-ci-applies-its-own-roles-under-a-fixed-ceiling-and-only-the-ceiling-layer-is-applied-by-sso.md) 이 대체
- Date: 2026-11-29
- 고치는 곳: [ADR-0619](./0619-the-aws-platform-account-is-one-opentofu-stack-pinned-to-its-account-with-its-budget-first-and-images-from-ghcr.md) §3
  (적용은 노트북의 SSO 역할로). 그 ADR 의 기각한 대안 "CI(GitHub OIDC)가 main 에서 적용" 이 남긴 범위(역할의 권한, 환경 보호, 누가 승인하나)를
  이 ADR 이 정한다. [ADR-0616](./0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md) A1b 의 "다음 걸음" 이 이것이다.
- 그대로: 계정에 묶기(ADR-0619 §2), 상태 버킷(§4), 이미지는 커밋 하나의 서명된 기록에서(ADR-0616 §2-4, `scripts/deploy/aws-release-images.py`),
  서명은 릴리스 워크플로의 이름 붙은 잡 둘만(ADR-0620).

## Context

**사장의 아픔(2026-11-27·28, 되풀이).** AWS 에 무엇을 적용하든 그 전에 노트북에서 SSO 로그인을 해야 하고, 그 세션은 몇 시간마다 끝난다.
적용하는 사람은 런북의 셸 블록을 손으로 돌린다: 계정 확인, 예산 주소·VPC 블록·Slack ID 를 환경 변수로, 이미지 기록 확인, plan, apply.
PR 의 계획도 그 사람이 노트북에서 내 PR 본문에 적는다(ADR-0619 의 결과). 적용이 사람의 로그인과 손에 묶여 있다.

**잰 것(2026-11-29).**

- 이 저장소의 OIDC 주체 설정은 GitHub 의 바뀌지 않는 꼴이다(`GET repos/…/actions/oidc/customization/sub`:
  `use_immutable_subject: true`, 접두 `repo:perfectory-inc@306911903/perfectory-public@1309434805`). 소유자와 저장소의 ID 가 든다.
  그래서 이름이 같은 다른 저장소는 이 주체를 받지 못한다. 그 ID 는 `tools/github/repository-identity.json` 에 이미 고정돼 있다.
- 두 스택(`infra/aws`, `infra/aws-lakekeeper`)의 비밀 판은 모두 쓰기 전용(`secret_string_wo`)이다. AWS 공급자 6.72.0 의 소스
  (`internal/service/secretsmanager/secret_version.go`)는 쓰기 전용 판을 `ListSecretVersionIds` 로만 읽는다. 그래서 계획은 비밀 값을 읽지 않는다.
  예외 하나: Cognito 의 `DescribeUserPoolClient` 는 클라이언트 비밀을 돌려준다. 그 값은 Lakekeeper 스택의 상태에도 있다(ADR-0619 의 2026-11-27 주).
- 두 스택이 쓰는 형은 서비스 열다섯에 든다(budgets, chatbot, cloudwatch, cognito-idp, ec2, ecs, events, iam, lambda, logs, rds, s3,
  secretsmanager, servicediscovery, sns; 사설 이름공간이 Route 53 을 부른다). 두 스택에서 역할을 만드는 블록은 스물이고(for_each 로 역할은 더 많다) 모두 이름이
  `perfectory-platform-…`·`perfectory-lakekeeper-…` 이거나 run 경로 `/perfectory-platform/run/` 아래다. 어느 일도 IAM 을 쓰지 않는다
  (Dagster 의 역할은 run 역할을 `iam:PassRole` 로 넘길 뿐이다).
- 이 저장소의 워크플로 규칙은 지금 이 일을 막는다. `id-token: write` 는 서명하는 잡에서 `attestations: write` 와 함께만 된다
  (`tools/conftest/workflow`). `workflow_run` 은 공개 안전 검사가 거부한다(`scripts/guard/public-repository-safety.sh`). 둘 다 이유가 있다.
  앞의 것은 릴리스의 서명 신원을 지키고, 뒤의 것은 PR 이 올린 산출물을 특권 실행이 받아 쓰는 것을 막는다.
- CI 는 돈을 쓰지 않는다(표준 러너, 공개 저장소). IAM 과 OIDC 공급자도 값이 없다.

## Decision

### 1. CI 의 신원은 스택 하나이고, 그 스택은 SSO 로만 적용한다

`platforms/foundation-platform/infra/aws-ci` 가 GitHub 의 OIDC 공급자(`token.actions.githubusercontent.com`, 청중 `sts.amazonaws.com`),
역할 둘(`perfectory-ci-plan`, `perfectory-ci-apply`, 경로 `/perfectory-ci/`), 권한 경계 하나(`perfectory-ci-workload-boundary`)를 만든다.
이름·경로·세션 길이·CI 가 적용하는 스택은 계약 `config/aws-platform.contract.json` 의 `ci` 다. 상태는 같은 버킷의 `aws-ci/terraform.tfstate` 다.
이 스택은 노트북의 SSO 프로필로만 적용한다. CI 는 이 스택을 계획만 하고, 계획이 비지 않으면 그 잡이 실패하고 알린다(§5).
적용 역할은 이 스택이 만든 것에 읽기 말고는 아무것도 못 한다. 그래서 어떤 워크플로도 제 역할을 넓히거나 경계를 걷어 내지 못한다.
공급자는 지문을 두지 않는다. AWS 는 GitHub 의 인증서를 제 신뢰 루트 CA 로 확인한다(공급자 6.72.0 문서).

### 2. 역할마다 주체 하나만 믿는다. 적용은 main 의 환경에서만, 사람 승인 없이

- 계획 역할: `<주체>:pull_request` 만. 포크의 PR 에는 워크플로가 토큰을 청하지 않고, 포크의 run 은 관리자의 승인 전에는 시작하지도 않는다
  (`tools/github/fork-pr-approval.json`).
- 적용 역할: `<주체>:environment:aws-platform-prod` 만. 그 환경의 배포 가지 규칙은 `main` 하나이고, 검토자·대기 시간이 없고, 관리자도 우회하지 못한다
  (`tools/github/environments.json`, `scripts/github/configure-public-repository.sh environments` 가 적용하고 읽어 본다).
- 승인은 병합 대기열이다(코디네이터 2026-11-29). 환경에 사람 검토자를 두지 않는다. 사장이 돌리는 단계가 없다.
- 오래 사는 AWS 키는 어디에도 없다. 두 역할의 정책은 사용자·접근 키를 만드는 것을 거부한다.

### 3. 계획 역할은 읽기만 하고, 일의 데이터를 읽지 않는다

상태는 읽고 잠그지 않는다(PR 의 계획은 `-lock=false`). 스택이 다루는 것은 각 서비스의 Describe·Get·List 로 읽는다.
비밀 값, 로그 이벤트, 상태 말고의 객체, 함수 호출, 태스크 안의 셸은 없다. 시험이 이 목록을 지킨다(§8).

### 4. 적용 역할은 스택이 다루는 것만 바꾸고, 그것이 만드는 모든 역할에는 경계가 달린다

- 쓰기: CI 가 적용하는 스택의 상태와 잠금(`aws-ci` 의 것은 아니다), 서비스마다의 관리 동작. 상태 버킷의 설정(정책, 공개 차단, 버전, 암호화, 수명)은
  플랫폼 스택이 만들지만 그 바꿈은 SSO 의 것이다: 적용 역할은 거부된다. 그래서 어떤 적용도 상태를 열거나 그 이력을 줄이지 못한다.
  망은 VPC·서브넷·경로·게이트웨이·주소·보안 그룹의 동작만, 로그는 그룹·필터만이다. 지역 서비스는 `ap-northeast-2`, 경보 채널은 그 제어 리전에서만이다.
- IAM: 역할은 경계를 단 채로만 만들고, 그 정책은 경계가 달린 동안만 바꾼다(`iam:PermissionsBoundary` 조건). 바꿀 수 있는 역할과 관리 정책은
  계약 `ci.managed_names` 의 이름 아래뿐이다. 역할은 제 서비스(ECS 태스크, Lambda, EventBridge, Chatbot)에만 넘긴다. 두 스택의 모든 역할이 경계를 달고
  (첫 SSO 적용부터, §9), 경계는 누구도 걷어 내지 못하므로 적용 역할이 다루거나 넘기는 역할은 언제나 경계 안이다. 역할을 맡는 것은 AWS 서비스뿐이다
  (계정이나 사람을 믿는 역할은 §8 의 시험이 PR 에서 드러낸다). 역할의 신뢰는 만들 때 정하고, 바꾸는 것은 SSO 다(`iam:UpdateAssumeRolePolicy` 거부).
  적용 역할은 어떤 역할도 맡지 않는다(`sts:AssumeRole` 거부). 계획 역할이 읽는 객체는 스택마다의 상태 키와 그 잠금뿐이다.
- 거부: CI 의 신원, 경계 걷어 내기, 사용자·키, 조직·계정, 상태 버킷의 설정, 비밀 값과 태스크 안의 셸, 그리고 자원을 다른 주체에 여는 자원 정책
  (Lambda 의 권한·함수 URL, EventBridge·SNS 의 권한, RDS 스냅숏 공유). 비밀의 자원 정책은 공개 접근을 막을 때만 쓴다(`BlockPublicPolicy`).
- 경계: 모든 것을 허락하되 IAM 의 쓰기, 조직·계정, 상태, CI 역할, 그리고 위의 자원 공유(비밀·버킷 정책 포함)를 거부한다. AWS 가 역할 만들기를 맡길 때 권하는 꼴이다.
- 정직하게 적는 한계: 적용 역할은 제가 만든 역할로 태스크를 띄울 수 있으므로 닿는 끝은 경계다. 벽인 것은 IAM·조직·상태·CI 의 신원이다.
  비밀 값과 자원 공유의 거부는 그 끝 안의 깊이 방어다: 경계 안의 역할은 비밀을 읽고, 태스크는 인터넷으로 나가며, SNS 주제 정책이나 EventBridge 의 대상처럼
  거부 목록이 다 덮지 못하는 길도 있다. 그래서 병합된 바뀜은 데이터를 밖으로 보낼 수 있다. 그것을 정하는 것은 병합(리뷰와 대기열)이다. 오늘의 SSO 관리자
  (`OrganizationAccountAccessRole`)보다는 좁다.

### 5. 흐름: PR 에서 계획, 릴리스 뒤에 적용

- PR: `.github/workflows/aws-plan.yml`. 변경 범위(`tools/ci/change-scope.json`)가 AWS 스택의 입력에 닿으면, 잡 하나가 네 스택(`ci`, `platform`,
  `lakekeeper-dev`, `lakekeeper-prod`)을 main 의 가장 새 릴리스 이미지로 차례로 계획하고, PR 에 댓글 하나를 단다(이름만, §6).
  필수 문맥은 `required/aws` 다. 병합 대기열과 밤의 전체 실행에서는 자격 없이 `tofu validate` 만 한다(계획 역할은 PR 만 믿는다).
- main: `.github/workflows/aws-apply.yml`. `foundation-release-build` 가 main 에서 끝날 때 돈다(`workflow_run`). 적용할 커밋은 main 의 첫 부모 줄에서
  AWS 이미지 기록이 있는 가장 새 커밋이다. 릴리스는 커밋마다 따로 돌아 끝나는 순서가 뒤바뀔 수 있으므로, 이렇게 해야 늦게 끝난 옛 릴리스가 새것을
  되돌리지 않는다. 잡은 그 커밋을 받아(코드와 이미지가 같은 커밋) `platform` → `lakekeeper-dev` → `lakekeeper-prod` 순서로 계획하고, 비지 않은 것만 적용한다
  (Q1: 모든 Foundation 릴리스가 AWS 의 코드 위치를 옮긴다, 호스트의 자동 배포처럼). dev 가 카나리아다(Q4). `ci` 스택은 계획만 하고 비어 있어야 한다.
  잡마다 스택의 동시성 묶음(`cancel-in-progress: false`)을 갖는다. S3 백엔드의 잠금은 노트북의 비상 적용과도 겹치지 않게 한다.
  **개정(2026-12-02, W109g)**: 순서는 `lakekeeper-dev` → `lakekeeper-prod` → `platform` 이다(계약 `ci.stacks.platform.after`,
  그 `after_reason`). 2026-12-01 21:24Z 플랫폼이 먼저 적용되어 ILIS 의 새 적재 레인이 첫 평가에서 섰는데, 그 카탈로그 칸은 2 분 뒤에
  쓰였고, 입력으로만 시작하는 적재는 사람이 띄울 때까지 다시 돌지 않았다. 카탈로그 스택은 플랫폼이 이미 가진 것(VPC·보안 그룹)만 읽고
  칸의 정책은 레인 역할을 조건의 ARN 으로 이름하므로, 플랫폼이 뒤에 만드는 역할도 막지 않는다. 적재 레인은 Dagster 의 run 재시도
  태그를 받아(계약 `collect.load_run_retries`) 준비 안 된 첫 시작이 다시 선다.
- 실패는 플랫폼의 경보 주제(`perfectory-platform-alarms`)로 Chatbot 의 사용자 정의 알림을 보내 Slack 에 뜬다. 메타데이터만이다(스택·커밋·run 주소).
  OIDC 자체가 실패하면 보낼 자격이 없다. 그때는 GitHub 의 실패 알림과 `main-health` 가 본다.
- 규칙의 예외(검토한 것): 워크플로 규칙은 이 두 파일의 이름 붙은 잡에만 `id-token: write`(서명 없이)를, 계획 잡에만 `pull-requests: write` 를 허락한다.
  `aws-actions/configure-aws-credentials` 를 허용 목록에 더한다(커밋 SHA 고정). `workflow_run` 은 `aws-apply.yml` 에서 `foundation-release-build`, main,
  `completed` 로만 허락한다. 그 워크플로는 PR 에서 돌지 않고, 이 잡은 그 run 의 산출물을 받지 않는다.
- 적용 잡을 릴리스 워크플로 안에 두지 않는 이유: 그 안에서 `id-token: write` 를 가진 잡은 릴리스의 신원으로 서명할 수 있다(ADR-0620).
  적용은 서드파티 공급자를 돌리므로 그 신원 밖에 둔다.

### 6. 공개 로그에는 이름만

저장소도 워크플로 로그도 공개다. 계획은 자원 주소·동작·바뀌는 속성의 **이름**으로만 보인다(로그, 작업 요약, PR 댓글). 값은 없다.
AWS 에서 읽어 온 값(예산 주소, VPC 블록, Slack ID)은 무엇보다 먼저 GitHub 이 가린다(`::add-mask::`). OpenTofu 의 계획 글, 변수 파일, 계획 파일은
작업 디렉터리에만 있고 뒤의 둘은 끝에 지운다. 적용은 진행 줄만 보이고 출력은 보이지 않는다. 전체 차이는 노트북의 비상 계획에서만 본다.

### 7. 길은 하나: `scripts/deploy/aws-stack.py`

CI 와 노트북이 같은 스크립트로 계획하고 적용한다. 스택의 변수(계약의 `variables`)는 이것이 만든다: AWS 에서 읽어 오거나, 릴리스의 확인된 이미지에서.
사람이 변수를 치지 않는다(계정의 첫 적용만 `TF_VAR_…` 로 준다). OpenTofu 는 버전 계약의 판이다. CI 는 그 고정 이미지에서 바이너리를 꺼내 쓴다
(OpenTofu 문서가 1.10 부터 권하는 방법). 노트북은 비상용이다: CI 가 멈췄을 때, `aws-ci` 를 바꿀 때, 남은 잠금을 풀 때.

### 8. 지키는 시험 (ADR-0001)

- `orchestration/tests/test_aws_ci_identity.py`: 스택이 쓰는 모든 형의 서비스가 계획 역할의 읽기와 적용 역할의 쓰기에 있다. 모든 역할의 이름이
  관리 이름 안이다. 계약이 기본값 없는 변수를 모두 적는다. 주체·환경·상태 쓰기·경계가 위와 같다. 막는 사고: 정의가 주지 않는 것을 코드가 바라는 꼴
  (2026-11-24 의 둘째 부류). 그 바뀜이 병합된 뒤 main 의 적용에서야 권한 부족으로 실패한다. 또 모든 역할이 경계를 달고 AWS 서비스만 믿으며,
  적용 역할과 경계가 상태 버킷의 설정과 자원 공유를 거부한다.
- `orchestration/tests/test_aws_stack_script.py`: 계획 요약에 값이 없고, 읽어 온 값이 가려지며, SSO 스택은 CI 에서 적용되지 않는다. 막는 사고: 공개 로그에
  사설 주소나 주소록이 찍히는 것. 이 저장소는 사설 주소를 커밋하지 않는다(`public-repository-safety.sh`). 로그도 같다.

### 9. 처음 한 번

이 ADR 의 첫 PR(신원·스크립트·환경·모든 역할의 경계)이 병합되면 W116 이 한 SSO 세션에서 `ci` → `platform` → `lakekeeper-dev` → `lakekeeper-prod` 를
그 병합 커밋으로 적용한다. 앞의 것이 경계를 만들고, 뒤의 셋이 기존 역할 모두에 경계를 단다. 그래서 적용 역할이 처음 쓰일 때 경계 없는 역할은 하나도 없다.
그다음 PR(워크플로·규칙의 예외)이 그 역할로 계획되고, 병합 뒤부터 CI 가 적용한다. 첫 PR 의 병합과 이 SSO 적용 사이에 다른 사람이 플랫폼 스택을
적용하면 경계 정책이 아직 없어 실패한다. 그 사이는 짧게 둔다.

## 대기업·오픈소스는 어떻게 하나

- GitHub 의 "Configuring OpenID Connect in Amazon Web Services": 공급자 `https://token.actions.githubusercontent.com`, 청중 `sts.amazonaws.com`,
  신뢰 정책은 `aud` 와 `sub` 를 본다. 배포 잡은 환경을 쓰고 주체가 `environment:<이름>` 이 된다(GitHub OIDC 참조, "Example subject claims").
- AWS IAM 사용자 안내서: 역할 만들기를 맡길 때 권한 경계를 조건으로 건다(`iam:PermissionsBoundary`). GitHub 같은 공급자는 지문 대신 신뢰 루트 CA 로 확인한다.
- Atlantis·Terraform Cloud: PR 에서 추측 계획, 병합 뒤 적용, 계획은 읽기 역할. 대기열이 승인이면 사람 단계가 없다.
- OpenTofu 문서(Docker): 1.10 부터 공식 이미지를 바로 쓰지 않고 `/usr/local/bin/tofu` 를 꺼내 쓴다.

## Consequences

- 평소의 적용에 SSO 로그인이 없다. 노트북은 `aws-ci` 를 바꿀 때와 비상 때만이다.
- 모든 Foundation 릴리스가 AWS 의 코드 위치를 옮긴다. 인프라를 바꾸는 PR 은 계획 잡 하나(네 스택, 몇 분)를 더 돌고, 릴리스마다 적용 잡이 넷까지 돈다. 0 USD.
- 필수 문맥 `required/aws` 가 하나 는다. 그 문맥이 규칙에 오르기 전의 PR 은 다시 기반을 맞춰야 한다.
- 위험: 적용 역할이 닿는 끝은 경계다(§4). 계획 역할은 Cognito 클라이언트 비밀을 읽는다(상태에 이미 있는 값). 그 역할을 받는 것은 이 저장소에 가지를 미는
  사람, 곧 병합할 수 있는 사람이다(필요한 승인 0). 그래서 새 사람에게 여는 것은 아니다. 주체에 워크플로 파일을 묶어도(`job_workflow_ref`) PR 이 그 파일을
  고칠 수 있으므로 더 막지 못한다. 포크의 PR 은 계획되지 않는다(관리자가 가지에서 다시 연다).
  워크플로 토큰이 릴리스의 증명을 읽는지는 둘째 PR 의 첫 실행이 확인한다.

## 기각한 대안

- **CI 가 제 신원 스택도 적용.** 병합된 PR 하나가 제 역할을 넓히고 경계를 걷어 낸다.
- **경계 없이 적용 역할에 IAM 을.** 적용 역할이 관리자와 같아진다.
- **환경에 사람 검토자.** 사장의 단계가 다시 생긴다. 승인은 대기열이다.
- **AWS 관리 정책 `ReadOnlyAccess` 를 계획 역할에.** 상태 말고의 객체, 로그 이벤트를 읽는다.
- **적용 잡을 릴리스 워크플로 안에.** 그 잡이 릴리스의 서명 신원을 갖는다(§5).
- **main 푸시에서 릴리스를 기다리는 적용.** 러너 하나가 릴리스(수십 분) 동안 기다린다.
- **전체 계획 글을 로그·산출물에.** 공개 저장소의 공개 로그다(§6).

| 구분 | 내용 |
|---|---|
| 기본 기능 | GitHub Actions OIDC 와 환경의 배포 가지 규칙, AWS IAM OIDC 공급자·역할·권한 경계, `aws-actions/configure-aws-credentials`, OpenTofu S3 백엔드의 잠금, GitHub 의 값 가리기 |
| 임시 | 없음. 첫 `aws-ci` 적용만 SSO 로 한 번(§9) |
| 운영 | `infra/aws-ci`, 계약 `ci`, `scripts/deploy/aws-stack.py`, `tools/github/environments.json`, 워크플로 `aws-plan.yml`·`aws-apply.yml`, 런북 `aws-platform.md` |

## 덧붙임 (2026-12-02, W116b)

둘째 PR(#1812)의 첫 `aws-plan` 이 `startup_failure` 로 끝났다. `aws-actions/configure-aws-credentials` 의 핀이 `tools/github/selected-actions.json` 에는
있었지만 살아 있는 Actions 허용 목록에는 없었다. 그 설정은 관리자만 읽고 바꾸며 configurator 에는 부트스트랩 뒤에 그 파일을 다시 넣는 길이 없었다.
그런 run 은 PR 에 검사를 하나도 남기지 않는다. 결정은 그대로이고, 같은 종류(핀이 계약에만 있고 살아 있지 않다)를 이렇게 닫는다:
`configure-public-repository.sh selected-actions` 가 그 파일을 넣고 읽어 보며(관리자, 핀을 더하는 PR 의 병합 전), `scripts/ci/repository_drift.py` 가
매일 48시간 안에 시작하지 못한 run 을 알린다(ADR-0570 의 넷째 신호). 관리자 토큰을 CI 에 두어 저절로 넣는 길은 ADR-0570 이 기각한 그대로다.

## 덧붙임 (2026-12-02, W120)

`aws-apply` 의 잡은 적용할 릴리스의 커밋을 받아 그 스크립트와 계약을 돌리지만, 워크플로 파일은 GitHub 이 늘 main 의 것을 쓴다(`workflow_run`).
2026-12-02 03:13Z, #1829 가 워크플로에 새 플래그(`--github-output`)와 새 계약 키(`ci.canary`)를 쓰게 한 뒤, 그보다 먼저 병합된 9ceef878 의 릴리스가
늦게 끝나 그 run 이 9ceef878 을 적용했다. main 의 워크플로가 9ceef878 의 옛 스크립트에 그것을 물어 카나리아·dev 파일 잡이 실패했고, 그 뒤의
`lakekeeper-prod`·`platform` 이 건너뛰어 어떤 릴리스도 AWS 에 닿지 않았다. PR 의 CI 는 이것을 볼 수 없다(PR 안에서는 워크플로와 스크립트가 같다).
결정은 그대로이고, 같은 종류를 이렇게 닫는다: 첫 잡(`aws-stack.py target`)은 가장 새 릴리스가 돌고 있는 `aws-apply.yml` 과 다른 것을 가지면 아무것도
적용하지 않고 그 까닭을 쓴다. 이 워크플로를 릴리스의 변경 범위(`tools/ci/change-scope.json`)에 넣어, 그것을 바꾼 커밋이 자기 릴리스를 갖고 그 릴리스가
적용한다. 잡이 부르는 것은 늘 받은 릴리스의 것이므로 같은 일이 스크립트 사이에서는 생기지 않는다.

§5 의 "run 의 커밋이 가장 새 릴리스가 아니면 아무것도 적용하지 않는다" 는 이렇게 바뀐다(코디네이터 2026-12-02 W120): 모든 run 이 가장 새 릴리스를
적용한다. 그 run 을 띄운 릴리스 빌드가 어느 것이든, 어떻게 끝났든. 워크플로의 동시성 묶음은 기다리는 run 을 하나만 두고 새 run 이 그것을 갈아
치우므로, 자기 릴리스만 적용하는 run 은 적용해야 할 릴리스의 run 을 밀어내고 아무것도 하지 않을 수 있었다. 2026-12-02 02:42Z 실패한 빌드의 run 이
342ebf86 의 기다리던 run 을 밀어냈다(뒤의 9ceef878 이 덮었다). 이미 적용된 릴리스의 계획은 비어 있으므로 되풀이는 계획 시간만 든다. 시험:
`test_aws_stack_script.py` `TheReleaseAnApplyRunApplies`.

## 덧붙임 (2026-12-04, W128 L2)

W128 L2 는 Lakekeeper 의 Cognito principal 28개를 Secrets Manager 에서 SSM Parameter Store 로 옮긴다(비밀 하나 0.40 USD/월, 비용 정리).
그 매개변수와 그것을 암호화하는 고객 관리 KMS 키 하나를 CI 가 계획·적용하도록 두 역할을 이렇게 넓힌다. 결정은 그대로다.

- 계획 역할: `ssm:DescribeParameters`(자원 수준이 없는 호출), 그리고 `ssm:GetParameter`·`ssm:ListTagsForResource` 는 관리 이름(`ci.managed_names`)
  아래 매개변수만. provider 6.72.0 의 새로고침은 매개변수 값을 늘 복호화해 읽는다(`internal/service/ssm/parameter.go` read 의
  `findParameterByName(ctx, conn, d.Id(), true)`). 그 값은 상태에도 있으므로 §3 의 "일의 데이터를 읽지 않는다" 에 상태 객체와 같은 예외를 하나 더 둔다:
  상태가 이미 가진 값만. 복호화(`kms:Decrypt`)는 IAM 에 두지 않는다. 키 정책이 SSM 을 거칠 때만(`kms:ViaService`) 준다.
- 적용 역할: 관리 이름 아래 매개변수의 Put·Delete·태그. KMS 키는 프로젝트 태그(`project`)를 달고서만 만들고(`aws:RequestTag`), 그 태그를 단 키만
  관리한다(`aws:ResourceTag`: 정책·회전·삭제 예약·별칭·설명). 별칭은 관리 이름 아래만. 어떤 키의 암호 작업도 IAM 이 주지 않는다(키마다 제 정책이 준다).
  이 스택의 키(edge state)도 기본 태그로 같은 태그를 달므로 `local.ci_identity` 에 넣어 `NeverTheCiIdentity` 가 막는다.
- `ssm:*` 은 주지 않는다: SendCommand·StartSession 은 셸이다.
- 키 정책은 적용 역할이 쓰는 자원 정책이라, 다른 계정을 들이는 길(§4 의 공유 금지)을 PR 의 시험이 막는다: CI 가 적용하는 스택의 모든 키 정책은 계정 root 가
  관리만 하고(암호 작업 없음, IAM 위임 없음), 나머지 문장은 이 계정의 역할을 `aws:PrincipalArn`(ArnEquals)으로만, 서비스를 거칠 때만(`kms:ViaService`)
  들인다. KMS 의 잠금 검사를 끄는 호출(`kms:BypassPolicyLockoutSafetyCheck`)은 IAM 이 거부한다. 남는 위험: 태그 없는 다른 키에 프로젝트 태그를 달아
  관리할 수 있다. 2026-12-04 이 계정의 고객 관리 키는 edge state 키 하나뿐이고 그것은 거부 목록에 있다.
- 시험(ADR-0001): `test_aws_ci_identity.py` 의 `test_no_plan_action_returns_a_workload_s_data` 는 예외 둘을 문장(sid)까지 고정하고,
  `TheParametersAndTheirKey` 는 SSM 호출이 매개변수의 읽기·쓰기뿐임을, IAM 이 키의 암호 작업을 주지 않음을, 키는 태그를 달고서만 만들고 관리함을,
  이 스택의 키가 모두 `ci_identity` 에 있음을 지킨다.

## 덧붙임 (2026-12-04, W128 L2 둘째)

위 덧붙임(#1995)의 SSO 적용에서 apply 역할의 인라인 정책 하나가 10,835자로 IAM 의 한도(역할의 인라인 정책 모두 합쳐 10,240자)를 넘어 거부됐다
(plan 역할은 바뀌었고 apply 역할은 옛 정책 그대로라 CI 는 멀쩡했다). 결정은 그대로이고, 담는 꼴과 같은 종류를 이렇게 닫는다.

- 두 역할의 권한은 이 스택의 관리형 정책(경로 `/perfectory-ci/`, apply 역할은 손대지 못한다)으로 관심사마다 나눈다: `read`(계획이 읽는 것, 두 역할이
  함께), `services`(서비스와 상태 쓰기), `keys`(SSM 매개변수와 고객 관리 키), `identity`(경계 아래 역할·정책), `guards`(거부 전부; 거부는 어느
  정책에 있든 이긴다). 관리형 정책 하나는 6,144자까지, 역할 하나에 10개까지 붙는다. 2026-12-04 실측 1,585~2,415자, apply 역할에 5개.
- 같은 종류(렌더된 정책이 한도를 넘어 적용이 거부된다)를 `scripts/deploy/aws-stack.py` 의 `oversized` 가 닫는다: 모든 스택의 모든 계획(PR 의
  계획 포함)이 tofu 가 렌더한 정책 문서를 재어, 한도의 90 % 를 넘으면 계획을 실패시킨다 — IAM 관리형 6,144, 역할의 인라인 모두 합쳐 10,240,
  신뢰 2,048(IAM 은 공백을 세지 않는다), KMS 키 정책 32 KB, Secrets Manager 자원 정책 20 KB(보낸 그대로). 계획이 적용 전에는 모르는 문서는
  재지 못한다. 시험: `test_aws_stack_script.py` `APlanHoldsEveryPolicyUnderItsLimit`, `test_aws_ci_identity.py` 의 역할별 문장 모음(`role_statements`:
  붙은 관리형 정책들, 인라인 없음).

## 덧붙임 (2026-12-04, W128 L3)

W128 L3(비용 정리)는 태스크를 사설 서브넷에 두고 밖으로 나가는 길을 NAT 인스턴스(fck-nat 공식 모듈 `RaJiska/fck-nat/aws` v1.6.1: 한 대짜리 Auto Scaling
그룹, t4g.micro, EIP)로 한다. 그것을 CI 가 적용하도록 두 역할을 이렇게 넓힌다. 결정은 그대로다.

- 계획 역할: `autoscaling:Describe*`(EC2·IAM 의 읽기는 이미 있다).
- 적용 역할(`services`): 리전 조건 아래 `autoscaling:*`, 시작 템플릿 만들기·고치기·지우기, 고정 네트워크 인터페이스 만들기·지우기·속성 바꾸기,
  `ec2:RunInstances`·`TerminateInstances`(Auto Scaling 은 제 서비스 역할로 인스턴스를 띄우지만, 그룹을 만드는 이가 시작 템플릿으로 띄울 수 있는지 본다).
- 적용 역할(`identity`): 관리 이름 아래 인스턴스 프로필(`local.managed_instance_profiles`), 관리 역할을 `ec2.amazonaws.com` 에 넘기기(NAT 인스턴스의
  역할, 경계가 달린다), Auto Scaling 의 서비스 연결 역할 만들기(이 계정에 아직 없다, 2026-12-04 확인).
- 시험: IAM 쓰기의 자원은 관리 이름의 집합뿐이라는 가드에 인스턴스 프로필을 더하고, 역할이 믿는 서비스(`TRUSTED_SERVICES`)에 `ec2.amazonaws.com` 을 더한다.
  읽기 전용 계획 실측(2026-12-04): `services` 2,753·`identity` 2,992·`read` 2,374자(한도 6,144).

검토(2026-12-04, 자동 보안 검토 → 코디네이터)에 따라 위의 `RunTheNatInstance` 를 좁힌다. 그것은 리전 안의 `autoscaling:*` 와 `*` 위의 RunInstances·TerminateInstances·ENI
변경이라, 적용 역할이 계정의 어느 인스턴스든 끌 수 있었다.

- 관리형 정책 `nat` 를 따로 둔다(apply 역할에 여섯째): Auto Scaling 그룹은 관리 이름의 그룹 ARN 에서 provider 6.72.0 이 그 설정에 부르는 일곱 호출만;
  시작 템플릿·ENI 는 프로젝트 태그를 달고 만들 때(`aws:RequestTag`)와 그 태그를 단 동안(`aws:ResourceTag`)만; RunInstances 는 Auto Scaling 이 그룹을
  만들 때 호출자로 돌리는 dry run 에 맞춰 프로젝트 태그를 단 시작 템플릿에서만(`ec2:LaunchTemplate`), 그 템플릿이 만드는 것·프로젝트의 서브넷과 보안 그룹
  ·fck-nat 이 내는 이미지(`ec2:Owner`)에만. TerminateInstances·StopInstances 는 없다: 그룹이 제 인스턴스를 갈고 지운다.
- EC2 태그는 자원을 만들 때(`ec2:CreateAction`)나 이미 프로젝트 태그를 단 자원에서만 붙이고 뗀다: 위의 태그 조건을 남의 자원에 태그를 붙여 넘을 수 없다.
  2026-12-04 읽기 전용 확인: 스택이 만든 EC2 자원은 모두 그 태그를 단다(달지 않은 것은 기본 VPC 의 것과 ECS·RDS 가 다루는 ENI).
- 시험: 서비스 통째(`<서비스>:*`)는 리전 조건이 붙은 지금의 아홉 서비스만, 인스턴스를 끄거나 바꾸는 호출 없음, RunInstances 는 템플릿이나 태그 조건과 함께만,
  EC2 태그는 만들 때나 프로젝트 자원에서만. 읽기 전용 계획 실측: `nat` 2,791·`services` 2,605자.

## 덧붙임 (2026-12-05, W131): 적용 잡의 순서는 관문이 아니다

코디네이터 결정(2026-12-05): `platform` 은 `lakekeeper-prod` 뒤에 그 결과와 상관없이 돈다(`if: !cancelled()`). `after` 는 순서이지 관문이
아니다: 12-04 aws-apply 실패 여섯 번 중 다섯이 Lakekeeper 적용이었고 매번 platform 을 건너뛰었다(platform 은 Lakekeeper 스택에서 Terraform
으로 읽는 것이 없다). W109g 위험(새 레인이 제 카탈로그 슬롯보다 먼저 시작)은 실행 시점에서 닫는다: 준비되지 않은 적재 레인은 실패하지 않고
ready 검사를 실패로 남긴 채 기다리며, 그 검사가 실패해 있는 동안 계약 `collect.waiting_load_cron` 의 매 틱에 Dagster 가 다시 시작한다
(`definitions.waiting`: `any_checks_match(check_failed()).allow(...)` 와 `cron_tick_passed`, dagster 1.13.27 `check_operators.py` 확인). 나머지
`needs` 는 실제 의존이다: 카나리아가 prod 를 막고, 퇴역 rig 의 파일은 그 destroy 뒤에 지운다. 시험: `test_aws_ci_identity` (`after` 는
`!cancelled()`), `test_dagster_aws_collectors` (기다리는 적재는 성공으로 끝나고, 틱마다 다시 시작하며, 준비되면 멈춘다).

## 덧붙임 (2026-12-05, W131): 적용이 검증하는 것을 모든 계획이 검증한다

12-04·05 에 AWS 배포가 적용에서만 드러나는 일로 여섯 번쯤 멈췄고(역할의 인라인 정책 10,240 초과, CI 신원이 새로고침하는 키를 못 읽음, 카나리아가
옛 표 자리를 기대, 조정기가 이름·분할 필드를 거부, show/apply 에 변수 파일 누락, 옛 이미지의 조정기), 사건마다 가드가 하나씩 붙었다. 사건별
가드를 하나의 일반 단계로 접는다.

- **정책**: 모든 계획(PR 의 계획 역할, 적용 잡, 엣지 스택)이 렌더한 정책 문서를 적용 전에 검증한다(`scripts/deploy/aws-stack.py`). 문서는 종류
  목록 없이 모양으로 찾는다(`Statement` 를 가진 JSON 객체, 만들거나 바꾸는 자원의 어느 속성이든). 크기는 기존의 공개 한도(`oversized`), 문법·의미는
  IAM 자신의 검증기 Access Analyzer `ValidatePolicy` 로, ERROR 하나면 계획이 멈춘다(`invalid`). 이 API 는 문서만 받고 계정의 자원을 읽지 않는다
  (https://docs.aws.amazon.com/access-analyzer/latest/APIReference/API_ValidatePolicy.html, 검사 목록
  https://docs.aws.amazon.com/IAM/latest/UserGuide/access-analyzer-reference-policy-checks.html). 신뢰 정책은
  `AWS::IAM::AssumeRolePolicyDocument` 로 보낸다. 바뀌는 문서만 보낸다(언제나 부분); 호출은 SDK 의 adaptive 재시도.
  - 기각: Parliament(2025-04 이후 멈춤, 동작 목록이 낡고 지금 파이썬에서 `pkg_resources` 로 import 부터 실패), awslabs
    `tf-policy-validator` 0.0.9(같은 ValidatePolicy 를 부르나 OpenTofu 계획의 `identity` 필드·변경 없는 계획의 참조 해석에서 멈춤, 고친 main 은
    미출시), 모의 공급자 계획(`tofu test` 의 `mock_provider` 는 `aws_iam_policy_document` 까지 흉내 내 문서가 임의 문자열이 된다).
  - 권한: 계획·적용 역할이 함께 쓰는 읽기 정책과 엣지 역할에 `access-analyzer:ValidatePolicy`(W131 PR-a, SSO 적용). 그 PR 이 운영 정책의 없는 동작
    `cloudfront:CreateDistributionWithTags` 도 지웠다(2026-12-05 읽기 전용 실측의 ERROR `INVALID_ACTION`). 실측: platform 정책 273 개 ERROR 0.
- **조정기**: 생성된 선언 전체에 조정기의 `validate()`(이름·네임스페이스·권한·표마다의 레이아웃)를 돌리는 Rust 시험이 일반 단계다(#1952). 그것이
  덮는 사건 시험(bucket 분할 표 하나)을 지운다.
- **변수 파일**: 모든 tofu 명령은 `tofu_args` 하나가 만들고, AST 시험이 모든 호출이 변수를 넘기는지 본다. 그것이 덮는 사건 시험 셋을 지운다.
- **KMS 키 정책 크기**: 손으로 렌더하던 시험을 지운다. 레인 수만큼 자라지 않게 하는 구조 시험이 남고, 문서를 아는 계획은 모두 크기를 잰다.
- 남는 것: CI 신원의 거부가 새로고침 읽기를 남기는지(#2012 시험, ValidatePolicy 로는 역할 사이의 포함을 볼 수 없다), 카나리아(실제 R2 비밀이
  있어야 돌아 공개 PR CI 에 넣을 수 없다).

## 덧붙임 (2026-12-05, W132): §1 은 ADR-0640 이 대체한다

`infra/aws-ci` 를 바꾸는 병합마다 SSO 적용을 기다리느라 12-04·05 에 배포가 여섯 번 넘게 멈췄다. ADR-0640 이 CI 의 신원을 두 층으로 나눈다.
0층 `infra/aws-ci-root` 에는 OIDC 공급자, CI 역할과 그 신뢰, 천장, 일 경계, IAM 파이프라인 역할, edge 키, 카나리아 칸이 들고, SSO 만 적용한다.
1층 `infra/aws-ci` 에는 CI 역할의 정책만 들고, CI 가 천장 아래에서 적용한다. 그래서 §1 의 "적용 역할은 이 스택이 만든 것에 읽기 말고는 아무것도 못 한다" 는
0층에 대해서만 참이다. 1층은 IAM 파이프라인 역할만 쓰고, 그 끝은 천장이다. 나머지 결정(§2~§9)은 그대로다.

## 덧붙임 (2026-12-09, W133): 계획 역할의 읽기는 AWS ReadOnlyAccess 와 고정층의 바닥이다

- **무슨 일**: 고정층(infra/aws-ci-root)이 AI 노드 문서를 만든 뒤, 계획 역할이 `ssm:DescribeDocument`·`GetDocument`·`DescribeDocumentPermission` 을 못 읽어 모든 ci-root 계획이 실패했다. 큐에 있던 aws-apply 가 옛 1층을 적용하고 자체 점검에서 같은 읽기로 실패해 `perfectory-ci-read` 를 12-05 판으로 되돌렸다(코디네이터 재적용, #2104). 원인 부류: 계획 역할의 읽기가 손으로 쓴 행동 목록이라, 새 자원 종류마다 모든 계획이 깨질 수 있다.
- **결정**(코디네이터 2026-12-09): 계획·적용 역할은 AWS 관리형 `ReadOnlyAccess` 로 읽고, 고정층의 정책 `perfectory-ci-root-reads`(infra/aws-ci-root reads.tf)가 그 아래 바닥을 깐다. 바닥은 계약 `ci.read_only` 의 `data_reads` 를 어디서나 거부한다. `data_reads` 는 `ReadOnlyAccess` v192 가 주는 행동 전부(와일드카드는 AWS 서비스 참조 servicereference.us-east-1.amazonaws.com 로 펼친 7,313개) 가운데 `data_read_patterns` 에 걸리는 것에서 검토로 데이터 아님을 확인한 `reviewed_not_data` 를 뺀 123개다(코드커밋 `GitPull`·OpenSearch `ESHttpGet`·`kinesisvideo:GetMedia`·`iot:GetThingShadow`·`s3tables:GetTableData`·`ecr:GetAuthorizationToken`·`ec2messages:GetMessages`·객체의 옛 판 읽기 등). 객체 현재 판 읽기(`objects`)는 상태 버킷 밖에서, 파라미터 읽기(`parameters`)는 관리 이름 밖에서 거부한다. `ReadOnlyAccess` 에 없는 계획 호출(`beyond`: 임시 자원 `aws_secretsmanager_random_password` 의 `GetRandomPassword`)만 같은 정책이 허용한다. 1층의 손 목록(plan.tf, 정책 `perfectory-ci-read`)은 고정층이 SSO 로 적용된 뒤 다음 PR 에서 지운다(코디네이터: 병합 안 된 코드는 적용하지 않는다; 1층이 먼저 지우면 계획 역할이 읽기를 잃고 자체 점검이 되돌린다). 고정층이 6bdb26f52 로 적용된 뒤 지웠다(#2118): 손 목록의 읽기 708개(와일드카드를 서비스 참조로 펼침)는 모두 `ReadOnlyAccess`·바닥·지킴 정책·천장 아래에서 그대로 허용된다(`simulate-custom-policy`, 2026-12-09).
- **왜 고정층인가**: IAM 파이프라인 역할은 CI 자신의 정책만 붙인다(AttachOnlyTheCisOwnPolicies). AWS 관리형 정책을 1층이 붙이게 열면 그 조건이 넓어진다. 바닥 정책은 고정층 경로라 IAM 파이프라인이 떼지 못한다(NeverDetachTheFixedLayersPolicies). 붙는 관리형 정책 수: 두 PR 사이 계획 4·적용 10(한도 10), 손 목록을 지운 뒤 계획 3·적용 9.
- **판 바뀜**: AWS 는 `ReadOnlyAccess` 의 판을 올리고, 이미 있는 와일드카드(`logs:Get*`) 아래로 행동을 더한다. 계획은 어느 쪽도 보지 않는다(판 고정은 갱신마다 모든 PR 을 깨므로 닫으려는 부류 그 자체). 대신 야간 워크플로 read-only-access.yml 의 잡 `ReadOnlyAccess against the contract`(scripts/ci/read_only_drift.py, 경보 역할이 `iam:GetPolicy`·`GetPolicyVersion` 을 그 정책에만)가 살아 있는 기본 판을 같은 서비스 참조로 펼쳐, 패턴에 걸리는데 바닥도 검토 목록도 갖지 않은 행동이 있을 때만 실패하고 Slack #alerts 에 변화마다 한 번 알린다(ci_alert.py). 참조에 없는 서비스의 와일드카드는 동사가 `data_read_verbs` 일 수 있으면 이름을 댄다. 그 밖의 판 바뀜은 notice, 계약 고침은 검토 PR 이다.
- **크기**: 바닥 정책 약 4,156자(한도 6,144·여유 90% 5,529). 넘치면 두 번째 바닥 정책으로 나눈다(적용 역할 9/10).
- **남는 틈**: 패턴이 못 알아보는 이름의 데이터 읽기. 패턴은 검토로 넓힌다.

## 2026-12-15 덧붙임: 병합 대기열도 계획한다 (W136)

- **사고**: #2368(W136)과 #2381(W141)이 각자 PR 계획에선 CI 적용 역할의 `services` 정책을 90% 밑으로 두었는데, 둘이 함께 main 에 들어가자 5,791/6,144 가 되어 aws-apply 가 12-12 01:36Z 부터 사흘 빨강이었다. #2381 의 계획은 00:23Z, #2368 병합은 00:52Z, #2381 병합은 01:25Z — PR 계획은 열린 때의 main 위에서 만들어지고, 대기열은 계획 역할이 없어 `validate` 만 했다.
- **결정**: 계획 역할이 병합 대기열의 실행도 믿는다(`infra/aws-ci-root/roles.tf` 두 번째 문장, 주체 `<repo>:ref:refs/heads/gh-readonly-queue/main/*`, 계약 `ci.plan.merge_queue_ref`). 대기열은 PR 을 들어갈 main 위에서 계획하고, 크기·IAM 검증·잡혀 있는 것 지우기 검사가 거기서 막는다. 같은 저장소 PR 이 이미 이 역할로 돌리는 코드와 같고, 역할은 읽기만 한다.
- **순서**: 이 믿음(고정층, SSO 적용)이 먼저, 워크플로가 대기열에서 역할을 쓰는 것은 그 적용 뒤 다음 PR — 거꾸로면 모든 대기열 항목이 역할을 못 얻어 막힌다.

## 덧붙임 (2026-12-16, W142b): 래퍼 둘레의 오픈소스 도구 조사 — 하나만 들인다

- **들인다: Renovate 의 terraform 관리자.** 프로바이더(AWS·Cloudflare·archive·cloudinit·zitadel)와 모듈(fck-nat) 판은 스택마다 정확히 적혀 있고 `.terraform.lock.hcl` 11개에 해시가 있다. 이제까지는 사람이 올렸다(`enabledManagers` 에 terraform 이 없었다). 이제 Renovate 가 판과 잠금 해시를 한 가지에서 함께 올린다. patch 는 자동 병합, minor 는 초안이다. 레지스트리는 잠금 파일이 적는 `registry.opentofu.org` 이다. `required_version` 은 이 관리자가 건드리지 않는다. 그것은 opentofu 이미지의 판이고, 이미지와 같은 가지에서 사용자 정의 관리자가 올린다.
- **들이지 않는다** (2026-12-16 조사, 판은 그날 최신). 다시 조사하지 않도록 이유를 남긴다.
  - **Terragrunt** v1.2.4: 스택 순서는 이미 GitHub 잡의 `needs:` 이고, 출력 넘기기는 AWS 에서 다시 읽는다. 커밋 고정, 계획 정책 검사(크기·IAM 검증·잡힌 것 지우기), 되돌리기, 스냅숏, 남은 잠금, 알림은 Terragrunt 가 하지 않는다. 래퍼의 약 10% 를 지우려고 HCL 층 11개를 더하는 셈이다.
  - **Atlantis** v0.50.0 / **Digger** v0.6.157: 병합 전에 PR 에서 적용하는 모델이다. 우리는 main 의 릴리스 빌드 뒤에 병합 대기열을 지나 적용한다. Atlantis 는 상주 서버(돈), Digger 는 오케스트레이터와 DynamoDB·S3 잠금이 든다. 지울 수 있는 것은 PR 계획 댓글 약 200줄뿐이다.
  - **tflint** v0.66.0: 모든 PR 이 모든 스택을 계획하고 `tofu validate` 를 돈다. IAM 정책의 유효성은 Access Analyzer 가 본다(계획 검사 `invalid`). 막아 본 사고가 없는 새 검사다.
  - **trivy** v0.77.0 / **checkov** 3.4.15: 일반 규칙이다. 우리 규칙(CI 천장, NeverTheCiIdentity, 권한 경계)은 계정에 맞춘 것이라 그대로 남는다. 지우는 것은 없고 발견 목록만 는다.
  - **conftest** v0.71.1: 이미 쓴다(compose·워크플로·lefthook). 스택을 읽는 Python 시험 약 30개(약 3,000줄)를 Rego 로 옮겨도 막는 결함이 늘지 않는다. 그 시험들은 계약·스크립트도 언어를 건너 함께 본다.
  - **infracost** v0.10.54: 사장 결정(2026-12-16) "필요 없다". 손 규칙 "새 AWS 자원은 월 비용을 먼저"를 PR 댓글로 바꿀 수는 있다. 그러나 외부 계정과 API 열쇠가 들고(`INFRACOST_API_KEY`, 가격 API 는 호스팅), Cloudflare 는 계산하지 못한다.
