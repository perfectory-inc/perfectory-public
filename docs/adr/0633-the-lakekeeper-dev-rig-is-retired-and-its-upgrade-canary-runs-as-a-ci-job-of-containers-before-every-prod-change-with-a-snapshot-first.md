# ADR 0633: 늘 켠 Lakekeeper dev 리그를 내린다 — 업그레이드 카나리아는 prod 가 바뀌기 전마다 CI 의 컨테이너로 돌고, prod 의 적용은 스냅숏이 먼저다

- Status: Accepted (사장 2026-12-02 "늘 켠 dev Lakekeeper 를 없애고 카나리아는 상시 비용 없이"; 코디네이터 2026-12-02 W120: G1 모의 발급자
  navikt/mock-oauth2-server, G2 (b) infra/aws-ci 의 카나리아 역할이 dev 창고 칸 하나만 읽음, G3 prod 계획이 비지 않을 때 aws-apply 의 작업으로,
  G4 은퇴 표시·일회성 버리기·destroy 계획, 항목은 뒤 PR 이 지움)
- Date: 2026-12-02
- 고치는 곳: [ADR-0624](./0624-the-lakehouse-catalog-is-self-hosted-open-source-lakekeeper-and-it-holds-only-table-pointers-commits-credentials-grants-and-protection.md)
  결정 6(업그레이드 카나리아는 dev 리그에서 → CI 의 작업에서) 과 dev 환경(공유 RDS 위의 리그 → 없음),
  [ADR-0627](./0627-the-aws-stacks-are-applied-from-main-by-github-oidc-roles-under-a-permissions-boundary-and-the-ci-identity-is-applied-only-by-sso.md)
  §5(적용 순서: dev → prod → platform 이 카나리아 작업 → prod → platform 으로, 그리고 CI 신원에 카나리아 역할 하나).
- 함께 읽는 것: [ADR-0630](./0630-an-aws-lane-runs-once-at-a-time-by-dagster-pools-and-the-run-queue-limit-comes-from-the-measured-database-not-from-run-kinds.md)
  (리그가 공유 RDS 의 연결 약 23 과 메모리를 쥐었다는 측정).

## Context

**리그가 쥔 것.** dev 리그(카탈로그 둘, OpenFGA 하나, Cognito 풀, 탐침들)는 플랫폼의 공유 db.t4g.micro 위에 데이터베이스 둘을 두었다
(`config/lakekeeper-dev.contract.json` `databases.instance: null`). 2026-11-27 리그가 선 뒤 run 없는 때의 연결 26 중 약 23 이 리그였고,
남은 메모리는 약 160 MiB 에서 85 MiB 로 떨어졌으며 스왑이 229 MiB 까지 쌓였다(ADR-0630). 리그는 하루 내내 공인 IPv4 셋과 Fargate 셋을 쓴다.
그 일은 하나다: Lakekeeper·OpenFGA 의 새 버전을 prod 보다 먼저 카나리아 걸음(T1~T36)에 통과시키는 것.

**그 걸음이 필요로 하는 것.** 카탈로그·OpenFGA·PostgreSQL(핀한 이미지), 토큰 끝점(Cognito 앱 클라이언트), 창고의 R2 계정 토큰(Lakekeeper 는
R2 의 짧은 자격을 계정 토큰으로만 내준다, upstream storage-s3 "Cloudflare R2"), 릴리스의 퍼블리셔(조정기와 rust 탐침). 탐침은 끝점과 자격을
환경에서 읽는다(`probes/common.py` `CATALOG_URL`·`TOKEN_URL`·`CLIENT_ID`…): ECS 가 아니어도 같은 코드가 돈다.

**없던 것.** CI 의 적용에는 스택을 지우는 길이 없었다. 리그의 데이터베이스와 로그인은 부트스트랩 SQL 이 만든 것이라 OpenTofu 의 destroy 가
지우지 않는다. 적용 역할은 비밀 값을 읽지 못한다(infra/aws-ci `NoWorkloadData`).

## Decision

### 1. 카나리아는 aws-apply 의 작업이다

- `lakekeeper-canary` 작업이 Lakekeeper prod 의 적용 앞에 선다(`lakekeeper-prod` 가 그것을 기다린다). 적용 역할로 prod 를 계획하고
  (`aws-stack.py plan lakekeeper-prod --github-output`), **비면 거기서 통과**다. 비지 않으면:
  1. 카나리아 역할(아래 3)로 R2 토큰을 읽고 먼저 가린다.
  2. `scripts/ci/lakekeeper-canary.py up`: 핀한 PostgreSQL 에 스택의 `database-bootstrap.sql` 로 로그인·데이터베이스, OpenFGA, 모의 발급자,
     Lakekeeper 를 run 하나의 Docker 네트워크에 띄우고(설정은 스택의 `catalog.tf`·`authz.tf` 와 같은 이름, 시험이 그 짝을 지킨다), 릴리스의
     조정기가 dev 버킷의 `canary/<run>/tables` 아래에 창고와 운영자를 만든다.
  3. `canary.sh` 가 카나리아 계약(`config/lakekeeper-canary.contract.json`)의 `upgrade_canary` 걸음을 `lakekeeper-canary.py step` 으로
     하나씩 돈다(`known_failure` 는 그대로 엄격하다). T22 는 run 의 컨테이너 로그를 `probes/log-scan.sh` 로 훑는다(`LINES_FILE`).
  4. 언제나 `lakekeeper-canary.py down`: 컨테이너와 run 의 접두를 지운다.
- 무료 arm 러너(`ubuntu-24.04-arm`: 릴리스의 코드 위치 이미지가 arm64). 일이 끝나면 아무것도 남지 않고, 돌지 않는 동안 드는 돈이 없다.
- 발급자는 navikt/mock-oauth2-server(오픈소스, 핀): client credentials 토큰을 Cognito 의 꼴(`sub`·`client_id` 는 클라이언트, `token_use`
  access, `scope` 는 청한 것)로 낸다. 카탈로그는 prod 와 같은 규칙(범위, `token_use`, 선언된 `client_id`)으로 받는다. Cognito 가 클라이언트에 없는
  범위를 거절하는 것은 Cognito 의 일이고 카나리아의 걸음은 그것을 읽지 않는다.

### 2. prod 의 적용은 스냅숏이 먼저다

`ci.stacks.lakekeeper-prod.snapshot_before_apply`: 계획이 비지 않으면 `aws-stack.py` 가 카탈로그의 제 인스턴스
(`databases.instance.identifier`)의 수동 스냅숏 `<인스턴스>-pre-apply-<커밋 12>-<UTC 시각>` 을 만들고 쓸 수 있게 될 때까지 기다린 뒤 적용한다.
같은 단계가 만든 스냅숏 중 `retention_days`(7, 인스턴스의 자동 백업과 같은 길이)를 넘긴 것을 지운다. 손으로 만든 스냅숏은 건드리지 않는다.
마이그레이션(적용이 서비스보다 먼저 돌린다)이 잘못되면 그 스냅숏을 인스턴스 이름으로 복원한다.

### 3. R2 토큰은 리그의 칸 그대로, 읽는 것은 카나리아 역할 하나

- infra/aws-ci 에 역할 `perfectory-ci-lakekeeper-canary`: main 의 환경만 믿고(적용 역할과 같은 주체), 칸 하나의 `GetSecretValue` 만.
- 칸은 리그의 것(`perfectory-lakekeeper-dev/r2-warehouse-credential`, 사장이 넣은 값)을 그대로 넘겨받는다(`import`). 칸의 정책은 카나리아
  역할 말고는 아무도 읽지 못하게 한다. 새 토큰은 없다(사장).
- infra/aws-ci 는 SSO 로만 적용된다(ADR-0627): 이 PR 이 머지되면 W120 이 적용한다. 그 전까지 prod 가 바뀌는 릴리스의 카나리아는 실패하고
  prod 를 막는다(의도한 닫힘).

### 4. 리그는 CI 의 적용이 지운다

- `ci.stacks.lakekeeper-dev.retired` 가 있으면 `aws-stack.py apply lakekeeper-dev` 는 상태가 빌 때까지:
  1. 버리는 작업(`drop_task`): 리그의 부트스트랩 태스크 정의(마스터 비밀을 넣는 유일한 것)로 `database-drop.sql`
     (`DROP DATABASE … WITH (FORCE)` 둘, `DROP ROLE` 둘)을 돌린다. SQL 은 덮어쓰기의 환경 값이고 명령 줄에는 없다(`pre-deploy.sh` `OVERRIDES`).
  2. `keep`(R2 칸과 그 정책)을 상태에서 뺀다: 3 이 넘겨받는다.
  3. 나머지의 파괴를 계획하고 적용한다(ECS 클러스터·서비스·태스크 정의, Cognito 풀, 비밀, 역할, 로그 그룹, 플랫폼 데이터베이스 보안 그룹의 들어오는 규칙).
  상태가 비면 할 일이 없다. 계획만 할 때(PR)는 파괴의 계획을 보인다.
- `purge_warehouse`: 리그의 창고 파일(dev 버킷의 `tables/`, dev 계약의 창고)도 간다. 그 접두에 닿는 키는 카나리아 역할의 토큰뿐이라
  aws-apply 의 `lakekeeper-dev-files` 작업이 `lakekeeper-canary.py purge-retired` 로 지운다(dev 버킷이 아니거나 접두가 비면 거부).
- 뒤 PR 이 그 항목, 두 작업(`lakekeeper-dev`·`lakekeeper-dev-files`)과 `config/lakekeeper-dev.contract.json` 을 지운다.
- 남기는 것: `infra/aws-lakekeeper/probes/maintenance.py` 와 `maintenance.tf` 는 제자리에 둔다. 리그가 없으면 잠든다(`count = env.probes`,
  prod 는 false). ADR-0632(W121)가 켜거나 옮긴다. `probe.sh` 는 prod 의 인수 태스크만 돈다(기본 환경 prod).

### 5. 지킴이

시험(`test_lakekeeper_canary.py`, `test_aws_stack_script.py`, `test_aws_ci_identity.py`)이 지킨다: 카나리아의 카탈로그·OpenFGA·탐침
환경이 스택의 것과 같은 이름이다(복사본이 어긋나면 카나리아가 prod 와 다른 것을 시험한다); 이미지는 버전 계약의 핀이다; 발급자의 클레임이 카탈로그의
규칙에 맞는다; 걸음의 주체가 run 에 있다; run 의 창고는 제 접두다; 비밀은 명령 줄에 없다; 카나리아 역할은 prod 가 바뀔 때만, 가린 뒤에 쓴다;
prod 는 카나리아 뒤에; 은퇴한 스택은 버리고·빼고·파괴하고, 상태가 비면 아무것도 하지 않는다; 스냅숏은 제 인스턴스가 있는 스택만, 지우는 것은
그 단계가 만든 것 중 보존을 넘긴 것만. 막는 사고: 공유 RDS 를 리그가 쥔 일(ADR-0630)과, 리그를 손으로 내릴 때 남던 데이터베이스(런북의 옛 "내리기").

## Consequences

- 월 비용(서울, 2026-12-02): 줄어드는 것 — dev 카탈로그 둘·OpenFGA 하나의 Fargate ARM 0.25 vCPU·0.5 GB 셋(각 6.8 + 1.5 USD), 공인 IPv4 셋
  (각 3.65), Cloud Map 이름공간과 인스턴스, 로그; 약 36 USD/월. 공유 RDS 의 연결 약 23 과 메모리가 돌아온다. 늘어나는 것 — prod 적용마다 수동
  스냅숏(데이터베이스 크기까지 무료), 카나리아의 러너(공개 저장소의 무료 러너). Cost Explorer 로 하루 뒤 잰다.
- Lakekeeper·OpenFGA 의 새 버전은 그 핀을 바꾸는 PR 이 main 에 들어온 뒤, prod 에 적용되기 전에 카나리아를 지난다(전에는 dev 에 먼저 적용).
- 카나리아가 실패하면 prod 와 platform 의 적용이 그 릴리스에서 멈추고 경보가 간다(전의 dev 적용 실패와 같다).

## 기각한 대안

- **리그를 제 인스턴스로 옮기기**(앞의 Q2): 상시 비용이 그대로이고 카나리아가 아닌 시간에도 돈다.
- **카나리아를 PR 마다**: 공개 저장소의 PR 은 비밀을 받지 않고, rust 탐침에는 릴리스의 이미지가 있어야 한다.
- **GitHub 의 비밀로 토큰 복사**: 비밀은 AWS 의 비밀 저장소에 남고 CI 는 OIDC 역할로 읽는다(코디네이터 G2).
- **Cognito 를 남겨 CI 가 쓰기**: 상시 자원이 남고 칸마다 읽기 권한이 는다. 걸음이 시험하는 것은 Lakekeeper 의 규칙이다.

## 2026-12-03 덧붙임 (W126h): 카나리아는 제 입력이 바뀐 prod 적용 앞에서만

- 측정: prod 스택은 릴리스의 code-location 이미지를 digest 로 받으므로(reconciler·acceptance·탐침) prod 의 plan 은
  릴리스마다 비지 않았고, 카나리아(12.5분)가 적용마다 돌았다(머지→AWS 반영 약 80분 중).
- 결정(코디네이터 승인): 카나리아는 Lakekeeper 판, 그 설정, reconciler 가 바뀔 때만 돈다. 입력은
  `config/lakekeeper-canary.contract.json` `upgrade_canary.inputs`(저장소 경로 패턴: 핀이 든 스택 파일, prod 계약,
  reconciler 와 Rust 쓰기 점검, 카나리아 자신)와 PostgreSQL 핀이다. `infra/aws-lakekeeper/canary-inputs.tf` 가 그 파일들의
  sha256 을 `terraform_data.canary_inputs` 에 담고, aws-apply 는 prod plan 이 이 자원을 바꿀 때만 카나리아를 돌린다
  (`aws-stack.py plan --github-output` 의 `changed`). 이미지만 바뀐 prod 적용은 카나리아 없이 간다.
- 막는 것: 아무 파일도 가리키지 않는 패턴은 스택의 precondition 이 plan 에서 거절하고, 시험
  (`test_lakekeeper_canary.py`)이 PR 에서 거절한다. 입력 목록 밖의 변경(예: 공용 크레이트)은 카나리아를 부르지 않는다:
  그것이 필요하면 목록에 더한다.

## 2026-12-04 덧붙임 (W128b): prod 적용도 계획이 무엇을 바꿀 때만

카나리아를 입력이 바뀔 때만 돌린 뒤에도(위 덧붙임) Lakekeeper prod 적용은 릴리스마다 6분 남짓 걸렸다(2026-12-04 실측 6.4분: 계획, DB 스냅숏,
조정기 태스크 정의 교체, reconcile run 1분 40초). 바뀐 것은 릴리스 이미지의 digest 뿐이었다 — 조정기와 인수 시험이 `var.code_location_image` 를
그대로 썼기 때문이다. 결정은 그대로이고 이렇게 고친다.

- 조정기·인수 시험은 릴리스의 이미지를 카나리아의 입력(`terraform_data.canary_inputs`: 조정기의 소스가 그 안에 있다)이 바뀔 때만 받는다
  (`reconciler.tf` `terraform_data.release_image`: `triggers_replace` = 카나리아 입력, `ignore_changes = [input]`). 그래서 prod 가 도는 publisher 는
  늘 카나리아가 돌려 본 이미지다(카나리아의 rust 단계가 그 릴리스의 publisher 다). 선언이 바뀌면(새 레인) 태스크 정의가 바뀌어 조정기는 그대로
  돌고, 이미지는 마지막으로 카나리아를 거친 것이다.
- `aws-apply` 의 카나리아 잡이 이미 세운 prod 계획의 `changes` 를 잡 출력(`prod_changes`)으로 내고, prod 잡의 계획·적용 단계는 그것이 true 일 때만
  돈다. 대부분의 릴리스에서 prod 의 둘째 계획과 적용(스냅숏 포함)이 사라진다.
- 시험: `test_lakekeeper_canary.py` `test_prod_takes_a_release_image_only_when_the_canary_s_inputs_change`,
  `test_aws_ci_identity.py` `test_prod_applies_only_when_the_canary_s_plan_of_prod_changes_anything`.

## 2026-12-04 덧붙임: 조정기는 늘 현재 릴리스 이미지로 돈다 — 카나리아만 제 입력을 기다린다 (W129, 코디네이터 결정)

W128b 는 조정기·수용 태스크의 이미지를 카나리아 입력이 바뀔 때만 새 릴리스로 옮겼다(`terraform_data.release_image`). 그런데 조정기는
현재 릴리스의 선언을, 제 이미지에 컴파일된 표 계약과 이름 등록부로 풀어 검사한다. #2021 이 새 계약 이름
(`gold.industrial_complex_profile`)을 선언하자 옛 이미지의 조정기가 "계약 없음"으로 거부해 그 뒤의 모든 적용이 실패했다.

- 부류: 검사하는 쪽과 검사받는 쪽이 다른 릴리스인 것. 파일 목록을 카나리아 입력에 더하는 것은 다음 파일을 놓치는 손 목록이다.
- 고침: 조정기와 수용 태스크는 현재 릴리스 이미지(`var.code_location_image`)로 돈다. 비싼 카나리아만 제 입력
  (`terraform_data.canary_inputs`)이 바뀔 때 돈다. 그래서 릴리스마다 prod 적용이 돈다(스냅숏과 조정 실행, 약 6 분).
- 막는 것: `test_lakekeeper_canary` 가 조정기가 현재 릴리스 이미지를 쓰고 이미지 고정 자원이 없음을 본다.

## 2026-12-09 덧붙임: 스냅숏은 DB 에 하는 일 앞에서만, 개수는 설계로 묶고 지우기가 먼저 (W133)

12-09 aws-apply 의 `Apply lakekeeper-prod` 가 `SnapshotQuotaExceeded`(지역당 수동 스냅숏 100 개)로 실패했다. 100 개 모두 이 단계가 12-02 부터
만든 `perfectory-lakekeeper-prod-pre-apply-*` 였다(하루 11~32 개). 12-04 덧붙임으로 조정기·인수 태스크가 릴리스 이미지로 돌아 prod 계획은
거의 모든 릴리스에서 비지 않고, 비지 않은 계획마다 스냅숏을 찍었다. 지우기는 나이(7 일)로만, 그것도 새 스냅숏을 만든 뒤에만 돌아서, 7 일이
차기 전에 한도에 닿았고 그 뒤로는 만들기가 거부되어 지우기도 영영 돌지 않았다. 계획이 늘 바뀌는 드리프트는 아니었다.

- 부류: 실행 빈도만큼 늘고 나이로만 줄어드는 것, 그리고 한도가 막는 단계 뒤에 둔 정리.
- 고침:
  - 스냅숏은 계획이 인스턴스를 바꾸거나 그 위에서 일을 돌릴 때만 찍는다(`snapshot_before_apply.database_work`: 인스턴스, 그리고 DB 가 받아 주는
    보안 그룹으로 도는 일회성 태스크 `database_bootstrap`·`authz_migrate`·`catalog_migrate`). 목록은 손으로 지키지 않는다: 시험이 스택의 DB 수신
    규칙에서 유도해 같은지 본다. 조정기는 카탈로그 API 에 닿을 뿐 DB 에 닿지 않는다. 그 밖의 적용은 자동 백업의 시점 복원(7 일)이 덮는다.
  - 이 단계의 스냅숏은 최신 `keep`(5) 개, 7 일 넘은 것 없이. 지우기가 만들기보다 먼저 돈다(만들 때는 `keep - 1` 까지, 지운 것이 사라질 때까지
    기다린다). 그래서 개수는 적용 빈도와 상관없이 `keep` 을 넘지 않고, 한도가 차 있어도 지우기가 막히지 않는다.
  - 손으로 만든 스냅숏, 인스턴스의 `-final`, 만드는 중인 것은 건드리지 않는다.
- 막는 것: `test_aws_stack_script.py` 의 `test_only_a_change_to_the_instance_or_work_on_it_is_snapshotted`,
  `test_the_database_work_is_what_the_database_admits`, `test_only_the_snapshots_this_step_made_beyond_the_newest_or_past_the_retention_go`,
  `test_a_full_quota_is_freed_before_the_snapshot_and_the_count_stays_bounded`.
