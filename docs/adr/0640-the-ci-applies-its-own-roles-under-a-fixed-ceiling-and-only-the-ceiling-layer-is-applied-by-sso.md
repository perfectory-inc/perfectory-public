# ADR 0640: CI 는 제 역할을 사람이 정한 고정 천장 아래에서 스스로 적용한다 — SSO 로만 적용하는 것은 천장의 층 하나다

- Status: Accepted (코디네이터 결정 2026-12-05, W132 의 설계와 물음 D1~D6)
- Date: 2026-12-05
- 대체: [ADR-0627](./0627-the-aws-stacks-are-applied-from-main-by-github-oidc-roles-under-a-permissions-boundary-and-the-ci-identity-is-applied-only-by-sso.md)
  §1("CI 의 신원은 스택 하나이고, 그 스택은 SSO 로만 적용한다")과 그 기각한 대안 "CI 가 제 신원 스택도 적용". 나머지는 그대로다.

## Context

**사장의 아픔(2026-12-04·05, 되풀이).** `infra/aws-ci` 를 바꾸는 병합은 모두 사장의 SSO 로그인과 코디네이터의 노트북 적용을 기다린다.
그 사이 aws-apply 의 "Check the CI identity needs no SSO apply" 잡이 실패하고, 새 권한이 필요한 스택의 적용은 권한 부족으로 실패한다.
사장은 하루에 여러 번 로그인했다.

**잰 것(2026-12-05).**

| 항목 | 값 | 출처 |
|---|---|---|
| 12-02~05 의 `infra/aws-ci`·`infra/cdn/apply-policy.json` 변경 | 12건(12-04 하루 8건). 모두 SSO 적용이 필요했다 | `git log origin/main` |
| 그중 데이터를 품는 자원(키·비밀)의 첫 생성이나 일 경계를 바꾼 것 | 3건: f5893ff20(카나리아 칸 입양), bd2d0814d(edge 키 생성), 6e12e599e(일 경계의 백업 복사 거부) | 커밋을 아래 두 층에 대어 봄 |
| 조직의 SCP | 꺼져 있다. 루트 `r-xvlk` 의 PolicyTypes 가 비어 있고 붙은 SCP 가 없다 | 읽기 전용 CLI |
| 이 계정의 비상 신원 | `OrganizationAccountAccessRole`, `AWSReservedSSO_AdministratorAccess_*` | 읽기 전용 CLI |

**대기업·오픈소스는 어떻게 하나(읽은 문서).**

- AWS IAM 안내서 "Permissions boundaries for IAM entities"(https://docs.aws.amazon.com/IAM/latest/UserGuide/access_policies_boundaries.html):
  역할 만들기를 맡길 때의 꼴은 예시 경계 `DelegatedUserBoundary` 다. 문장 셋으로 이루어진다.
  - `CreateOrChangeOnlyWithBoundary`: `iam:PermissionsBoundary` 가 정해진 경계일 때만 만들고 바꾼다.
  - `NoBoundaryPolicyEdit`: 경계 정책 자신의 판을 만들거나 지우거나 바꾸지 못한다.
  - `NoBoundaryUserDelete`: 경계를 지우지 못한다.

  "The effective permissions are the intersection of both policy types."
- AWS 공식 SCP 예시(https://github.com/aws-samples/service-control-policy-examples).
  - `Deny-modifications-to-specific-IAM-roles.json`: 보호 역할의 쓰기와 신뢰 바꾸기를 거부한다. 특권 역할 하나만 `ArnNotLike aws:PrincipalARN` 으로 예외다.
  - `Deny-unwarranted-IAM-federations-creation-modification.json`: OIDC 공급자를 바꾸지 못한다.
- AWS CDK 의 부트스트랩(https://docs.aws.amazon.com/cdk/v2/guide/customize-permissions-boundaries.html): 관리자가 부트스트랩에서 경계를 걸면,
  배포가 쓰는 역할에 그 경계가 붙는다. 드물게 바뀌는 부트스트랩과 파이프라인이 적용하는 앱 스택을 나누는 꼴이다.
- SCP 문서(https://docs.aws.amazon.com/organizations/latest/userguide/orgs_manage_policies_scps.html):
  - SCP 는 관리 계정에 미치지 않고, 서비스 연결 역할에도 미치지 않는다.
  - 루트에서 켜면 `FullAWSAccess` 가 루트 안의 모든 개체에 붙는다.

## Decision

### 1. CI 의 신원은 두 층이다

| | 0층 `infra/aws-ci-root`(계약 `ci.root`) | 1층 `infra/aws-ci` |
|---|---|---|
| 적용 | SSO 프로필(사람)만 | CI. 지금은 SSO 이고, 둘째 PR 부터 IAM 파이프라인 역할 |
| 담는 것 | GitHub OIDC 공급자, IAM 파이프라인 역할 `perfectory-ci-iam`(`ci.iam`), 천장 `perfectory-ci-ceiling`(`ci.ceiling`), 일 경계 `perfectory-ci-workload-boundary`(이름 그대로), edge state KMS 키와 별칭, 카나리아 칸과 그 정책 | plan·apply·cloudflare·alarm·canary 역할, 그 관리형·인라인 정책. **IAM 역할과 정책만**이다 |
| IAM 경로 | `/perfectory-ci-root/`. 일 경계는 옛 경로와 이름 그대로 두고, 전체 ARN 으로 막는다 | `/perfectory-ci/` |
| 상태 키 | `aws-ci-root/terraform.tfstate` | `aws-ci/terraform.tfstate` |

`role/perfectory-ci/*` 라는 허락은 `role/perfectory-ci-root/...` 와 맞지 않는다. 경로 뒤의 슬래시가 이름의 끝을 고정하기 때문이다.
그래서 1층에 주는 IAM 쓰기는 꼴만으로 0층을 비켜 간다.
옮기는 자원 여섯(공급자, 일 경계, 키, 별칭, 칸, 칸의 정책)은 0층의 `import` 가 그대로 데려오고, 1층의 `removed { lifecycle { destroy = false } }` 가
1층 상태에서 놓아준다(OpenTofu 문서 "import", "Removing Resources"). 이 둘은 적용된 뒤 아무것도 하지 않는다.

### 2. 천장: CI 가 제게 줄 수 있는 최대 (D1: 권한 경계만)

1층의 모든 역할과 IAM 파이프라인 역할이 천장을 경계로 단다. 천장은 `*` 를 허락하고, 아래를 거부한다.

- `NeverTheRootsIdentity`: 0층의 역할·정책, 일 경계, OIDC 공급자. 읽기(`iam:Get*`·`List*`) 말고는 모두 거부한다. 넘기기와 맡기도 막힌다.
  AWS 의 `NoBoundaryPolicyEdit` 를 층 전체로 넓힌 것이다.
- `NeverTheRootsKey`: edge 키와 별칭은 읽기와 암·복호화만 남긴다. 관리, 키 정책 바꾸기, 삭제 예약은 거부한다.
- `NeverTheRootsSlot`: 카나리아 칸은 메타데이터와 값 읽기만 남긴다. 값을 읽는 것은 칸의 정책이 카나리아 역할에만 허락한다.
- `NeverTheRootsState`: 0층 상태는 `s3:GetObject` 만 남긴다.
- `RolesOnlyUnderABoundary`: 역할을 만들거나 그 정책을 바꾸는 것은 `iam:PermissionsBoundary` 가 천장이나 일 경계일 때만이다.
  경계가 없는 요청은 그 키가 없으므로 `StringNotEquals` 가 참이 되어 거부된다.
- `IamWritesOnlyOnTheManagedNames`: IAM 쓰기는 CI 의 이름(`/perfectory-ci/`), 계약 `managed_names`, 서비스 연결 역할에서만 된다.
- `NeverLiftABoundaryOrMakeAUserOrAKey`, `NeverATrustChangeOrTheOrganization`(`iam:UpdateAssumeRolePolicy`, `account:*`, `organizations:*`),
  `NeverTheStateBucketSettings`.

적용 역할의 거부 가운데 굵은 셋(경계 걷기·사용자·키, 조직, 상태 버킷의 설정)은 천장으로 옮긴다. 고운 거부는 1층 `guards` 에 남는다.
병합이 그것을 느슨하게 할 수는 있지만 천장을 넘지는 못한다.

**닿는 끝은 넓어지지 않는다.** 지금도 적용 역할은 일 경계 아래 역할로 태스크를 띄울 수 있다. 그래서 이미 "IAM·조직·상태·CI 신원 말고 전부" 에 닿는다(ADR-0627 §4 의 정직한 한계).
천장은 그 끝에 이름을 붙여 고정한다. 바뀌는 것은 CI 의 허락 쪽을 누가 쓰느냐 하나다.

SCP 는 쓰지 않는다. SCP 를 쓰려면 관리 계정에서 SCP 종류를 켜야 하는데, 그러면 `FullAWSAccess` 가 모든 계정에 붙는다(옛 공짱 운영 계정 포함).
그 계정들은 건드리지 않는다. SCP 로 0층을 지키는 것(AWS 예시 그대로, 예외는 비상 역할 둘)은 사장이 승인할 때의 나중 강화로 남긴다.

### 3. IAM 파이프라인 역할 `perfectory-ci-iam` (D3: 따로 둔 환경)

- 신뢰: `<불변 주체>:environment:aws-ci-iam` 하나만 믿는다. 그 환경은 main 만 들어갈 수 있고, 검토자도 대기도 없고, 관리자도 우회하지 못한다
  (`tools/github/environments.json`, 작업자 gh 가 `configure-public-repository.sh environments` 로 적용).
- 정책(0층에 있어 사람만 고친다):
  - `role/perfectory-ci/*` 역할은 천장을 달 때만 만들고 그 정책을 바꾼다(AWS 의 `CreateOrChangeOnlyWithBoundary`). 지우기와 태그는 된다.
  - `policy/perfectory-ci/*` 정책의 판과 태그를 다룬다. 붙이는 정책도 그 이름 아래 것만이다(`iam:PolicyARN`).
  - 상태는 `aws-ci/` 만 쓰고, `aws-ci-root/` 는 읽기만 한다.
  - 읽기와 `access-analyzer:ValidatePolicy` 를 허락한다.
  - 0층, `iam:PassRole`, 신뢰 바꾸기, 맡기를 거부한다. 다른 서비스의 쓰기는 하나도 없다.
- 적용 역할과 나누는 까닭:
  - 적용 잡은 서드파티 공급자와 모듈을 몇 시간 돌리고, 그 잡의 어떤 코드든 잡의 토큰을 받는다. 그 주체(`environment:aws-platform-prod`)를 이 역할은 믿지 않는다.
  - 이 역할은 0층이므로, CI 가 적용하는 어떤 바뀜도 그것을 고치지 못한다. 1층이 무엇으로 망가지든 고치는 길은 살아 있다.

### 4. 흐름

- **첫째 PR(이 ADR)**: 0층을 만들고, 1층의 모든 역할에 천장을 단다. 계획 역할은 0층 상태를 읽고, IAM 파이프라인의 환경도 믿는다(§5 의 자가 확인용).
  그다음 **마지막 SSO 세션 하나**에서 코디네이터가 `aws-stack.py apply ci-root`, 그다음 `apply ci` 를 한다. 작업자 gh 는 환경 `aws-ci-iam` 을 만든다.
- **둘째 PR**: aws-apply 의 `ci-identity` 확인 잡이 `ci` 적용 잡이 된다. 그 잡은 `aws-ci-iam` 에서 IAM 파이프라인 역할을 맡고, 첫째로 돈다.
  Lakekeeper 와 platform 은 그 뒤에 `!cancelled()` 로 돈다(순서이지 관문이 아니다, ADR-0627 의 W131 덧붙임).
  0층은 같은 run 에서 `--require-no-changes` 로 계획만 하고, 비어 있지 않으면 알리기만 한다. 아무것도 막지 않는다.
  PR 의 계획(`aws-plan.yml`)은 0층도 계획한다. 그때부터 `ci` 에는 SSO 가 없다.

### 5. 실패와 되돌리기 (D4)

- `ci` 를 적용해 무언가 바뀐 run 에서는, 그 잡이 계획 역할로 모든 스택을 계획한다(`plan_every_stack`).
  실패하면 직전 `infra/aws-ci` 변경 전 커밋의 스택을 다시 적용하고 Slack 으로 알린다. 그래서 계획 역할을 망가뜨린 병합이 모든 PR 의 `required/aws` 를 막지 못한다.
- 적용 역할을 망가뜨린 병합은 그 run 의 다른 스택이 드러낸다. 되돌림 PR 이 다음 릴리스에서 IAM 파이프라인 역할로 적용된다. 사람은 없다.
- 0층이 망가지면(사람의 SSO 실수) 비상 경로(`OrganizationAccountAccessRole`, SSO 관리자)뿐이다.

### 6. 신뢰는 만들 때만 (D5)

천장과 두 역할이 `iam:UpdateAssumeRolePolicy` 를 거부한다. CI 역할의 신뢰를 바꾸려면 새 이름의 역할을 쓰거나 SSO 를 쓴다.
PR 의 시험이 모든 신뢰를 이 저장소의 주체와 main 전용 환경으로 묶는다. 계정 밖에 열린 것을 알리는 IAM Access Analyzer 외부 접근 분석기(무료)는 따로 PR 로 낸다.

### 7. 지키는 시험 (ADR-0001)

`orchestration/tests/test_aws_ci_identity.py` 가 아래를 지킨다.

- `TheFixedLayer`: 1층의 모든 역할과 IAM 파이프라인 역할이 천장을 단다. 1층은 IAM 역할과 정책만 만든다.
  0층이 만드는 모든 종류를 천장의 문장 하나가 거부하고, 새 종류는 시험이 멈춘다.
  천장은 읽기와 정해진 쓰임 말고는 모두 거부하고, 경계 없는 역할과 이름 밖 IAM 을 거부한다.
- `TheIamPipelineRole`: CI 의 이름과 그 상태 말고는 쓰지 않고, 역할은 천장과 함께만 다루고, 0층·넘기기·신뢰·맡기를 거부하고,
  두 층의 계획이 새로고침하는 것을 읽는다.
- 신뢰 시험: 계획 역할은 PR 과 IAM 파이프라인의 환경을, IAM 파이프라인 역할은 제 환경만 믿고, 그 환경은 main 전용이다.

막는 사고는 둘이다.

- 2026-12-04·05 에 SSO 적용을 기다리느라 배포가 여섯 번 넘게 멈췄다.
- ADR-0627 이 걱정한 "병합된 PR 하나가 제 역할을 넓히고 경계를 걷어 낸다" 는 일이다. 이제는 천장까지만 넓힐 수 있고, 천장은 걷어 내지 못한다.

`test_aws_stack_script.py` 는 CI 가 SSO 스택(`ci-root`)을 적용하지 않음을 지킨다.

## Consequences

- 평소에 `infra/aws-ci` 를 바꿀 때 SSO 가 없다(둘째 PR 부터). 12-02~05 의 12건에 대어 보면 9건이 자동이 되고, 3건(데이터를 품는 자원의 첫 생성 2, 일 경계 1)만 SSO 다.
- 비용은 0 USD 다. IAM 역할·정책·경계는 무료다. aws-apply 의 run 마다 `ci` 잡이 몇 분(대개 빈 계획) 돌고, `ci` 가 바뀐 run 에만 자가 확인 계획이 더 돈다.
  공개 저장소의 표준 러너도 무료다.
- 정직하게 적는 한계: 병합된 바뀜은 CI 역할에 천장 안의 무엇이든 줄 수 있다. 예를 들어 1층 `guards` 의 비밀 값 거부를 걷어 낼 수 있다. 그것을 정하는 것은 병합(리뷰와 대기열)이다.
  지금 적용 역할이 태스크로 닿는 끝과 같다.
- `ci-stack-policy-change-needs-sso-apply` 부류(#1906)는 둘째 PR 부터 닫힌다.

| 구분 | 내용 |
|---|---|
| 기본 기능 | IAM 권한 경계와 `iam:PermissionsBoundary`·`iam:PolicyARN` 조건, GitHub OIDC 의 환경 주체와 배포 가지 규칙, OpenTofu `import`·`removed` 블록 |
| 임시 | 1층의 `removed` 블록과 0층의 `import` 블록(적용 뒤 아무것도 안 함, 둘째 PR 에서 지운다). 둘째 PR 전까지 `ci` 는 SSO 로 적용 |
| 운영 | `infra/aws-ci-root`, `infra/aws-ci`, 계약 `ci.root`·`ci.ceiling`·`ci.iam`·`ci.sharing`, 환경 `aws-ci-iam`, `scripts/deploy/aws-stack.py`, 런북 `aws-platform.md` |

## 기각한 대안

- **SCP 천장.** 관리 계정에 써야 하고, `FullAWSAccess` 가 모든 계정에 붙는다. 경계로 충분하다(D1). 나중의 강화로 남긴다.
- **적용 역할이 `ci` 도 적용.** 서드파티 공급자를 몇 시간 돌리는 잡의 토큰이 CI 의 권한을 쓰게 된다. 또 고치는 역할이 고쳐지는 역할과 같아진다.
- **환경에 사람 검토자.** 사장의 단계가 다시 생긴다. 승인은 병합 대기열이다.
- **edge 키와 카나리아 칸을 1층에.** SSO 가 3건에서 1건으로 줄지만, IAM 파이프라인 역할이 키 정책(자원 정책)을 쓰게 된다(D2).
- **신뢰 바꾸기를 파이프라인에.** IAM 에는 신뢰 정책의 내용을 보는 조건 키가 없다. 만들 때만 정하고, 시험이 그 꼴을 지킨다(D5).
