# ADR 0632: AWS 의 Iceberg 표 정비는 상류 Spark 이미지의 코드 위치 하나가 Lakekeeper 표마다, 바뀐 날 한 번, 상류 절차로 한다 — 보존과 파일 크기는 조정기가 쓰는 표 속성이다

- Status: Accepted
- Date: 2026-12-02
- Builds on: [ADR-0624](./0624-the-lakehouse-catalog-is-self-hosted-open-source-lakekeeper-and-it-holds-only-table-pointers-commits-credentials-grants-and-protection.md)
  §5(표 정비를 돌리는 것, 사장 결정 '가')·P5·A5, [ADR-0616](./0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md)
  §2-2(이미지가 다른 일은 코드 위치가 다르다), [ADR-0619](./0619-the-aws-platform-account-is-one-opentofu-stack-pinned-to-its-account-with-its-budget-first-and-images-from-ghcr.md)
  §7·[ADR-0620](./0620-the-aws-images-are-built-for-arm64-on-githubs-arm-runner-and-signed-by-a-second-named-job-of-the-release-workflow.md)(이미지),
  [ADR-0631](./0631-a-bronze-object-silver-load-commits-once-per-table-per-pass-and-compares-each-object-with-the-pass-head-and-the-rows-before-it.md)
  §5(적재 기록의 같은 커밋 사본), [ADR-0630](./0630-an-aws-lane-runs-once-at-a-time-by-dagster-pools-and-the-run-queue-limit-comes-from-the-measured-database-not-from-run-kinds.md)
  §2(자동화 감지기의 틱), ADR-0633(dev 리그 철거, W120)
- Amends: `infra/lakehouse/contracts/lakehouse-maintenance.contract.json` 에 AWS 의 정비(`aws`)를 더한다. 호스트의 정비 작업(`lakehouse_maintenance`)은
  그대로 Basin 표를 정비한다.
- 결정한 사람: 코디네이터 2026-12-02(W121 2번, 번호 예약, 범위 승인). 비용은 사장 승인을 받은 뒤 적용한다(아래 "비용").

## Context

- Lakekeeper 카탈로그의 표(지금 산업용지 분양공고 둘, ILIS 고시 둘; 뿌리 전환 PR-B 뒤 48 개 더)를 정비하는 것이 아무것도 없다. 쓰는 쪽은
  커밋마다 매니페스트 하나와 작은 파일을 남긴다. ADR-0631 전의 ILIS 다시 짓기는 객체마다 표마다 파일 하나를 남겼다(240 객체에 표마다 약 240).
  ADR-0631 뒤에도 판마다 파일과 매니페스트가 하나씩 쌓이고, 스냅샷은 만료되지 않으며, 죽은 run 의 파일은 지워지지 않는다. 계약의 목적이
  적은 2026-08-30 의 상태(데이터 파일 3,160 개 평균 5 MB, 만료 없음, 고아 정리 없음)가 이 카탈로그에서 다시 자란다.
- ADR-0624 §5 가 정한 것: 상류 그대로의 Spark 컨테이너가 Iceberg 의 정비 절차(`expire_snapshots`·`remove_orphan_files`·`rewrite_data_files`)를
  돌리고, Dagster 가 그것을 자산으로 그 표를 쓰는 자산 뒤에 예약한다. 도메인 규칙은 그 안에 없다: 보존은 표 속성(`history.expire.*`)과 참조
  보존의 태그다. 자격은 벤딩뿐이고 `s3.delete-enabled=true` 가 있어야 한다(T11b, 2026-11-27: 소프트 삭제 창고가 보낸 false 로는 지웠다고 세고
  아무것도 지우지 않았다).
- T11b 탐침(Lakekeeper 스택의 maintenance.tf 와 probes 의 maintenance.py)이 dev 리그에서 그 꼴을 보였다: Spark 3.5.9 + Iceberg 1.12.0,
  운영자의 벤딩 자격, `prefix_listing`, 참조를 지킨 만료. dev 리그는 ADR-0633 으로 걷혔고 두 파일은 이 ADR 을 기다리며 꺼져 있었다.
- ADR-0616 §2-2: 실행기는 run 의 태스크를 그 작업이 속한 코드 위치의 이미지로 띄운다. 그래서 도구가 다른 일은 코드 위치를 따로 두고, 둘째
  태스크(`PipesECSClient`)는 쓰지 않는다.
- 상류 문서(Iceberg 1.12 `spark-procedures`): `expire_snapshots` 에 `older_than`·`retain_last` 를 주지 않으면 표의 만료 속성을 쓰고, 가지와
  태그가 가리키는 스냅샷은 지우지 않는다. `remove_orphan_files` 의 기본은 3 일보다 묵은 파일이다. Dagster 1.13 `AutomationCondition.on_cron`:
  박자가 지난 뒤 모든 상류가 갱신되면 그 박자에 한 번 요청한다.
- 만료는 요약을 지운다(2026-11-12 R2 관리형 만료 측정). 재실행 가드가 읽는 적재 기록은 ADR-0631 §5 의 같은 커밋 사본이 지킨다.

## Decision

1. **정비는 코드 위치 `maintenance` 하나다.** 이미지는 버전 계약이 핀한 상류 Spark 이미지(`apache/spark:3.5.10-scala2.12-java17-python3-ubuntu`,
   호스트의 Spark 와 같은 digest)에서 시작해 Iceberg 1.12.0 의 런타임 두 개(`iceberg-spark-runtime-3.5_2.12`, `iceberg-aws-bundle`, Maven Central,
   sha256 핀)와 AWS 코드 위치와 같은 Dagster 패키지(그 이미지의 Python 3.10 에 맞춘 해시 잠금)와 이 위치의 정의만 더한다
   (`orchestration/dagster/Dockerfile.maintenance`). 릴리스 워크플로의 aws-images 작업이 커밋마다 linux/arm64 로 짓고(`<commit>-aws-maintenance`)
   GHCR 에 digest 로 올린다. 입력 해시로 건너뛰지 않는 것은 정의가 생성된 선언(추적되지 않는 파일)을 읽어서다: 새 표가 그 해시를 바꾸지
   않는다. Iceberg jar 의 층은 그 위치의 BuildKit 캐시가 checksum 으로 들고 있어, 한 번 지은 뒤에는 Maven Central 에 가지 않는다
   (2026-11-19 Maven Central 이 러너를 거절했다). 올리기 전에 이미지 안에서 망 없이 정의·인스턴스·`spark-submit` 이 뜨는지 본다. 코드 서버는
   다른 위치와 같은 꼴이다(`infra/aws/code-servers.tf`, 계약의 `dagster.code_locations`, 위치마다 제 이미지 변수 `image`).
2. **표마다 자산 하나, 바뀐 날 한 번.** 생성된 선언(`config/lakekeeper-declaration.v1.json`)의 표마다 `maintenance/<네임스페이스>/<표>` 자산이
   그 표의 자산(`iceberg/<네임스페이스>/<표>`)에 기대고, `AutomationCondition.on_cron(<계약의 박자>)` 로 선다: 박자 뒤 그 표가 바뀌면 그날
   한 번이다. 바뀌지 않은 표는 정비할 것이 없다. 박자는 계약의 값이고(ADR-0623: 수집기의 박자와 같은 꼴), 자동화 감지기는 하나이며 계약의
   `dagster.automation.minimum_interval_seconds` 로 돈다(ADR-0630 §2). 정비 run 은 한 번에 하나다(실행 대기열이 종류 `maintenance` 를
   1 로 묶는다, `aws/dagster.yaml`). 크기는 계약의 값이다(2 vCPU, 8 GB).
3. **절차는 상류 그대로, 계약의 순서로.** 합치기(`rewrite_data_files`: 목표 크기는 표 속성, 대상은 목표의 `trigger_small_file_fraction`
   보다 작은 파일, 묶음은 `trigger_small_file_count` 개 이상, `partial-progress` 는 계약의 커밋 수) → 매니페스트 다시 쓰기
   (`rewrite_manifests`: 커밋마다 하나씩 쌓이는 매니페스트를 접는다) → 월말 태그(`monthly-YYYY-MM`, 지난달 말의 `main` 스냅샷에
   `CREATE TAG IF NOT EXISTS … RETAIN 12 개월`; 12 월은 `yearly-YYYY` 도, 보존 없이) → 만료(`expire_snapshots(table)`, 인자 없이 표 속성으로)
   → 고아 정리(`remove_orphan_files(table, prefix_listing => true)`, 기본 3 일, 계약의 `orphan_cleanup.safety_days`). 계약의 `tables.<표>.skip`
   은 그 걸음을 건너뛴다. 실행기는 결과를 줄마다 JSON 으로 적고 자산의 metadata 로 낸다. 자격은 출력하지 않는다.
4. **보존과 파일 크기는 표 속성이고 조정기가 쓴다**(ADR-0624 §2 의 표: "보존·파일 크기 속성도 조정기가 쓴다"). 선언된 표마다 계약에서
   `history.expire.max-snapshot-age-ms`(= `retain_days`), `history.expire.min-snapshots-to-keep`(= `retain_last`),
   `write.target-file-size-bytes`(= `target_file_bytes`). 없으면 만들고(빠진 표를 만드는 것과 같다), 다르면 드리프트다(운영에서는 실패).
   월말 태그의 보존은 Iceberg 의 참조 보존(`RETAIN`, 태그 스냅샷의 커밋 시각부터)이다: ADR-0624 P4 의 "월말은 참조 보존의 태그로". 계약의
   "태그가 이름한 달로 센다"는 Spark 호스트 작업의 규칙으로 남는다.
5. **자격은 벤딩뿐.** 주체 `maintenance`(Cognito 클라이언트 하나)는 선언된 모든 표에 `write` 를 받는다(조정기가 선언의 레인처럼 준다). 그
   슬롯은 정비 run 의 역할만 읽는다(레인 슬롯과 같은 꼴). run 은 그 역할로 슬롯을 읽어 Spark 설정을 태스크의 작업 디렉터리(0600)에 쓰고,
   명령줄에 비밀을 두지 않는다. 카탈로그 설정은 T11b 의 것이다: REST, `X-Iceberg-Access-Delegation: vended-credentials`, `S3FileIO`,
   `s3.delete-enabled=true`, `rest-catalog-purge=true`.
6. **순서.** ADR-0631 의 같은 커밋 사본(#1830)이 적용된 뒤에만 이 위치가 만료를 돌린다: 그 전의 커밋은 기록을 요약에만 가졌다. 코드 서버는
   비용 승인 뒤 적용된다.
7. **탐침을 지운다.** Lakekeeper 스택의 T11b 탐침(maintenance.tf, probes 의 maintenance.py)은 이 위치가 대신한다(ADR-0633 이 이 ADR 에 맡겼다).
8. **지킴이(ADR-0001).** 선언의 모든 표가 정비 자산을 갖고, 실행기의 절차와 순서가 계약의 것인지 `orchestration/tests` 가 확인한다. 막는
   사고는 계약의 목적이 적은 2026-08-30 의 상태다: 정비되지 않는 표가 하나도 없게 한다.

## 비용(계산, Fargate ARM 서울: vCPU-시 0.03725, GB-시 0.00409 USD)

| 항목 | 월 USD |
|---|---|
| 코드 서버(0.25 vCPU, 0.5 GB, 상시) | 8.3 |
| 그 공인 IPv4 | 3.65 |
| Cloud Map 인스턴스 | 0.10 |
| 정비 run(2 vCPU, 8 GB, 지금의 표 넷에 하루 약 10 분) | 0.5 |
| R2 목록·삭제 요청 | 0.1 미만 |
| 합계(지금) | 약 12.5 |
| 뿌리 전환 PR-B 의 48 표 뒤(추정) | 약 16 |

이미지 받기는 GHCR 의 공개 패키지라 0 이다(ADR-0619 §7, 태스크는 공인 주소로 받는다).

## Consequences

- Lakekeeper 표는 바뀐 날 밤에 합쳐지고, 30 일 지난 스냅샷이 만료되고, 3 일 지난 고아가 지워진다. ILIS 의 다시 짓기 뒤 남는 작은 파일도
  첫 정비가 접는다(W121 3번).
- 코드 위치가 둘이 되고, 릴리스 워크플로가 이미지 하나를 더 짓는다(커밋마다, 캐시된 층 위에서). 데이터 위치처럼 릴리스마다 코드 서버가 새로 뜬다.
- 정비 run 이 실패하면 Dagster 의 run 실패 경보가 알린다(`alerts.py` 와 같은 꼴). 다음 박자가 다시 한다.

## 하지 않은 것, 확인하지 못한 것

- dev 리그가 없어 이 이미지로 운영 표 전에 돌려 보지 못했다. 첫 운영 run(ILIS 표, 서빙하지 않는다)이 시험이다. T11b 가 같은 절차·설정을
  Spark 3.5.9·Iceberg 1.12.0 으로 보였고, 여기의 Spark 는 3.5.10 이다.
- `write` 권한의 벤딩 자격으로 고아를 지울 수 있는지는 T11b(운영자 권한)에서 보지 않았다. 첫 run 의 `remove_orphan_files` 결과가 답이다.
- 호스트 Spark 의 Iceberg(엔진 계약 1.11.0)는 올리지 않는다. 호스트 작업은 떠난다.
- Spark 4 는 쓰지 않는다(T11b 가 3.5 로 쟀다).

## 기각한 대안

- **데이터 코드 위치의 이미지에 Spark 를 넣는다.** 수집기 run 마다 Java 와 Spark(약 1 GB)를 더 받는다.
- **`PipesECSClient` 로 상류 Spark 태스크를 띄운다.** ADR-0616 §2-2 가 쓰지 않기로 했다.
- **R2 Data Catalog 의 관리형 정비.** 이 카탈로그는 Lakekeeper 다. 그리고 관리형 합치기는 자격을 저장하는 순간 모든 표에 기본으로 켜진다
  (2026-11-12 측정).
- **Lakekeeper Plus.** 사지 않는다(ADR-0624 §5-4).
- **iceberg-rust 의 만료.** 0.11 은 파일을 지우지 않는다(ADR-0624 §5-4).
- **절차의 인자로 보존을 준다.** 표를 읽는 다른 엔진의 만료가 다른 값을 쓰게 된다. 상류는 표 속성을 권한다.
