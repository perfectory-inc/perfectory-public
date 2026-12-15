# ADR 0640: CI 는 제 역할의 권한을 사람이 정한 고정 천장 아래에서 스스로 적용한다 — 역할과 천장의 층만 SSO 로 적용한다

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
| 그중 역할·키·칸을 새로 두거나 일 경계를 바꾼 것 | 3건: f5893ff20(카나리아 역할과 칸), bd2d0814d(엣지·경보 역할과 edge 키), 6e12e599e(일 경계의 백업 복사 거부). 나머지 9건은 역할의 권한만 바꿨다 | 커밋을 아래 두 층에 대어 봄 |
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
- IAM 의 관리형 정책 한도는 6,144자다. 권한 경계도 관리형 정책이므로 천장 하나가 그 안에 들어야 한다.

## Decision

### 1. CI 의 신원은 두 층이다: 누가 맡나는 0층, 무엇을 하나는 1층

| | 0층 `infra/aws-ci-root`(계약 `ci.root`) | 1층 `infra/aws-ci` |
|---|---|---|
| 적용 | SSO 프로필(사람)만 | CI. 지금은 SSO 이고, 둘째 PR 부터 IAM 파이프라인 역할 |
| 담는 것 | GitHub OIDC 공급자, **CI 역할 다섯(plan·apply·cloudflare·alarm·canary)과 그 신뢰·세션·경계**, IAM 파이프라인 역할 `perfectory-ci-iam`(`ci.iam`), 천장 `perfectory-ci-ceiling`(`ci.ceiling`), 일 경계 `perfectory-ci-workload-boundary`(이름 그대로), edge state KMS 키와 별칭, 카나리아 칸과 그 정책 | CI 역할의 **정책만**: 관리형 정책과 그 붙이기, 인라인 정책. 역할은 이름으로 가리킨다 |
| IAM 경로 | `/perfectory-ci-root/`(IAM 파이프라인 역할·천장·그 정책). CI 역할은 `/perfectory-ci/` 그대로, 일 경계는 옛 이름 그대로 | `/perfectory-ci/` |
| 상태 키 | `aws-ci-root/terraform.tfstate` | `aws-ci/terraform.tfstate` |

`role/perfectory-ci/*` 라는 허락은 `role/perfectory-ci-root/...` 와 맞지 않는다. 경로 뒤의 슬래시가 이름의 끝을 고정하기 때문이다.
옮기는 자원 열하나(공급자, 일 경계, 키, 별칭, 칸, 칸의 정책, 역할 다섯)는 0층의 `import` 가 그대로 데려오고, 1층의 `removed { lifecycle { destroy = false } }` 가
1층 상태에서 놓아준다(OpenTofu 문서 "import", "Removing Resources"). 이 둘은 적용된 뒤 아무것도 하지 않는다.

CI 역할 자체를 0층에 두는 까닭은 신뢰다. IAM 에는 신뢰 정책의 내용을 보는 조건 키가 없다.
그래서 역할을 만들 수 있는 파이프라인은 병합 하나로 천장만큼의 권한을 가진 역할을 계정 밖에 열 수 있다(2026-12-05 PR-1 의 자동 보안 검토가 짚었다).
역할이 0층에 있으면 누가 CI 역할을 맡나는 사람만 바꾸고, 파이프라인은 그 역할들이 무엇을 하나만 바꾼다.

### 2. 천장: CI 가 제게 줄 수 있는 최대 (D1: 권한 경계만)

CI 역할 다섯과 IAM 파이프라인 역할이 천장을 경계로 단다. 천장은 `*` 를 허락하고, CI 역할이 무엇을 받든 지켜야 할 거부를 모두 담는다.

- `NeverTheRoot`: 0층 전부(역할·정책, 일 경계, OIDC 공급자, edge 키와 별칭, 카나리아 칸, 0층 상태)에서 읽기와 쓰임(키의 암·복호화, 칸 값 읽기, 상태 읽기) 말고는 모두 거부한다.
  AWS 의 `NoBoundaryPolicyEdit` 를 층 전체로 넓힌 것이다.
- `NeverTheCiRolesThemselves`: CI 역할을 만들기·지우기·넘기기·경계 바꾸기·태그·고치기를 거부한다.
- `OnlyTheIamPipelineChangesTheCi`: CI 의 정책과 1층 상태는 IAM 파이프라인 역할(`aws:PrincipalArn`)만 쓴다.
- `CiRolesOnlyUnderTheCeiling`, `OtherRolesOnlyUnderTheWorkloadBoundary`: 역할의 정책은 그 역할이 제 경계를 단 동안만 바뀐다.
  CI 역할은 천장, 다른 역할은 일 경계다. 새로 만드는 것은 일 경계를 단 다른 역할뿐이다. 경계가 없는 요청은 그 키가 없어 `StringNotEquals` 가 참이 되므로 거부된다.
- `IamWritesOnlyOnTheManagedNames`: IAM 쓰기는 CI 의 이름, 계약 `managed_names` 아래의 역할(`<이름>-…`, run 경로 `/<이름>/`)·정책·인스턴스 프로필, 서비스 연결 역할에서만 된다.
  그 이름의 사용자·그룹·신원 공급자는 들지 않는다(두 번째 자동 보안 검토가 짚었다).
- `NeverLiftABoundaryOrMakeAUserOrAKey`, `NeverATrustChangeOrTheOrganization`(`iam:UpdateAssumeRolePolicy`·`account:*`·`organizations:*`),
  `NeverTheStateBucketSettings`.
- `NoSharing`(계약 `ci.sharing`, 일 경계와 같은 목록), `SecretPoliciesBlockPublicAccess`(`BoolIfExists`: 값이 없거나 false 면 거부),
  `NoKeyPolicyLockoutBypass`, `NoWorkloadData`(비밀 값과 태스크 안의 셸. 카나리아 칸만 예외이고, 그 칸의 정책이 카나리아 역할만 들인다).

적용 역할이 따로 지니던 거부는 `NeverATrustOrAnAssume` 하나만 남고 모두 천장으로 올라간다. 그래서 1층의 어떤 병합도 그것들을 걷어 내지 못한다.
천장은 렌더해서 5,426자(한도 6,144자의 88 %)이고, 계획마다 `oversized`(90 % 넘으면 멈춤)와 `ValidatePolicy` 가 다시 잰다.

**닿는 끝은 넓어지지 않는다.** 지금도 적용 역할은 일 경계 아래 역할로 태스크를 띄울 수 있다. 그래서 이미 "IAM·조직·상태·CI 신원 말고 전부" 에 닿는다(ADR-0627 §4 의 정직한 한계).
천장은 그 끝에 이름을 붙여 고정한다.

SCP 는 쓰지 않는다. SCP 를 쓰려면 관리 계정에서 SCP 종류를 켜야 하는데, 그러면 `FullAWSAccess` 가 모든 계정에 붙는다(옛 공짱 운영 계정 포함).
그 계정들은 건드리지 않는다. SCP 로 0층을 지키는 것(AWS 예시 그대로, 예외는 비상 역할 둘)은 사장이 승인할 때의 나중 강화로 남긴다.

### 3. IAM 파이프라인 역할 `perfectory-ci-iam` (D3: 따로 둔 환경)

- 신뢰: `<불변 주체>:environment:aws-ci-iam` 하나만 믿는다. 그 환경은 main 만 들어갈 수 있고, 검토자도 대기도 없고, 관리자도 우회하지 못한다
  (`tools/github/environments.json`, 작업자 gh 가 `configure-public-repository.sh environments` 로 적용).
- 정책(0층에 있어 사람만 고친다):
  - CI 역할의 정책을 붙이고 떼고 넣고 지운다. 그 역할이 천장을 단 동안만이다(AWS 의 `CreateOrChangeOnlyWithBoundary`).
  - `policy/perfectory-ci/*` 정책의 판과 태그를 다룬다. 붙이는 정책도 그 이름 아래 것만이다(`iam:PolicyARN`).
  - 상태는 `aws-ci/` 만 쓰고, `aws-ci-root/` 는 읽기만 한다. 읽기와 `access-analyzer:ValidatePolicy` 를 허락한다.
  - 역할을 만들거나 지우거나 고치지 않는다. 0층, `iam:PassRole`, 신뢰 바꾸기, 맡기는 거부한다. 다른 서비스의 쓰기는 하나도 없다.
- 적용 역할과 나누는 까닭:
  - 적용 잡은 서드파티 공급자와 모듈을 몇 시간 돌리고, 그 잡의 어떤 코드든 잡의 토큰을 받는다. 그 주체(`environment:aws-platform-prod`)를 이 역할은 믿지 않는다.
  - 이 역할은 0층이므로, CI 가 적용하는 어떤 바뀜도 그것을 고치지 못한다. 1층이 무엇으로 망가지든 고치는 길은 살아 있다.

### 4. 흐름

- **첫째 PR(이 ADR)**: 0층을 만들고, CI 역할을 0층으로 옮기고 모두에 천장을 단다.
  계획 역할은 0층 상태를 읽고, main 의 적용 환경도 믿는다(§5 의 자가 확인용. 읽기만이고 그 환경의 적용 역할이 이미 가진 읽기다).
  그다음 **마지막 SSO 세션 하나**에서 코디네이터가 `aws-stack.py apply ci-root`, 그다음 `apply ci` 를 한다. 작업자 gh 는 환경 `aws-ci-iam` 을 만든다.
- **둘째 PR**: aws-apply 의 `ci-identity` 확인 잡이 `ci` 적용 잡이 된다. 그 잡은 `aws-ci-iam` 에서 IAM 파이프라인 역할을 맡고, 첫째로 돈다.
  Lakekeeper 와 platform 은 그 뒤에 `!cancelled()` 로 돈다(순서이지 관문이 아니다, ADR-0627 의 W131 덧붙임).
  0층은 같은 run 에서 `--require-no-changes` 로 계획만 하고, 비어 있지 않으면 알리기만 한다. 아무것도 막지 않는다.
  PR 의 계획(`aws-plan.yml`)은 0층도 계획한다. 그때부터 `ci` 에는 SSO 가 없다.

### 5. 실패와 되돌리기 (D4)

- `ci` 를 적용해 무언가 바뀐 run 에서는, main 의 적용 환경의 잡 하나가 계획 역할로 모든 스택을 계획한다(`plan_every_stack`).
  실패하면 `aws-ci-iam` 의 새 잡이 직전 `infra/aws-ci` 변경 전 커밋의 스택을 다시 적용하고 Slack 으로 알린다.
  그래서 계획 역할을 망가뜨린 병합이 모든 PR 의 `required/aws` 를 막지 못한다.
- IAM 파이프라인 역할의 잡은 `infra/aws-ci` 하나만 계획하고 적용한다(그 공급자는 잠금 파일로 고정된 `hashicorp/aws` 하나).
  모든 스택의 계획(서드파티 공급자와 모듈)은 그 환경 밖에서 돈다. 그래서 그것들이 받는 토큰으로 이 역할을 맡지 못한다(둘째 PR 의 자동 보안 검토).
- 적용 역할을 망가뜨린 병합은 그 run 의 다른 스택이 드러낸다. 되돌림 PR 이 다음 릴리스에서 IAM 파이프라인 역할로 적용된다. 사람은 없다.
- 0층이 망가지면(사람의 SSO 실수) 비상 경로(`OrganizationAccountAccessRole`, SSO 관리자)뿐이다.

### 6. 신뢰는 0층에서만 (D5)

CI 역할과 그 신뢰는 0층에 있고, 천장과 두 역할이 `iam:UpdateAssumeRolePolicy` 를 거부한다. CI 역할을 새로 두거나 그 신뢰를 바꾸는 것은 SSO 다.
PR 의 시험이 모든 신뢰를 이 저장소의 주체와 main 전용 환경으로 묶는다. 계정 밖에 열린 것을 알리는 IAM Access Analyzer 외부 접근 분석기(무료)는 따로 PR 로 낸다.

### 7. 지키는 시험 (ADR-0001)

`orchestration/tests/test_aws_ci_identity.py` 가 아래를 지킨다.

- `TheFixedLayer`:
  - CI 역할 다섯과 IAM 파이프라인 역할이 모두 0층에 있고 천장을 단다. 1층은 역할의 정책만 갖는다.
  - 0층이 만드는 모든 종류를 `NeverTheRoot` 가 거부하고, 새 종류는 시험이 멈춘다.
  - CI 역할 자체와 CI 의 정책·상태는 IAM 파이프라인만 바꾼다.
  - 역할은 제 경계 아래에서만 바뀌고, 이름 밖 IAM 은 거부된다.
  - CI 역할이 지켜야 할 거부가 모두 천장에 있다.
- `TheIamPipelineRole`: CI 역할의 정책과 그 상태 말고는 쓰지 않는다. 역할은 만들지도 지우지도 않는다. 정책은 천장과 함께만 다룬다.
  0층·넘기기·신뢰·맡기를 거부하고, 두 층의 계획이 새로고침하는 것을 읽는다.
- 신뢰 시험: 계획 역할은 PR 과 main 의 적용 환경을, IAM 파이프라인 역할은 제 환경만 믿는다. 다른 어떤 역할도 그 환경을 믿지 않고, 두 환경은 main 전용이다.

막는 사고는 둘이다.

- 2026-12-04·05 에 SSO 적용을 기다리느라 배포가 여섯 번 넘게 멈췄다.
- ADR-0627 이 걱정한 "병합된 PR 하나가 제 역할을 넓히고 경계를 걷어 낸다" 는 일이다. 이제는 천장까지만 넓힐 수 있고, 천장도 역할의 신뢰도 바꾸지 못한다.

`test_aws_stack_script.py` 는 CI 가 SSO 스택(`ci-root`)을 적용하지 않음을 지킨다.

검증(2026-12-05, SSO 프로필로 읽기 전용):

- 두 층의 `aws-stack.py plan --no-lock` 이 크기 한도와 `ValidatePolicy` 를 넘었다.
- 렌더한 정책을 IAM `SimulateCustomPolicy` 로 76 경우 돌렸고 모두 예상대로였다.
  - 그대로 되는 것: 적용 역할의 경계 단 역할 만들기, 서비스 연결 역할, PassRole, 상태 쓰기, 서비스 관리, 공개 차단이 달린 비밀 정책.
  - 거부되는 것: 0층, CI 역할 만들기, 다른 역할의 CI 정책 쓰기, AWS 관리 정책 붙이기, 신뢰 바꾸기, 관리 이름의 신원 공급자·그룹, 공유, 공개 비밀 정책, 잠금 우회, 비밀 값, 태스크 셸.

## Consequences

- 평소에 `infra/aws-ci` 를 바꿀 때 SSO 가 없다(둘째 PR 부터). 12-02~05 의 12건에 대어 보면 9건이 자동이 되고,
  3건(CI 역할·키·칸을 새로 둔 2, 일 경계 1)만 SSO 다.
- 비용은 0 USD 다. IAM 역할·정책·경계는 무료다. aws-apply 의 run 마다 `ci` 잡이 몇 분(대개 빈 계획) 돌고, `ci` 가 바뀐 run 에만 자가 확인 계획이 더 돈다.
  공개 저장소의 표준 러너도 무료다.
- 정직하게 적는 한계:
  - 병합된 바뀜은 CI 역할에 천장 안의 무엇이든 줄 수 있다. 그것을 정하는 것은 병합(리뷰와 대기열)이다. 지금 적용 역할이 태스크로 닿는 끝과 같다.
  - 천장은 하나의 관리형 정책이므로 6,144자 안에 들어야 한다. 거부를 더할 자리는 약 700자 남았다(`oversized` 의 90 % 관문까지는 약 100자).
    더 필요하면 0층이 CI 역할마다 붙이는 고정 거부 정책으로 나누고, 천장은 그 정책의 떼기만 거부한다.
- `ci-stack-policy-change-needs-sso-apply` 부류(#1906)는 둘째 PR 부터 닫힌다.

| 구분 | 내용 |
|---|---|
| 기본 기능 | IAM 권한 경계와 `iam:PermissionsBoundary`·`iam:PolicyARN`·`aws:PrincipalArn` 조건, GitHub OIDC 의 환경 주체와 배포 가지 규칙, OpenTofu `import`·`removed` 블록 |
| 임시 | 1층의 `removed` 블록과 0층의 `import` 블록(적용 뒤 아무것도 안 함, 둘째 PR 에서 지운다). 둘째 PR 전까지 `ci` 는 SSO 로 적용 |
| 운영 | `infra/aws-ci-root`, `infra/aws-ci`, 계약 `ci.root`·`ci.ceiling`·`ci.iam`·`ci.sharing`, 환경 `aws-ci-iam`, `scripts/deploy/aws-stack.py`, 런북 `aws-platform.md` |

## 기각한 대안

- **SCP 천장.** 관리 계정에 써야 하고, `FullAWSAccess` 가 모든 계정에 붙는다. 경계로 충분하다(D1). 나중의 강화로 남긴다.
- **CI 역할을 1층에(파이프라인이 역할을 만든다).** IAM 은 신뢰 정책의 내용을 조건으로 볼 수 없다. 병합 하나가 천장만큼의 역할을 계정 밖에 열 수 있다(PR-1 의 자동 보안 검토).
- **적용 역할이 `ci` 도 적용.** 서드파티 공급자를 몇 시간 돌리는 잡의 토큰이 CI 의 권한을 쓰게 된다. 또 고치는 역할이 고쳐지는 역할과 같아진다.
- **환경에 사람 검토자.** 사장의 단계가 다시 생긴다. 승인은 병합 대기열이다.
- **edge 키와 카나리아 칸을 1층에.** IAM 파이프라인 역할이 키 정책(자원 정책)을 쓰게 된다(D2).
- **서비스 허용 목록의 천장.** 새 서비스마다 SSO 가 된다(12건 중 4건: ssm·autoscaling·backup·access-analyzer). 지금 닿는 끝보다 좁히는 것도 아니다.

## 덧붙임 (2026-12-05, W132 둘째 PR)

첫째 PR 의 SSO 적용(2faa01dbf, 코디네이터)이 끝났다: `ci-root` 는 가져오기 11·만들기 4·바꾸기 9, `ci` 는 놓아주기 11·바꾸기 2, 다시 계획하면 둘 다 바뀜이 없다.
둘째 PR 이 §4·§5 의 흐름을 연다. 계약 `ci.stacks.ci.applied_by` 는 `iam` 이다. aws-apply 의 잡은 넷이다.

- `ci`(aws-ci-iam): `infra/aws-ci` 를 적용한다.
- `ci-check`(aws-platform-prod, 바뀐 run 에서만): 계획 역할로 모든 스택을 계획한다.
- `ci-rollback`(aws-ci-iam, 확인이 실패하면): 마지막 바뀜 전의 `infra/aws-ci` 를 적용하고 실패로 알린다.
- `ci-root`(aws-ci-iam): 0층을 계획만 한다.

나머지 스택 잡은 `ci` 뒤에 `!cancelled()` 로 돈다. PR 의 계획은 0층도 계획한다. 일회성 `import`·`removed` 블록은 지운다(위 표의 "임시" 는 이제 없다).

같은 PR 을 만들다 생긴 일, 같은 종류를 닫는 것:

- `removed` 블록을 지우다 그 뒤의 `terraform`(백엔드)·`provider` 블록까지 잘랐다. `tofu validate` 와 모든 시험이 통과했고, 읽기 전용 계획만 "Unsetting the previously set backend" 로 멈췄다.
  시험의 파서가 그 두 블록을 읽지 않았기 때문이다. 그대로 적용됐다면 러너에 빈 상태를 새로 쓰고 CI 역할을 모두 다시 만들려 했다.
- 파서(`orchestration/tests/aws_stack.py`)가 이제 `terraform`·`provider` 를 읽는다. `EveryAwsStackKeepsItsStateAndItsAccount` 가 모든 AWS 스택(0층 포함)에 대해 아래를 지킨다.
  - 상태를 계약의 버킷과 제 키에 두고, 잠금 파일과 암호화를 쓴다.
  - 백엔드와 공급자가 계약의 계정에 묶여 있다.
  - 두 스택이 한 키를 나눠 쓰지 않는다.
- 되돌리기가 같은 run 의 `ci` 적용 뒤에 다른 run 의 적용과 엇갈리지 않는 것은 워크플로 단위 동시성(main 에서 한 번에 한 run)이 지킨다. 시험이 그것을 고정한다.

## 덧붙임 (2026-12-10, W130c: Access 클라이언트 읽기)

콘솔의 Cloudflare Access 가 AWS Zitadel 로 직원을 로그인시킨다(root ADR-0436 2026-12-10 덧붙임, 코디네이터 결정 B).
그러려면 `infra/identity-edge` 가 Access 의 OIDC 식별 공급자에 클라이언트 id·비밀을 넣어야 한다.
그 값은 identity 설정 작업이 `perfectory-platform/access-oidc-client`(계약 `staff.access.client_secret`)에 쓴다.

- 천장 `NoWorkloadData` 의 예외가 둘이 된다: 카나리아 칸, 그리고 이 칸 하나. 다른 워크로드 비밀은 그대로 어떤 CI 역할도 못 읽는다.
- `perfectory-ci-cloudflare` 의 정책 `ReadTheAccessClient` 가 이 칸의 `GetSecretValue` 하나만 준다. 시험이 그 자원이 천장 예외와 같음을 지킨다.
- 칸 자신의 정책(`infra/aws` `identity-config.tf`)이 Cloudflare 역할 밖의 모든 읽기를 거부한다. 쓰는 설정 작업과 적용자도 포함이다.
- 이 바뀜은 0층이므로 SSO 적용이다. 적용 전에는 천장이 여전히 막으므로 `ci`·`aws` 쪽이 먼저 적용돼도 아무것도 열리지 않는다.

## 덧붙임 (2026-12-10, W130c: 천장 크기)

천장은 관리형 정책 하나이고 6,144자까지다. 경계는 역할마다 하나라 나눌 수 없다. #2263·#2285 뒤에 약 5,918자로 `aws-stack.py` 의 90% 한계(5,530)를 넘었고, 계약을 바꾸는 모든 PR 의 계획이 멈췄다. 뜻은 그대로 두고 줄였다(로컬 렌더 5,866 → 5,273자).

- 조건 없이 모든 자원에 거부하는 세 문장(`NeverLiftABoundaryOrMakeAUserOrAKey`, `NeverATrustChangeOrTheOrganization`, `NoSharing`)을 하나로 합쳤다: `NoSharingUserKeyOrTrust`.
- `NeverTheRoot` 는 다른 문장이 이미 막는 것을 다시 적지 않는다.
  - 0층 정책, GitHub OIDC 공급자, 메일 스택 사용자: `IamWritesOnlyOnTheManagedNames` 가 관리 이름 밖의 모든 IAM 쓰기를 거부하고, IAM 말고는 그것들에 닿는 동작이 없다.
  - 키 별칭: KMS 는 별칭을 바꿀 때 그 키 권한도 본다(KMS 개발자 안내서, Controlling access to aliases).
- `NeverTheRoot` 의 읽기 예외 `secretsmanager:DescribeSecret·GetResourcePolicy·GetSecretValue·ListSecretVersionIds` 는 `Describe*·Get*·List*` 로 쓴다. 이 비밀들에 자원 단위로 맞는 동작은 같다.
- `UpdateRole·UpdateRoleDescription` 는 `UpdateRole*` 로 쓴다.

`orchestration/tests/test_aws_ci_ceiling.py` 가 이 결정을 요청 단위로 지킨다. CI 역할이 0층이 가진 것을 바꾸는 요청은 모두 거부되고, 읽기·사용과 스택이 바꾸는 것은 열려 있다(99행). 같은 행렬을 main 의 렌더된 천장과 새 천장에 돌려 결정이 모두 같음을 확인했다.

## 2026-12-15 덧붙임: 계정의 CloudTrail 추적도 고정층 (W136, 사장 승인)

- **무엇**: 관리 이벤트 전부·모든 리전·로그 파일 검증을 켠 추적 하나(`infra/aws-ci-root/trail.tf`, 계약 `trail`)와 그 전용 버킷(SSE-S3, 보존 365일 뒤 삭제, 옛 판 30일). 관리 이벤트 첫 사본은 무료라 비용은 버킷뿐. 데이터 이벤트 없음(건당 과금).
- **왜 고정층인가**: CloudTrail 이 쓰려면 버킷 정책이 필요한데 CI 역할은 버킷 정책을 쓸 수 없고(천장 NoSharingUserKeyOrTrust), CI 역할이 멈출 수 있는 추적은 기록이 아니다. 그래서 SSO 가 적용하고, 모든 CI 역할에 붙은 지킴 정책(`ai-node.tf` NeverTheTrail)이 추적과 버킷 쓰기를 거부한다. 천장은 6,144 자에 거의 찼고, 적용 역할의 관리형 정책은 10개로 꽉 차 새 지킴 정책 대신 기존 지킴 정책에 한 문장을 더했다.
- **GuardDuty**: 사장이 비용으로 거절(보류 아님).
