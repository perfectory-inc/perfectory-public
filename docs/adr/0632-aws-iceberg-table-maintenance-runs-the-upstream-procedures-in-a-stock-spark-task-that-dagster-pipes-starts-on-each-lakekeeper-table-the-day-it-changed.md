# ADR 0632: AWS 의 Iceberg 표 정비는 상류 Spark 태스크가 상류 절차로 한다 — Dagster Pipes 가 Lakekeeper 표마다 바뀐 날 한 번 띄우고, 보존과 파일 크기는 조정기가 쓰는 표 속성이다

- Status: Accepted
- Date: 2026-12-02
- Builds on: [ADR-0624](./0624-the-lakehouse-catalog-is-self-hosted-open-source-lakekeeper-and-it-holds-only-table-pointers-commits-credentials-grants-and-protection.md)
  §5(표 정비를 돌리는 것, 사장 결정 '가')·P5·A5,
  [ADR-0619](./0619-the-aws-platform-account-is-one-opentofu-stack-pinned-to-its-account-with-its-budget-first-and-images-from-ghcr.md)
  §7·[ADR-0620](./0620-the-aws-images-are-built-for-arm64-on-githubs-arm-runner-and-signed-by-a-second-named-job-of-the-release-workflow.md)(이미지),
  [ADR-0631](./0631-a-bronze-object-silver-load-commits-once-per-table-per-pass-and-compares-each-object-with-the-pass-head-and-the-rows-before-it.md)
  §5(적재 기록의 같은 커밋 사본), [ADR-0630](./0630-an-aws-lane-runs-once-at-a-time-by-dagster-pools-and-the-run-queue-limit-comes-from-the-measured-database-not-from-run-kinds.md)
  §2(자동화 감지기의 틱), ADR-0633(dev 리그 철거, W120)
- Amends: [ADR-0616](./0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md) §2-2 의 "둘째
  태스크(`PipesECSClient`)는 쓰지 않는다" — 이 작업 하나만 쓴다(사장 2026-12-02). `infra/lakehouse/contracts/lakehouse-maintenance.contract.json`
  에 AWS 의 정비(`aws`)를 더한다. 호스트의 정비 작업(`lakehouse_maintenance`)은 그대로 Basin 표를 정비한다.
- 결정한 사람: 코디네이터 2026-12-02(W121 2번, 번호 예약). 사장 2026-12-02: 비용 승인, 그리고 "늘 켜진 코드 서버를 피하는 표준 기능이
  있으면 그것을" — 아래 Context 의 상류 확인.

## Context

- Lakekeeper 카탈로그의 표(지금 넷, 뿌리 전환 PR-B 뒤 약 52)를 정비하는 것이 없다. 쓰는 쪽은 커밋마다 매니페스트 하나와 작은 파일을
  남긴다. ADR-0631 전의 ILIS 다시 짓기는 객체마다 표마다 파일 하나를 남겼다. 스냅샷은 만료되지 않고 죽은 run 의 파일은 지워지지 않는다.
  계약의 목적이 적은 2026-08-30 의 상태(데이터 파일 3,160 개 평균 5 MB, 만료 없음, 고아 정리 없음)가 이 카탈로그에서 다시 자란다.
- ADR-0624 §5 가 정한 것: 상류 그대로의 Spark 컨테이너가 Iceberg 의 정비 절차를 돌리고, Dagster 가 그것을 자산으로 그 표를 쓰는 자산
  뒤에 예약한다. 도메인 규칙은 그 안에 없다: 보존은 표 속성(`history.expire.*`)과 참조 보존의 태그다. 자격은 벤딩뿐이고
  `s3.delete-enabled=true` 가 있어야 한다(T11b, 2026-11-27).
- T11b 탐침(Lakekeeper 스택의 maintenance.tf 와 probes 의 maintenance.py)이 dev 리그에서 그 꼴을 보였다: Spark 3.5.9 + Iceberg 1.12.0,
  운영자의 벤딩 자격, `prefix_listing`, 참조를 지킨 만료. dev 리그는 ADR-0633 으로 걷혔다.
- 상류 확인(dagster-aws 0.29.27 소스, Dagster 1.13 문서), 사장의 물음에 답한 것:
  - EcsRunLauncher 의 run 이미지는 그 코드 위치의 것이다(`get_image_for_run` 이 위치의 `container_image` 를 읽는다). 작업마다 이미지를
    바꾸는 문서된 길은 없다. 문서는 `run_task_kwargs` 에서 `taskDefinition` 을 뺀다(실행기 전체의 `task_definition` 이나 위치의
    `container_context` 로만). `ecs/run_task_kwargs` 꼬리표가 소스에서 마지막에 덮이기는 하나 태스크 정의를 그렇게 바꾸는 것은 문서에
    없고, run 의 작업자가 위치의 코드를 다시 읽으므로 Spark 이미지가 AWS 위치의 코드 전부를 가져야 한다.
  - 자산의 계산을 다른 이미지에서 돌리는 문서된 표준은 Dagster Pipes 다: `dagster_aws.pipes.PipesECSClient` 가 태스크 하나를 띄우고
    끝까지 기다리고, 종료를 넘기고(`forward_termination`), 0 이 아닌 끝 코드면 실패하고, 바깥 쪽의 보고(물질화, 사용자 메시지)를
    CloudWatch 로그로 받는다. 바깥 쪽은 작은 `dagster-pipes` 패키지 하나면 된다.
  - 그래서 둘째 코드 위치(늘 켜진 코드 서버, 월 약 12 USD)는 필요 없다: 하루 몇 분의 일이다.
- 상류 문서(Iceberg 1.12 `spark-procedures`): `expire_snapshots` 에 `older_than`·`retain_last` 를 주지 않으면 표의 만료 속성을 쓰고,
  가지와 태그가 가리키는 스냅샷은 지우지 않는다. `remove_orphan_files` 의 기본은 3 일보다 묵은 파일이다. Dagster 1.13 `on_cron`:
  박자가 지난 뒤 모든 상류가 갱신되면 그 박자에 한 번 요청한다.
- 만료는 요약을 지운다(2026-11-12 측정). 재실행 가드의 적재 기록은 ADR-0631 §5 의 같은 커밋 사본이 지킨다.

## Decision

1. **정비는 AWS 코드 위치의 자산이 Pipes 로 띄우는 상류 Spark 태스크다.** 자산은 지금의 코드 위치(`foundation-aws`,
   `orchestration/dagster/aws/maintenance.py`)에 있다. run 은 그 위치의 작은 태스크(계약 `maintenance.size`, 0.25 vCPU·0.5 GB)이고,
   Spark 태스크 정의(`infra/aws/maintenance.tf`, 계약 `maintenance.spark_family`) 하나를 `PipesECSClient` 로 띄워 끝까지 기다린다.
   Spark 태스크는 run 의 클러스터와 망에 선다(dagster-aws 의 `get_task_kwargs_from_current_task`, 실행기가 쓰는 것). 계획(표·걸음·값)은
   Pipes 세션의 extras 로 간다.
2. **이미지는 상류 Spark 에 Iceberg 와 Pipes 만 더한다.** 버전 계약이 핀한 `apache/spark:3.5.10-scala2.12-java17-python3-ubuntu`(호스트의
   Spark 와 같은 digest)에 Iceberg 1.12.0 의 런타임 두 개(Maven Central, sha256 핀), `dagster-pipes`(AWS 위치의 Dagster 판, 해시 잠금),
   절차 프로그램(`orchestration/dagster/maintenance/spark_maintenance.py`)을 더한다(`orchestration/dagster/Dockerfile.maintenance`).
   Dagster 본체도 코드 위치도 없다. 릴리스의 aws-images 작업이 커밋마다 linux/arm64 로 짓고(`<commit>-aws-maintenance`) GHCR 에 digest
   로 올린다. jar 의 층은 그 이미지의 BuildKit 캐시가 checksum 으로 들고 있어 한 번 지은 뒤에는 Maven Central 에 가지 않는다
   (2026-11-19 Maven Central 이 러너를 거절했다). 올리기 전에 망 없이 jar·프로그램·Pipes 가 있고 `spark-submit` 이 답하는지 본다.
   적용 변수는 `maintenance_image` 다.
3. **표마다 자산 하나, 바뀐 날 한 번.** 이 위치의 레인이 물질화하는 Lakekeeper 표마다 `maintenance/<네임스페이스>/<표>` 자산이 그 표의
   자산(`iceberg/<네임스페이스>/<표>`)에 기대고(레인이 이 릴리스에 없는 표에는 정비 자산을 두지 않는다), `AutomationCondition.on_cron(<계약의 박자>)`
   으로 선다: 박자 뒤 그 표가 바뀌면 그날 한 번이다. 박자는 계약의 값이다(ADR-0623: 수집기의 박자와 같은 꼴). 자동화 감지기는 하나이고
   계약의 `dagster.automation.minimum_interval_seconds` 로 돈다(ADR-0630 §2). 정비 run 은 한 번에 하나다(실행 대기열이 종류
   `maintenance` 를 1 로 묶는다, `aws/dagster.yaml`). Spark 태스크의 크기는 계약의 값이다(2 vCPU, 8 GB).
4. **절차는 상류 그대로, 계약의 순서로.** 합치기(`rewrite_data_files`: 목표 크기는 표 속성, 대상은 목표의 `trigger_small_file_fraction`
   보다 작은 파일, 묶음은 `trigger_small_file_count` 개 이상, `partial-progress` 는 계약의 커밋 수) → 매니페스트 다시 쓰기
   (`rewrite_manifests`: 커밋마다 쌓이는 매니페스트를 접는다) → 월말 태그(`monthly-YYYY-MM`, 지난달 말의 `main` 스냅샷에
   `CREATE TAG IF NOT EXISTS … RETAIN`, 12 개월; 12 월은 `yearly-YYYY` 도, 보존 없이) → 만료(`expire_snapshots(table)`, 인자 없이 표
   속성으로; 선언된 보존이 없는 표는 거부해 Iceberg 의 5 일 기본값으로 떨어지지 않는다) → 고아 정리(`remove_orphan_files(table,
   prefix_listing => true)`, 계약의 `orphan_cleanup.safety_days`). 계약의 `tables.<표>.skip` 은 그 걸음을 건너뛴다. 한 표의 걸음이 실패하면
   그 표의 남은 걸음만 건너뛰고 다음 표로 간다. 끝난 표는 Pipes 로 그 자산의 물질화를 보고하고(걸음마다 metadata), 끝나지 않은 표는
   사용자 메시지 하나로 돌아와 run 이 다른 표를 기록한 뒤 실패한다(run 실패 경보, 다음 박자가 다시 한다).
5. **보존과 파일 크기는 표 속성이고 조정기가 쓴다**(ADR-0624 §2 의 표). 선언된 표마다 계약 `aws.table_properties`:
   `history.expire.max-snapshot-age-ms`(= `retain_days`), `history.expire.min-snapshots-to-keep`(= `retain_last`),
   `write.target-file-size-bytes`(= `target_file_bytes`). 없으면 만들고(빠진 표를 만드는 것과 같다), 다르면 드리프트다(운영에서는 실패).
   월말 태그의 보존은 Iceberg 의 참조 보존(`RETAIN`, 태그 스냅샷의 커밋 시각부터)이다: ADR-0624 P4 의 "월말은 참조 보존의 태그로".
6. **자격은 벤딩뿐.** 주체 `maintenance`(Cognito 클라이언트 하나)가 선언된 모든 표에 `write` 를 받는다(조정기가 선언의 레인처럼 준다).
   그 슬롯은 Spark 태스크의 실행 역할만 읽고, 그 역할이 클라이언트를 컨테이너 환경에 넣는다. run 의 역할은 슬롯을 읽지 않는다: Spark
   태스크를 띄우고 지켜보고, 실행 역할을 넘기고, 그 로그를 읽고, 제 태스크의 망을 찾는 것뿐이다. 카탈로그 설정은 T11b 의 것이다(REST,
   `X-Iceberg-Access-Delegation: vended-credentials`, `S3FileIO`, `s3.delete-enabled=true`, `rest-catalog-purge=true`). R2 읽기는 모든 레이크하우스 작업과 같다([ADR-0102](./0102-lakehouse-jobs-survive-r2-connection-resets.md)):
   엔진 계약 `r2_read` 의 연결 수명과 재시도를 계획이 싣고(시험이 `lakehouse_engine` 의 설정과 같게 잡는다), 마스터는 태스크를
   다시 돌리는 `local[2,8]` 이다.
7. **순서.** ADR-0631 의 같은 커밋 사본(#1830)이 적용된 뒤에 만료가 돈다: 그 전의 커밋은 기록을 요약에만 가졌고, 다음 판의 커밋이 옮긴다.
8. **탐침을 지운다.** Lakekeeper 스택의 T11b 탐침(maintenance.tf, probes 의 maintenance.py, 탐침의 `lake-maint`)은 이 태스크가 대신한다.
9. **지킴이(ADR-0001).** `orchestration/tests/test_aws_maintenance.py`: 계약이 하나의 원천이다(표 속성 = 보존·크기, 걸음 순서, Iceberg 판,
   상류 Spark digest, Pipes 판 = Dagster 판), 프로그램은 상류 절차만 그 순서로 부르고 만료에 나이를 주지 않으며, 보존이 없는 표의 만료를
   거부하고 다음 표를 계속하고, 표마다 자산 하나와 감지기의 run 꼬리표가 있다. 막는 사고는 계약의 목적이 적은 2026-08-30 의 상태다.

## 비용(계산, Fargate ARM 서울: vCPU-시 0.03725, GB-시 0.00409 USD)

| 항목 | 월 USD |
|---|---|
| 정비 run(0.25 vCPU, 0.5 GB, Spark 를 기다리는 동안, 하루 약 15 분) | 0.05 |
| Spark 태스크(2 vCPU, 8 GB, 지금의 표 넷에 하루 약 10 분) | 0.5 |
| R2 목록·삭제 요청 | 0.1 미만 |
| 합계(지금) | 약 0.6 |
| 뿌리 전환 PR-B 의 약 52 표 뒤(추정) | 약 4 |

늘 켜진 것은 없다. 이미지 받기는 GHCR 의 공개 패키지라 0 이다(ADR-0619 §7). 사장 승인 2026-12-02(둘째 코드 위치 설계의 월 12.5 USD 를
승인하며 표준 기능이 있으면 그것을 쓰라고 했고, 이 꼴이 그것이다).

## Consequences

- Lakekeeper 표는 바뀐 날 밤에 합쳐지고, 30 일 지난 스냅샷이 만료되고, 3 일 지난 고아가 지워진다. ILIS 의 다시 짓기 뒤 남는 작은 파일도
  첫 정비가 접는다(W121 3번).
- 릴리스 워크플로가 이미지 하나를 더 짓는다(커밋마다, 캐시된 층 위에서). 코드 위치는 그대로 하나다.
- 정비 run 이 실패하면 Dagster 의 run 실패 경보가 알린다. 다음 박자가 다시 한다.

## 하지 않은 것, 확인하지 못한 것

- dev 리그가 없어 이 이미지로 운영 표 전에 돌려 보지 못했다. 첫 운영 run(ILIS 표, 서빙하지 않는다)이 시험이다. T11b 가 같은 절차·설정을
  Spark 3.5.9·Iceberg 1.12.0 으로 보였고, 여기의 Spark 는 3.5.10 이다.
- `write` 권한의 벤딩 자격으로 고아를 지울 수 있는지는 T11b(운영자 권한)에서 보지 않았다. 첫 run 의 `remove_orphan_files` 결과가 답이다.
- PR CI 는 AWS 의 arm64 이미지를 짓지 않는다. 이 이미지는 main 의 aws-images 작업에서 처음 지어진다.
- 호스트 Spark 의 Iceberg(엔진 계약 1.11.0)는 올리지 않는다. Spark 4 는 쓰지 않는다(T11b 가 3.5 로 쟀다).

## 기각한 대안

- **정비만의 코드 위치(둘째 코드 서버).** ADR-0616 §2-2 의 꼴이지만 늘 켜진 서버가 월 약 12 USD 다. 하루 몇 분의 일에 맞지 않다(사장 2026-12-02).
- **`ecs/run_task_kwargs` 로 run 의 태스크 정의를 바꾼다.** 문서에 없는 쓰임이고, Spark 이미지가 AWS 위치의 코드 전부를 가져야 한다.
- **실행기를 상속해 `get_image_for_run` 을 바꾼다.** 공개 API 이지만 같은 까닭(이미지가 위치의 코드를 가져야 한다)에 우리 코드가 더 든다.
- **EMR Serverless(`dagster_aws.pipes.PipesEMRServerlessClient`).** 망은 막지 않는다: VPC 설정 없이는 "EMR Serverless blocks both
  inbound access to your applications and outbound internet access" 이지만, VPC 의 공용 서브넷("These have a route to an Internet
  Gateway")은 지원되고 일꾼의 공인 IPv4 요금이 붙으므로 NAT 없이 R2 에 닿는다
  (https://docs.aws.amazon.com/emr/latest/EMR-Serverless-UserGuide/vpc-access.html, https://aws.amazon.com/emr/pricing/). 비용은 하루 10 분,
  일꾼 둘(2 vCPU·8 GB)에 us-east-1 x86 값($0.052624/vCPU-시, $0.0057785/GB-시; 서울 값은 그 쪽에 없다)으로 월 약 1.5 USD 다(계산, 일꾼마다
  최소 1 분). 그래도 ECS 를 고른 까닭: EMR 의 사용자 이미지는 ECR 에 있어야 하고(ADR-0619 §7 은 ECR 을 두지 않는다), 그 밖에는 프로그램과
  Iceberg 1.12 jar 를 S3 버킷에 두어야 한다(새 자원); EMR 릴리스가 묶은 Iceberg 판을 1.12 로 갈아야 한다(T11b 가 잰 판); 비용이 ECS
  태스크(월 약 0.5 USD)보다 크다. 사장 2026-12-02: ECS 로 간다.
- **AWS Glue(`PipesGlueClient`).** Lakekeeper 의 끝점은 VPC 안에만 있으므로 Glue 작업은 VPC 연결이 있어야 하고, 그때 "No public IP
  addresses are assigned" 이며 "If your job needs to access both VPC resources and the public internet, the VPC needs to have a Network
  Address Translation (NAT) gateway" 다(https://docs.aws.amazon.com/glue/latest/dg/start-connecting.html). R2 에 닿으려면 NAT 게이트웨이가
  든다(이 플랫폼은 두지 않는다, ADR-0616 §1). 계산 비용도 Spark 작업 최소 2 DPU, DPU-시 $0.44, 1 분 최소로 하루 10 분이면 월 약 4.4 USD 다
  (https://aws.amazon.com/glue/pricing/, 지역 표시 없음).
- **데이터 코드 위치의 이미지에 Spark 를 넣는다.** 수집기 run 마다 Java 와 Spark(약 1 GB)를 더 받는다.
- **R2 Data Catalog 의 관리형 정비.** 이 카탈로그는 Lakekeeper 다. 관리형 합치기는 자격을 저장하는 순간 모든 표에 켜진다(2026-11-12 측정).
- **Lakekeeper Plus**(사지 않는다, ADR-0624 §5-4), **iceberg-rust 의 만료**(0.11 은 파일을 지우지 않는다).
- **절차의 인자로 보존을 준다.** 표를 읽는 다른 엔진의 만료가 다른 값을 쓰게 된다. 상류는 표 속성을 권한다.

## 2026-12-10 덧붙임: 레인이 쓰는 표는 모두, 그 표를 만드는 자산 뒤에 (W134)

호스트의 `lakehouse_maintenance` 를 걷기 전에 덮는 표를 맞대어 보았다.

- 계약 산출물의 표 187개 가운데 AWS 가 돌보지 않던 것은 60개였다.
  - 48개는 Lakekeeper 에 없는 옛 카탈로그의 표이고 쓰는 작업이 없다.
  - 9개는 계약이 멈춘 레인의 표다(토지 8, 등기 1, `paused_reason` 있음). 멈춘 동안은 아무도 쓰지 않는다.
  - 3개(`gold.place_link`, `gold.place_land_panel`, `gold.place_building_panel`)는 조각으로 나뉜 레인
    `gold_place_link_versions_build` 가 쓴다. 표 목록을 레인 자산 키 가운데 `iceberg/…` 에서 읽었으므로 조각 키만 가진 이
    레인의 표는 빠졌다.
- 결정: 돌보는 표는 이 릴리스 레인들의 쓰기 권한(Lakekeeper 선언, 표마다 쓰는 레인 하나)에서 읽는다. 각 표의 maintenance
  자산은 그 표를 만드는 자산 뒤에 선다. 표 자신의 자산이 있으면 그것이고, 없으면 쓰는 레인의 자산(조각들)이다
  (`maintenance.definitions` `materialized_by`). 이로써 돌보는 표는 127개에서 130개가 된다.
- 시험: `test_aws_maintenance.EveryDeclaredTableHasItsMaintenance.test_a_table_a_sliced_lane_writes_waits_on_its_slices`
