---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-11-29
---

# AWS 플랫폼 계정의 바탕 — 예산·상태 버킷·망을 노트북에서 적용한다

[루트 ADR-0619](../../../../docs/adr/0619-the-aws-platform-account-is-one-opentofu-stack-pinned-to-its-account-with-its-budget-first-and-images-from-ghcr.md).
데이터 작업이 옮겨 갈 계정(루트 ADR-0616, 검토 중)의 바탕이다. 계정·이름·크기·이미지의 자리는 `config/aws-platform.contract.json` 이
정하고, `infra/aws` 는 그것과 버전 계약(`tools/technology-versions.contract.json`)·호스트와 같은 SQL 파일을 읽는다. 포트·시각 같은 기계적인
수는 `.tf` 에 있다. 값을 바꾸려면 PR 로 바꾸고, 병합된 main 에서 아래대로 적용한다. 호스트는 이 스택을 적용하지 않는다.

## 결론

| 무엇 | 어디 | 누가 만드나 |
| --- | --- | --- |
| 월 예산 `perfectory-platform-monthly`(한도 500, 실제 400·500, 예측 500 USD 를 넘으면 경보 주제(Slack)와 메일) | AWS Budgets | 이 스택. 계정의 첫 자원 |
| 상태 버킷 `perfectory-platform-tofu-state-091109217099` | S3, 같은 계정 | 이 스택(처음 한 번은 아래 절차) |
| VPC `perfectory-platform`(/16, 주소 블록은 적용 때 `TF_VAR_vpc_cidr`), 공개 서브넷 둘(태스크), 사설 서브넷 둘(DB), 인터넷 게이트웨이 | VPC, ap-northeast-2a·2c | 이 스택. NAT·ALB 없음. VPC·서브넷은 `prevent_destroy` |
| Dagster(A1, [루트 ADR-0616](../../../../docs/adr/0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md)): ECS 클러스터 `perfectory-platform`, 늘 켠 서비스 둘 `dagster-webserver`·`dagster-daemon`(각자 태스크, 크기는 계약의 `dagster.services`: 지금 각 Fargate ARM 0.25 vCPU / 0.5 GB), run 마다 태스크(`EcsRunLauncher`: 레인이 역할을 주지 않으면 정책 없는 기본 run 역할, 동시에 10 개·수집 3·Silver 1 까지) | ECS, 공개 서브넷(들어오는 규칙 없음) | 이 스택(`infra/aws/dagster.tf`). 이미지는 적용할 릴리스 커밋 하나의 확인한 기록에서(아래 '이미지 고르기'). 일은 아직 없다 |
| Dagster 의 코드 위치: 위치마다 서비스 `code-<위치>`(gRPC 코드 서버, Fargate ARM 0.25 vCPU / 0.5 GB), 웹서버·데몬은 `<위치>.perfectory-platform.internal`(Cloud Map) 로 부른다 | ECS, 공개 서브넷(같은 보안 그룹 안에서만 그 포트) | 이 스택(`infra/aws/code-servers.tf`, 계약의 `dagster.code_locations`). 코드 릴리스는 코드 서버만 다시 띄운다. 웹서버·데몬의 이미지는 Dagster 의 것(`Dockerfile.aws-dagster`)이라 그 입력이 바뀔 때만 바뀐다 |
| Dagster 의 저장소: RDS PostgreSQL 17 `perfectory-platform`(db.t4g.micro, 20 GB 에서 스스로 100 GB 까지, 사설 서브넷만) | RDS. Dagster 와 그 run 은 이 데이터베이스만 가진 역할 `dagster` 로 붙는다(비밀 `perfectory-platform/dagster-database`, 상태 파일에 없다). master 의 비밀은 부트스트랩·마무리 태스크만 읽는다 | 이 스택. 삭제 보호·마지막 스냅숏·`prevent_destroy` |
| Bronze 원장의 자리(A1b): 같은 인스턴스의 데이터베이스 `foundation`. 데이터 호스트와 같은 스키마(같은 sqlx 마이그레이션), 빈 채로 | RDS. 마이그레이터 `foundation_migrator`(스키마의 주인)와 런타임 역할 `foundation_api`(줄만), 비밀은 각자 (`perfectory-platform/foundation-migrator`·`foundation-runtime`, 상태 파일에 없다) | 이 스택(`infra/aws/foundation-database.tf`). 스키마는 적용이 마이그레이션한다(아래 '배포 전 단계') |
| 경보 `perfectory-platform-dagster-webserver-not-running`·`perfectory-platform-dagster-daemon-not-running`(계약 `alarms.not_running.window_minutes` 분 내내 그 서비스의 태스크가 없으면: 배포가 태스크 없이 두는 2 분 22 초보다 길다), 늘 켠 서비스마다 `perfectory-platform-<서비스>-{memory,cpu}-near-limit`(15 분 동안 태스크 크기의 계약 `alarms.near_limit` 몫을 넘으면: 잰 크기를 계약에서 올린다)·`perfectory-platform-database-storage-low`(디스크가 늘지 못하고 1 GiB 밑), Dagster 의 센서 둘(run 실패: job·run id, 신선도 FAIL: 자산 키; `orchestration/foundation_dagster/alerts.py`) → SNS `perfectory-platform-alarms` → Slack 채널 하나. OK 는 경보 자신이 보내지 않고 EventBridge 규칙 `perfectory-platform-alarms-ok-after-alarm` 이 ALARM 에서 OK 로 갈 때만 보낸다(새 경보가 INSUFFICIENT_DATA 를 떠날 때는 보내지 않는다, 계약 `alarms.ok_reason`) | CloudWatch·SNS(ap-northeast-2). 채널 묶음 AWS Chatbot `perfectory-platform-alarms` 는 그 서비스의 제어 리전 us-east-2 | 이 스택(`infra/aws/chatbot.tf`). 저장하는 토큰은 없다. 사장이 Slack 작업 공간을 콘솔에서 한 번 허가한다(아래 'Slack 으로 잇기'). 작업 공간·채널 ID 는 적용 때 `TF_VAR_slack_team_id`·`TF_VAR_slack_channel_id` |
| 예산 메일 주소 | 예산 자신(적용이 그 알림의 구독자에서 읽어 온다) | 계정의 첫 적용만 사람이 `TF_VAR_budget_alert_emails` 로 준다. 파일·저장소·로그에 적지 않는다(공개 저장소, 로그에서는 가린다) |
| CI 의 신원의 권한(루트 ADR-0627, ADR-0640): 역할 `perfectory-ci-plan`(PR 의 계획, 읽기만)·`perfectory-ci-apply`(main 의 환경 `aws-platform-prod`)·엣지·경보·카나리아 역할의 정책 | IAM 정책, 경로 `/perfectory-ci/`. GitHub 쪽 환경은 `tools/github/environments.json` | `infra/aws-ci`(1층). 역할은 0층이 지니고, 이 층은 그 정책만이다. 상태 키 `aws-ci/terraform.tfstate` |
| CI 의 신원의 0층(루트 ADR-0640): GitHub 의 OIDC 공급자, CI 역할 다섯과 그 신뢰, 천장 `perfectory-ci-ceiling`, 권한 경계 `perfectory-ci-workload-boundary`(CI 가 적용하는 스택의 모든 역할에 달린다), IAM 파이프라인 역할 `perfectory-ci-iam`(환경 `aws-ci-iam`), edge state 키, 카나리아 칸 | IAM 경로 `/perfectory-ci-root/`(일 경계만 옛 이름), KMS, Secrets Manager | `infra/aws-ci-root`. **SSO 로만 적용한다**(아래 'CI 의 신원'). 상태 키 `aws-ci-root/terraform.tfstate` |
| 프런트 도어의 CloudFront 전용 예산 `perfectory-cdn-free-tier` | AWS Budgets | `infra/cdn`(CI 의 엣지 적용, [엣지 스택](./edge-settings.md)) |

## CI 의 계획과 적용 (평소)

[루트 ADR-0627](../../../../docs/adr/0627-the-aws-stacks-are-applied-from-main-by-github-oidc-roles-under-a-permissions-boundary-and-the-ci-identity-is-applied-only-by-sso.md).
사람이 로그인하거나 적용하지 않는다. 오래 사는 키도 없다.

| 언제 | 워크플로 | 무엇 |
| --- | --- | --- |
| PR 이 AWS 스택의 입력에 닿을 때(`tools/ci/change-scope.json` 의 `aws-plan.yml`) | `.github/workflows/aws-plan.yml`, 필수 문맥 `required/aws` | 계획 역할(`perfectory-ci-plan`)로 네 스택을 main 의 가장 새 릴리스 이미지로 계획한다(상태는 잠그지 않는다). PR 에 댓글 하나(`<!-- aws-plan -->`)를 고쳐 가며 단다: 자원 주소·동작·속성 이름만. 병합 대기열과 밤의 전체 실행은 자격 없이 `tofu validate` 만 한다 |
| `foundation-release-build` 가 main 에서 끝날 때 | `.github/workflows/aws-apply.yml` | run 마다(그 빌드가 어느 커밋이든, 실패했든) main 의 가장 새 릴리스 커밋을, 그 커밋의 `aws-apply.yml` 이 main 의 것과 같을 때만(아니면 `aws-stack.py target` 이 까닭을 쓰고 아무것도 적용하지 않는다, 루트 ADR-0627 덧붙임 W120): 그 커밋을 받아 적용 역할(`perfectory-ci-apply`, 환경 `aws-platform-prod`)로 `platform` → `lakekeeper-dev` → `lakekeeper-prod` 를 계획하고 비지 않은 것만 적용한다. `ci` 는 계획만 하고 비어 있어야 한다 |
| 손으로 | `aws-apply.yml` 의 `workflow_dispatch`(main 에서) | main 의 가장 새 릴리스를 다시 적용한다(일시 장애 뒤). 그 릴리스가 지금 워크플로보다 옛것이면 아무것도 적용하지 않는다 |

- 실패하면 그 잡이 플랫폼의 경보 주제로 알리고 Slack 에 뜬다(스택·커밋·run 주소만). OIDC 자체가 실패하면 알릴 자격이 없다: GitHub 의 실패 메일과
  `main-health` 가 본다.
- CI 의 권한(`infra/aws-ci`, 루트 ADR-0640)이 맨 먼저다. `ci` 잡이 IAM 파이프라인 역할로 적용하고(환경 `aws-ci-iam`), 바뀐 run 에서는
  `ci-check` 가 계획 역할로 모든 스택을 계획한다. 하나라도 계획되지 않으면 `ci-rollback` 이 `infra/aws-ci` 를 그 마지막 바뀜 전 커밋의 것으로
  다시 적용하고 실패로 알린다: 그 바뀜을 되돌리거나 고치는 PR 을 낸다(PR 의 계획은 되돌린 권한으로 돈다). 나머지 스택은 `ci` 의 결과와 상관없이
  그 뒤에 돈다. `ci-root` 잡의 실패는 "0층에 SSO 적용이 필요하다" 는 뜻이다(아래 'CI 의 신원'). 아무것도 막지 않는다.
- 상태 버킷의 설정이나 역할의 신뢰를 바꾸는 PR 은 CI 의 적용이 권한 거부로 실패한다. 병합 뒤 아래 '비상 적용' 으로 그 스택을 SSO 로 적용한다.
- 잠금: 스택마다 잡 하나와 동시성 묶음 하나다. 노트북의 비상 적용도 같은 S3 잠금을 잡는다. 잡이 시한(세션보다 짧다)에 죽어 잠금이 남으면
  비상 적용에서 `tofu force-unlock <ID>` 로 푼다(그 ID 는 다음 계획의 오류에 나온다).

## 비상 적용 (노트북)

CI 가 멈췄을 때, CI 가 바꾸지 못하는 것(0층 `aws-ci-root`, 상태 버킷의 설정, 역할의 신뢰)을 바꿀 때, 남은 잠금을 풀 때만 한다.
적용은 CI 와 같은 스크립트 하나로 한다: `scripts/deploy/aws-stack.py <plan|apply> <스택>`. 스택은 계약 `ci.stacks` 의 이름이다(`platform`,
`lakekeeper-prod`, `ci`)와 0층 `ci-root` 다. 그 스크립트가 순서대로:

1. 자격의 계정이 계약의 `account.id` 인지 본다(공급자의 `allowed_account_ids` 가 같은 것을 다시 막는다).
2. 스택의 변수(계약의 `variables`)를 만든다. 사람이 치지 않는다: 예산 메일 주소는 예산의 알림 구독자에서, VPC 의 주소 블록은 VPC 에서, 경보 채널의
   Slack ID 는 이은 설정에서 읽어 온다. 이미지는 `--commit` 의 기록과 그 모든 이미지의 서명을 확인한 뒤의 digest 다(아래 '이미지 고르기').
   Lakekeeper 스택에는 그 환경과 코드 위치 이미지를 준다. 환경에 `TF_VAR_<이름>` 이 이미 있으면 그 값을 쓴다(계정의 첫 적용, 아래).
3. `tofu init` → `tofu plan` 을 한다. 화면에는 계획이 자원 주소·동작·바뀌는 속성의 **이름**으로만 나온다. OpenTofu 의 계획 글은 작업 디렉터리의
   `plan.log` 에 남는다(노트북에서 전체 차이를 볼 때 읽는다). `apply` 는 계획이 비지 않았을 때만 그 계획을 적용한다.
4. 끝에 변수 파일과 계획 파일을 지운다(값이 든다). 작업 디렉터리는 저장소 밖 `~/.cache/perfectory/tofu/<스택>` 이다.

OpenTofu 는 버전 계약의 판이다(`tools/technology-versions.contract.json` 의 `ghcr.io/opentofu/opentofu:<판>`; 모든 스택의 `required_version` 이
그 판이고 `scripts/guard/container-images-match-the-contract.sh` 가 같은지 본다). 노트북의 `tofu` 도 그 판을 설치한다(PATH, 또는 `TOFU`).
Windows 노트북(PowerShell)은 그 판의 `tofu.exe` 를 PATH 에 두지 않았으면 `$env:TOFU = "<그 판을 푼 폴더>\tofu.exe"` 로 준다.
`gh` 는 로그인해 있어야 한다(서명 확인).

```bash
export AWS_PROFILE=perfectory-platform-prod-admin
python3 scripts/deploy/aws-stack.py plan platform --commit <돌릴 main 커밋>    # 계획만: 이름이 보인다
python3 scripts/deploy/aws-stack.py apply platform --commit <돌릴 main 커밋>   # 계획하고, 비지 않았으면 적용한다
# --commit newest: main 의 첫 부모 줄에서 AWS 이미지 기록이 있는 가장 새 커밋
```

## 처음 한 번 (상태 버킷이 아직 없을 때)

백엔드가 가리키는 버킷을 이 스택이 만들므로 첫 적용만 로컬 상태로 하고 옮긴다. 첫 자원은 예산이다. 이때는 읽어 올 것이 없으므로 `tofu` 를 바로 돌리고, 변수는 `TF_VAR_…` 로 준다(`budget_alert_emails` 는 계정의 등록 주소의 JSON 목록, `vpc_cidr` 는 우리가 잇는 어떤 망과도 겹치지 않는 RFC 1918 의 /16, 이미지는 `aws-release-images.py <커밋> --out` 의 파일). 화면 기록·파일에 남기지 않는다.

```bash
cd platforms/foundation-platform/infra/aws
export AWS_PROFILE=perfectory-platform-prod-admin
export TF_DATA_DIR="$HOME/.cache/perfectory/tofu/platform/data"
cat > backend_override.tf <<EOF   # *_override.tf 는 .gitignore 에 있다
terraform {
  backend "local" {
    path = "$TF_DATA_DIR/bootstrap.tfstate"
  }
}
EOF
tofu init -input=false
tofu apply -input=false -target=aws_budgets_budget.monthly
tofu apply -input=false
rm backend_override.tf
tofu init -input=false -migrate-state -force-copy
tofu plan -input=false -detailed-exitcode   # 0 = 바뀔 것 없음. 옮긴 상태가 맞다는 증거
rm -f "$TF_DATA_DIR/bootstrap.tfstate" "$TF_DATA_DIR/bootstrap.tfstate.backup"
```

## CI 의 신원 (`infra/aws-ci-root` 는 SSO 로만, `infra/aws-ci` 는 천장 아래)

루트 ADR-0627, ADR-0640. CI 의 신원은 두 층이다. 이름·경로·세션·CI 가 적용하는 스택은 계약 `ci` 다(0층은 `ci.root`·`ci.ceiling`·`ci.iam`).

- **0층 `infra/aws-ci-root`**: GitHub 의 OIDC 공급자, CI 역할 다섯과 그 신뢰(누가 맡나), 천장, 일 경계, IAM 파이프라인 역할, edge state 키, 카나리아 칸이다.
  사람이 SSO 로만 적용한다.
  CI 의 어떤 역할도 이것을 바꾸지 못하므로(천장이 거부하고, IAM 파이프라인 역할의 정책이 다시 거부한다), CI 가 제게 줄 수 있는 최대는 여기서 정해진다.
  바꾸는 일은 드물다: 천장이나 일 경계의 거부를 바꿀 때, CI 역할이나 데이터를 품는 CI 의 자원(키·칸)을 새로 둘 때, 신뢰를 바꿀 때다.
- **1층 `infra/aws-ci`**: CI 역할이 무엇을 하나, 곧 그 정책만이다. 모든 역할이 천장을 달고, 그 정책은 IAM 파이프라인 역할만 쓴다. 스택이 새 서비스의 자원을 쓰기 시작하면
  `orchestration/tests/test_aws_ci_identity.py` 가 그 PR 에서 알려 준다(형의 서비스를 두 역할에 더하라고). 병합되면 aws-apply 의 `ci` 잡이 적용한다.

```bash
export AWS_PROFILE=perfectory-platform-prod-admin
python3 scripts/deploy/aws-stack.py plan ci-root   # 이름만 보인다
python3 scripts/deploy/aws-stack.py apply ci-root  # CI 안에서는 거부한다
python3 scripts/deploy/aws-stack.py apply ci       # 같은 세션에서 곧바로(아래)
```

- **0층을 적용하면 같은 SSO 세션에서 곧바로 `apply ci` 를 한다.** 0층을 바꾸는 PR 은 그것을 읽거나 쓰는 1층 권한을 함께 가져오고(예: plan 역할이 새 SSM 문서를
  읽는 권한), 그 1층은 aws-apply 의 `ci` 잡이 적용한다. 그 실행이 대기하거나 취소되면 그동안 `ci-root` 의 모든 plan 이 거부된다(2026-12-09, W133).
  `apply ci-root` 가 끝에 이 다음 단계를 출력한다. 1층에 바뀔 것이 없으면 `apply ci` 는 "nothing to apply" 로 끝난다.
- **점검 러너(`ci.check.runner`, W136 12-15)**: prod-check 의 잡을 받는 CodeBuild 러너는 0층이다. 처음 한 번은 세 단계다. ① `python3 scripts/deploy/aws-stack.py apply ci-root` 가 연결(PENDING)·역할·로그 그룹을 만든다. 프로젝트·웹훅은 연결 상태를 따르므로(`count`) 아직 없다. ② 조직 소유자가 콘솔(개발자 도구 → 연결 → `perfectory-ops` → 대기 중인 연결 업데이트)에서 AWS Connector for GitHub 앱을 perfectory-ops 에만 설치한다. 출력 `check_runner_connection_status` 가 `AVAILABLE` 이 된다. ③ 다시 `apply ci-root` 가 프로젝트·웹훅을 만든다(다른 변경 없이). 연결 상태로 계획이 실패하는 일은 없다(사전 조건이 PENDING 동안 모든 PR 의 ci-root 계획을 막았다, 12-15). 연결이 없는 새 계정은 연결을 먼저 만든다(`-target`). 그다음 perfectory-ops 의 prod-check.yml 이 `runs-on: codebuild-perfectory-check-runner-${{ github.run_id }}-${{ github.run_attempt }}` 를 쓴다.
- **메일 스택(`mail-root`, W130c)**: SES SMTP 사용자의 키는 `infra/aws-mail-root` 에만 있다. 그 상태는 KMS 키 `alias/perfectory-mail-state` 로 암호화되고, 키 정책은 계정 root 에게 관리를 남긴다(잠김 방지). 사용은 계약 `account.people` 의 사람(root·admin 프로필의 OrganizationAccountAccessRole·SSO 역할)만 할 수 있고, 나머지는 모두 거부한다(fail closed, `infra/aws-ci-root` mail-state.tf). CI 는 이 스택을 계획하지도 적용하지도 않고, 천장이 그 상태 쓰기를 막는다. 처음 한 번은 `apply ci-root`(키를 만든다) 뒤에 같은 세션에서 `python3 scripts/deploy/aws-stack.py apply mail-root` 를 한다. 키를 바꿀 때는 `aws_iam_access_key.smtp` 를 `-replace` 로 다시 적용한다. 그다음 identity 설정 작업이 돌면 Zitadel 이 새 비밀번호를 받는다.

- **ADR-0640 의 첫 적용(한 번, 순서가 중요하다)**: 그 첫째 PR 이 병합되면, 한 SSO 세션에서 `apply ci-root` → `apply ci` 를 한다.
  - `ci-root` 의 `import` 가 공급자·일 경계·edge 키와 별칭·카나리아 칸과 그 정책·CI 역할 다섯을 그대로 데려오고, 천장과 IAM 파이프라인 역할을 만들고,
    CI 역할 모두에 천장을 단다.
  - `ci` 의 `removed` 가 그 열하나를 지우지 않고 상태에서 놓아주고, `guards`·`read` 정책을 바꾼다. 바뀌는 것은 계획에 이름으로 보인다.
  - 같은 때 저장소 관리자(작업자 gh)가 `bash scripts/github/configure-public-repository.sh environments` 로 환경 `aws-ci-iam` 을 만든다.
- GitHub 쪽 환경 `aws-platform-prod`·`aws-ci-iam`(배포 가지는 main 하나, 검토자·대기 없음, 관리자도 우회 못 함)은 `tools/github/environments.json` 이고,
  `bash scripts/github/configure-public-repository.sh environments` 가 적용하고 읽어 본다(저장소 관리자).
- 처음 한 번(W116, 2026-11-29): 병합된 main 에서 한 SSO 세션으로 `ci` → `platform` → `lakekeeper-dev` → `lakekeeper-prod` 를 적용했다. 앞의 것이 경계를
  만들고 뒤의 셋이 기존 역할 모두에 달았다. 그 뒤로는 위의 'CI 의 계획과 적용' 이다.
- 상태 버킷의 설정(정책, 공개 차단, 버전, 암호화, 수명)은 플랫폼 스택이 만들지만, 천장이 모든 CI 역할에 그것을 거부한다. 그것을 바꾸는 PR 은 병합 뒤 SSO 로
  `apply platform` 한다(그 전에는 CI 의 적용이 권한 거부로 실패하고 알린다). 역할의 신뢰(`assume_role_policy`)를 바꾸는 PR 도 같다: 천장이 신뢰 바꾸기를
  거부한다. CI 역할과 그 신뢰는 0층이므로, 새 역할이나 새 신뢰는 0층을 바꾸는 PR 과 SSO 적용이다.

## 배포 전 단계 (적용마다, 저절로)

서비스가 새 태스크 정의로 옮기기 전에 일회성 태스크 둘이 돈다(루트 ADR-0616 §2-4, `infra/aws/foundation-database.tf`). 각 태스크가 멈추고
그 모든 컨테이너가 끝 코드 0 이어야 다음으로 간다(`infra/aws/pre-deploy.sh`). 하나라도 아니면 적용이 거기서 실패하고 서비스는 옛 태스크
정의에 그대로 있다. 사람이 따로 돌리는 단계는 없다. 적용 자체도 사람이 돌리지 않는다: main 의 CI 가 GitHub OIDC 역할로 적용한다
(위 'CI 의 계획과 적용', 루트 ADR-0627).

| 순서 | 태스크(컨테이너) | 무엇 | 누구로 | 언제 도나 |
| --- | --- | --- | --- | --- |
| 1 | `perfectory-platform-database-bootstrap` | `database-bootstrap.sql`(Dagster 의 역할), `foundation-bootstrap.sql`(데이터베이스 `foundation`, 역할 셋과 비밀번호, 스키마, PostGIS) | master | 그 태스크 정의(SQL 이 그 안에 있다)나 세 비밀번호의 판이 바뀔 때 |
| 2 | `perfectory-platform-database-migrate`: `open` → `migrate` → `grants` → `finalize`, 앞 것이 0 으로 끝나야 다음이 시작 | `foundation-migrate-open.sql`(CREATE 를 준다), 런타임 이미지의 `foundation-migrate`(`migrations/` 전부), `infra/compose/grant-foundation-runtime.sql`, `infra/compose/finalize-foundation.sql`(CREATE 를 거두고 역할을 검사) | master, 마이그레이터, 마이그레이터, master | 그 태스크 정의가 바뀔 때. 런타임 이미지가 그 안에 있다 |

- 코드 위치 이미지만 바뀐 적용(되돌리기 포함)에서는 둘 다 돌지 않는다. `tofu plan` 에 `terraform_data.database_bootstrap`·
  `terraform_data.database_migrate must be replaced` 로 보이는 것이 도는 것이다.
- 마이그레이션은 앞 릴리스를 깨지 않는다(expand/contract, ADR-0616 §2-5): 지우기·이름 바꾸기·형 바꾸기·NOT NULL 은 그것을 읽던 코드가
  떠난 뒤의 마이그레이션에서, 그 문장 위의 `-- squawk-ignore <규칙>` 과 이유로. PR 의 lint(`scripts/ci/lint_changed.py`, squawk)가 본다.
- 기다림: 태스크 하나마다 계약의 `database.one_off_wait_minutes` 까지. 그 뒤에는 적용이 실패하지만 태스크는 계속 돈다. 다음 적용은
  마이그레이터의 잠금(sqlx)을 기다린다.
- 실패하면: 적용 출력의 `FAIL pre-deploy: <태스크> (task <ID>, <stopCode>) has containers that did not exit 0` 아래의 컨테이너 이름과 끝 코드를
  본다(시작하지 못한 컨테이너는 `None`). 로그는 `/perfectory-platform/dagster` 의 `database-bootstrap/…`·`database-migrate/<컨테이너>/…` 다.
  스크립트는 로그를 찍지 않는다(psql 의 오류가 비밀번호를 담을 수 있다). 고친 PR 을 병합하고 다시 적용한다. 실패한 단계는 tainted 로 남아
  다음 적용이 다시 돌린다.
- 비밀번호를 바꿀 때: 그 비밀의 `secret_string_wo_version` 을 하나 올리는 PR 을 병합한다(CI 가 적용한다). 부트스트랩이 새 비밀번호를 맞춘다.
  Dagster 의 비밀번호라면 같은 적용이 그 뒤에 서비스를 다시 띄운다(서비스의 `triggers`). ECS 는 비밀을 태스크가 뜰 때 넣고, run 태스크는 뜰 때마다 읽는다.

## 이미지 고르기 (적용마다)

서비스와 그 run 태스크는 릴리스의 AWS 코드 위치 이미지를, 마이그레이션은 런타임 이미지를 digest 로 돈다(루트 ADR-0620, ADR-0616 §2-4).
입력은 릴리스 커밋 하나다. 그 커밋의 릴리스 워크플로 `aws-images` 잡이 모든 이미지의 digest 를 기록(`aws-images.json`)에 적고, 이미지와
함께 서명하고, `<commit>-aws-images` 로 올린다. `scripts/deploy/aws-release-images.py` 가:

1. 그 기록을 레지스트리에서 익명으로 읽는다.
2. 기록과 기록이 적은 모든 이미지를 `gh attestation verify` 로 확인한다: 계약(`images`)의 저장소·워크플로·ref 가 그 커밋에서
   (`--source-digest`), GitHub 러너에서 서명했는가. 하나라도 아니면 아무것도 적지 않고 멈춘다.
3. `dagster_image`(코드 위치)와 `runtime_image`(런타임)를 digest 로 `--out` 에 적는다. 스택은 계약의 저장소 밖 이미지를 거부한다.

코드 릴리스는 코드 위치의 서비스만 옮긴다: 새 코드 서버가 뜨고 이름에 오른 뒤 옛 것이 멈춘다(위치는 늘 코드 서버를 가진다). Dagster
서비스 둘(웹서버·데몬)은 Dagster 이미지가 바뀔 때만 옮긴다. 웹서버는 새 태스크가 뜬 뒤 옛 것이 멈추고(UI 가 끊기지 않는다), 데몬은 옛 태스크를
멈춘 뒤 새 태스크를 띄운다(데몬은 언제나 하나). 그 사이 몇 분은 예약·센서의 틱이 없다. 진행 중인 run 태스크는 어느 쪽이든 그대로 돈다.
적용은 새 태스크가 도는 것을 기다린다(`wait_for_steady_state`). ECS 가 배포를 되돌리면 적용이 실패한다: 초록 적용은 새 태스크가 돈다는 뜻이다.

## Slack 으로 잇기 (AWS Chatbot, 처음 한 번)

경보는 SNS `perfectory-platform-alarms` 에서 Slack 채널 하나로 간다. 저장하는 토큰은 없다. Slack 작업 공간을 AWS 에 허가하는 것만
사람이 콘솔에서 한 번 한다(Slack 의 OAuth). 채널 묶음과 어느 경보가 가는지는 코드다(`infra/aws/chatbot.tf`, 주제에 알리는 경보).
이 서비스는 서울에 제어 평면이 없다. 콘솔은 us-east-2 에만 있고, 설정도 us-east-2 로 다룬다(계약의 `alarms.chatbot`).
주제·경보·다른 모든 자원은 ap-northeast-2 에 있다. 바깥으로 나가는 것은 채널 설정과 알림뿐이다.

**규칙(코디네이터 2026-11-26).** 이 서비스는 알림을 네 리전(서울 밖) 어디서든 두고 처리한다. 그래서 이 주제에는 개인 정보나
사업 데이터를 싣지 않는 경보만 알린다. 경보의 이름·상태·지표와 플랫폼 자원의 이름 같은 메타데이터다(예: 'Dagster 가 돌지 않는다').
데이터를 실을 경보는 이 주제를 쓰지 않는다. 주제에 경보를 더하는 PR 은 이 규칙을 지키는지 본다.

사장이 하는 것(한 번):

1. AWS 콘솔에 로그인하고 역할 전환으로 플랫폼 계정에 들어간다:
   `https://signin.aws.amazon.com/switchrole?account=091109217099&roleName=OrganizationAccountAccessRole&displayName=perfectory-platform-prod`.
   오른쪽 위 계정 번호가 0911-0921-7099 인지 본다. 관리 계정에서는 하지 않는다.
2. `https://console.aws.amazon.com/chatbot/` 에서 채팅 클라이언트로 **Slack** 을 고르고 **Configure** 를 누른다.
3. Slack 의 허가 화면 오른쪽 위에서 작업 공간을 고르고 **Allow** 를 누른다. 채널 구성(**Configure new channel**)은 누르지 않는다. 코드가 만든다.
4. Slack 에서 경보를 받을 채널에 `/invite @Amazon Q` 를 입력하고 **Invite Them**. 채널 이름을 오른쪽 클릭해 링크를 복사해 보낸다
   (링크 끝의 `C…` 가 채널 ID 다).

적용하는 사람이 하는 것(작업 공간 ID 는 AWS 에서 읽는다):

```bash
export TF_VAR_slack_team_id="$(aws chatbot describe-slack-workspaces --region us-east-2 --query 'SlackWorkspaces[0].SlackTeamId' --output text)"
export TF_VAR_slack_channel_id=<받은 링크 끝의 C…>
# 위 '적용' 그대로(plan → apply). 그다음 경보를 한 번 일부러 울려 채널에 뜨는지 본다.
# 경보는 다음 평가(1 분 안)에 실제 상태로 돌아가고, 그 OK 도 채널에 뜬다(ALARM 에서 OK 로 가는 규칙의 확인).
aws cloudwatch set-alarm-state --alarm-name perfectory-platform-dagster-daemon-not-running --state-value ALARM --state-reason 'Slack 연결 확인'
```

Slack 이 앱 승인을 요구하면 작업 공간 관리자가 승인한다. 채널을 바꾸려면 `TF_VAR_slack_channel_id` 만 바꿔 적용한다.

## 자격 발급 창구 (레이크하우스 자격, ADR-0623 §2)

AWS 의 일이 레이크하우스(R2)에 닿는 길은 함수 하나다(`tofu output -raw credential_vendor`). Cloudflare 토큰은 그 함수만 읽는다.
레인마다 그 함수의 alias 와 run 역할이 하나씩 있다(`tofu output lane_roles`, 경로 `/perfectory-platform/run/`). 레인의 run 은 제 alias 만 부른다.

- `credentials` 한 가지다: R2 임시 자격 증명과 만료(`expiration`). 쓰기는 레인의 쓰기 접두사와 제 상태 접두사(`collector-state/<레인>/`)에만,
  읽기는 레인이 적은 읽기 접두사에만 된다. 유효 시간은 계약의 `collect.credential_ttl_seconds` 하나다. 범위가 비면 거부하고, 버킷 전체로 넓히지 않는다.
- 객체 절반만 있다(코디네이터 2026-11-27). 표를 읽는 길(`pin`, 카탈로그 토큰)은 없다: 카탈로그 결정(ADR-0624)을 기다린다.
- 접근은 태스크가 끝나고 한 유효 시간 안에 끝난다. 한 자격을 일찍 철회하는 길은 R2 에 없다.

### 사장이 한 번 하는 것: 토큰과 원천 키 넣기

값은 사장이 노트북의 **새 PowerShell 창**에서 넣는다. 값은 화면·명령 기록·디스크에 남지 않는다. 따옴표가 없어 PowerShell 5.1 이 그대로 넘긴다.
슬롯마다 제 정책이 다른 모든 주체의 읽기를 거부한다(적용하는 관리자도 `AccessDeniedException`).

1. 민팅 토큰(발급 창구만 읽는다): Cloudflare 계정 API 토큰 `perfectory-r2-vend-prod`, 권한 **R2 Admin Read & Write**(R2 의 임시 자격 끝점이
   이것만 받는다). 기존 `CLOUDFLARE_API_TOKEN` 이나 Lakekeeper dev 토큰은 쓰지 않는다. 비밀은 `<계정 ID>:<Token value>` 한 줄이다
   (Access Key ID·Secret Access Key 는 넣지 않는다: 창구가 토큰의 id 를 Cloudflare 의 확인 끝점에서 읽는다).

```powershell
$account = Read-Host 'Cloudflare account ID'
$token = Read-Host 'perfectory-r2-vend-prod Token value' -AsSecureString
$value = $account + ':' + [System.Net.NetworkCredential]::new('', $token).Password
aws secretsmanager put-secret-value --profile perfectory-platform-prod-admin --region ap-northeast-2 --secret-id perfectory-platform/r2-mint-token --secret-string $value --query VersionId --output text
Remove-Variable value, token, account
```

2. 원천 키(그 키를 읽는 레인의 역할만 읽는다; 슬롯 이름은 `tofu output source_secrets`, 계약 `collect.source_secrets`):
   `perfectory-platform/source/data-go-kr-service-key`(온비드, 호스트의 `DATA_GO_KR_SERVICE_KEY`),
   `perfectory-platform/source/juso-app-key`(주소 전자지도, 호스트의 `FOUNDATION_PLATFORM_JUSO_APP_KEY`). 슬롯마다 같은 꼴이다:

```powershell
$key = Read-Host 'source key' -AsSecureString
$value = [System.Net.NetworkCredential]::new('', $key).Password
aws secretsmanager put-secret-value --profile perfectory-platform-prod-admin --region ap-northeast-2 --secret-id perfectory-platform/source/data-go-kr-service-key --secret-string $value --query VersionId --output text
Remove-Variable value, key
```

V-World 로그인(연속지적도 판 레인 `vworld_parcel_edition` 만 읽는다; 계약 `collect.source_secret_fields`)은 한 슬롯에
아이디와 비밀번호를 함께 둔다. 값은 JSON 객체 하나의 base64 다: Windows PowerShell 5.1 은 네이티브 명령 인자의 큰따옴표를
떨어뜨려 JSON 을 그대로 넘기면 깨진 값이 들어간다. base64 는 5.1 과 7 에서 그대로 간다.

```powershell
$user = Read-Host 'V-World username'
$password = Read-Host 'V-World password' -AsSecureString
$value = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes((@{ username = $user; password = [System.Net.NetworkCredential]::new('', $password).Password } | ConvertTo-Json -Compress)))
aws secretsmanager put-secret-value --profile perfectory-platform-prod-admin --region ap-northeast-2 --secret-id perfectory-platform/source/vworld-dataset-login --secret-string $value --query VersionId --output text
Remove-Variable value, password, user
```

넣기 전에는 창구가 `inert` 라고 답하고, 원천 키가 빈 레인은 원천에 묻지 않는다. 둘 다 그 레인의 검사 `ready` 가 실패로 보인다(무엇을 기다리는지
이름을 단다). 바꿀 때도 같은 명령이다. 다음 부름부터 새 값을 쓴다.

### 수집 레인 (ADR-0616 A3)

- 레인은 계약의 `collect.lanes` 하나다: 발행기 명령, 환경 접두사, 박자(원천 계약의 `beat` 를 가리킨다), 크기 등급, 넘기는 법, 범위.
  자산은 `collect/<작업>`, 검사는 `ready`·`collected`, 센서는 `<작업>_automation` 이다. 레인마다의 코드는 없다.
- 상태: run 마다 `collector-state/<레인>/aws/<UTC 시각>-<run id>.tar.gz`(덮어쓰지 않는다). 제 것이 없으면 호스트 쪽이 run 마다 쓰는
  `collector-state/<레인>/host/` 의 가장 새것에서 시작하고, 둘 다 없으면 묻지 않는다.
- `handoff` 레인(온비드, 실거래)은 그 작업이 호스트에서 꺼진 릴리스에서만 AWS 에 정의된다. 작업 정의의 `enabled: false` 하나가 양쪽을 바꾼다.
- 첫 run 은 박자의 다음 틱이다(조건은 이미 지난 틱을 처리하지 않는다).
- 재파생(루트 ADR-0120 2026-12-10 덧붙임): 사람이 할 일은 없다. Silver 적재 레인의 `platform_files`(행을 만드는 글)가
  바뀐 릴리스가 배포되면, Dagster 가 `code_version_changed()` 로 레인을 시작한다. 그 run 은 마지막 물질화 때와 다른
  code_version 을 계획에 준다. 계획은 새 객체에 더해 제공기관 파일마다 최신 객체를 그 버전으로 한 번 읽는다. 커밋은
  `{키}@{버전}` 과 요약 `foundation.derivation` 을 남긴다. 성공한 run 하나가 끝낸다. 계획 줄의 `derivation`·`rederived`·
  `superseded` 가 그 run 이 한 일을 말한다.

### 확인과 비상

```bash
# 함수의 기록: 부름마다 한 줄 {"vend": {lane, run_id, call, expiration | inert | refused}}. 값은 없다.
MSYS_NO_PATHCONV=1 aws logs tail "/aws/lambda/$(tofu output -raw credential_vendor)" --since 1h
```

- 거부: 레인의 run 은 `refused` 의 문장으로 실패한다(HTTP 코드와 Cloudflare 오류 코드만, 값은 없다).
- 비상(토큰이 샌 것 같을 때): Cloudflare 에서 그 부모 토큰을 돌리고(roll) 새 값을 위 명령으로 넣는다.
  이미 발급된 임시 자격이 그것으로 죽는지는 확인되지 않았다(ADR-0623 §2-6). 늦어도 한 유효 시간 뒤에 끝난다.

## Dagster 의 UI 열기 (SSM 포트 포워딩)

공개 주소도 부하 분산기도 없다. ECS Exec 의 SSM 세션으로 노트북의 포트를 웹서버로 잇는다. AWS CLI 의 Session Manager 플러그인이 있어야 한다.

```bash
task="$(aws ecs list-tasks --cluster perfectory-platform --service-name dagster-webserver --query 'taskArns[0]' --output text)"
runtime="$(aws ecs describe-tasks --cluster perfectory-platform --tasks "$task" \
  --query "tasks[0].containers[?name=='webserver'].runtimeId | [0]" --output text)"
aws ssm start-session --target "ecs:perfectory-platform_${task##*/}_$runtime" \
  --document-name AWS-StartPortForwardingSession --parameters '{"portNumber":["3000"],"localPortNumber":["3000"]}'
# 그다음 브라우저에서 http://127.0.0.1:3000
```

## 확인 (읽기만)

```bash
aws budgets describe-budget --account-id 091109217099 --budget-name perfectory-platform-monthly \
  --query 'Budget.[BudgetLimit.Amount,CalculatedSpend.ActualSpend.Amount]' --output text
aws budgets describe-notifications-for-budget --account-id 091109217099 --budget-name perfectory-platform-monthly \
  --query 'Notifications[].[NotificationType,Threshold]' --output text
aws s3api get-bucket-versioning --bucket perfectory-platform-tofu-state-091109217099
aws ecs describe-services --cluster perfectory-platform --services dagster-webserver dagster-daemon \
  --query 'services[].[serviceName,runningCount,deployments[0].rolloutState]' --output text   # 서비스마다 1 COMPLETED
aws cloudwatch describe-alarms --alarm-names perfectory-platform-dagster-webserver-not-running perfectory-platform-dagster-daemon-not-running \
  --query 'MetricAlarms[].[AlarmName,StateValue]' --output text   # 둘 다 OK (처음 10 분은 INSUFFICIENT_DATA 이거나 ALARM 일 수 있다)
aws rds describe-db-instances --db-instance-identifier perfectory-platform \
  --query 'DBInstances[0].[DBInstanceStatus,PubliclyAccessible,StorageEncrypted]' --output text   # available False True
python3 scripts/deploy/aws-stack.py plan platform --commit newest   # "no changes" 면 코드와 계정이 같다
```

## 되돌리기

- 예산·망: 계약이나 `main.tf` 를 되돌리는 PR 을 병합한다(그 릴리스 뒤에 CI 가 적용한다). 망을 지우는 적용은 그 안에 태스크·DB 가 없을 때만 된다.
- 상태: 버킷은 버전을 지닌다(지난 판은 90일). 잘못된 적용 뒤의 상태는 그 객체의 앞 판으로 되돌린다.
- Slack: 채널 묶음을 끊으려면 `infra/aws/chatbot.tf` 를 지우는 PR 을 병합한다. 경보는 CloudWatch 에 남는다.
- Dagster: 평소의 길은 되돌리는 PR(`Reverts <sha|#PR>`)이다. 병합되면 그 릴리스를 CI 가 적용한다. 급할 때는 비상 적용으로 코드 위치만
  앞 릴리스로 되돌리고 런타임은 지금 것 그대로 둔다(다음 릴리스의 CI 적용이 다시 앞으로 옮긴다):
  `python3 scripts/deploy/aws-stack.py apply platform --commit <앞 릴리스 커밋> --runtime-commit <지금 커밋>`.
  런타임이 그대로라 마이그레이션 태스크는 돌지 않고, 앞 릴리스의 코드는 새 스키마에서 돈다(expand/contract). 마이그레이션은 앞으로만 간다:
  스키마를 되돌리는 것은 데이터 호스트처럼 고치는 새 마이그레이션이다.
  서비스를 멈추려면 `desired_count` 를 0 으로 하는 PR 을 병합한다.
- 데이터베이스는 삭제 보호와 `prevent_destroy` 다. 지우는 일은 이 런북이 하지 않는다. 마지막 스냅숏 `perfectory-platform-final` 이 남는다.
- 상태 버킷은 `prevent_destroy` 다. 스택 전체를 내리는 일은 이 런북이 하지 않는다.
