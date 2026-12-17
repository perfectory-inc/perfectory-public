# ADR 0138: 예약 작업은 한 풀을 슬롯으로 나눠 쓰고, 메모리 예산은 슬롯이 허락하는 모든 조합을 센다

- Status: Superseded by [ADR-0659](./0659-decisions-voided-by-the-host-retirement-and-the-removal-of-airflow-datahub-kafka-and-trino.md)(2026-12-17 호스트 은퇴); 이전 상태: Accepted
- Date: 2026-10-03
- Amends: [ADR-0122](./0122-airflow-starts-each-jobs-systemd-unit-and-waits-systemd-runs-it.md) §5 (`spark` 풀 1슬롯),
  [ADR-0118](./0118-scheduled-data-work-runs-in-airflow-and-reports-lineage.md) §6의 예산 계산(상주 + 가장 큰 일회성 + 예약분)

## Context

by-PNU 서빙 굽기(필지 ADR-0096, 건물 ADR-0100)를 Airflow 작업으로 옮기면서(PR #318) 두 가지가 부딪혔다.

1. 굽기는 최대 21시간 돈다. 1슬롯 `spark` 풀에 두면 매시 도는 지도 편집 접기(`map_edit_fold_*`, ADR-0112)와
   FLOOR 가 하루 종일 막힌다.
2. 따로 떼면 굽기가 20g Spark 작업 옆에서 돈다. ai-server 메모리 예산(`tools/host-memory-budget.contract.json`)은
   상주 서비스 + 가장 큰 일회성 작업 + 예비만 셌고, 예약 작업끼리 겹치는 경우는 세지 않았다. systemd 단위의
   `MemoryMax` 도 읽지 않았다.

2026-10-03 ai-server scratch 에서 쟀다(로컬 출력, R2·카탈로그 쓰기 없음, cgroup `memory.stat` 의 anon 최대).

| 무엇 | 행 | 익명 메모리 최대 | 걸린 시간 |
|---|---:|---:|---:|
| 필지 내보내기, 실제 샤드 `471` | 1,970,539 | 15,025,704,960 B (14.0GiB) | 4분 13초 |
| 필지 내보내기, 실제 샤드 `11` | 898,741 | 11,108,622,336 B (10.35GiB) | 3분 20초 |
| 건물 내보내기, 실제 샤드 `5` | 867,696 | 6,073,765,888 B (문서 조립에서 실패한 시점) | 56초 |
| 행정경계 접기의 Spark 일(쓰기 직전까지) | 5,067 | 2,004,770,816 B | 22초 |
| 산업단지 접기의 Spark 일(쓰기 직전까지) | 1,343 | 1,098,555,392 B | — |
| 계보 검토 probe (계보 표 아직 없음) | — | 441,217,024 B | — |

- Gold `parcel_panel` 은 39,861,511행이 데이터 파일 24개(파일당 약 166만 행)에 있다. 스캔은 파일 하나를 통째로
  디코딩한 뒤 거른다. 그래서 최대 메모리는 대략 (남긴 행 + 166만) × 약 4.1KB 이고, 두 측정의 기울기는 남긴 행당
  약 3.66KB, 바닥은 약 7.8GB 다. 행 상한을 낮춰도 바닥은 줄지 않는다.
- 행 상한 검사는 스캔이 끝난 뒤에 있었다. 첫 실행의 샤드 `4`(수백만 행)는 상한과 무관하게 전부 쥔 뒤에야 거부됐다.
- 20g Spark 작업은 접기가 아니라 FLOOR 다(`PipelineFull`, `--driver-memory 12g`). 접기와 계보는 driver 4g 이고,
  접기는 Spark 뒤에 타일 굽기(GDAL 4g, tippecanoe 8g)를 하나씩 돌린다.
- 건물 내보내기는 현재 Gold 스냅숏의 샤드 `5` 에서 `Gold unit is missing its source unit_pnu` 로 실패했다. 이 ADR
  의 범위 밖이며, 건물 레인의 첫 감독 실행 전에 풀어야 한다.

## Decision

1. **한 풀, 슬롯으로 나눈다.** `orchestration/jobs.v1.json` 의 `pools.spark` 는 3슬롯이다. FLOOR 와 계보 검토는
   3슬롯(혼자 돈다), 접기는 2슬롯(접기끼리는 겹치지 않는다 — Spark 실행이 이름이 고정된 init 컨테이너를 같이 쓴다),
   by-PNU 굽기는 1슬롯(접기 하나와 같이 돈다). 작업은 `pool_slots` 로 이를 적고 DAG 가 그대로 넘긴다.
   `AIRFLOW__CORE__PARALLELISM` 은 슬롯 합 + 1(4)이다.
2. **누가 먼저 도는지와 얼마나 기다리는지를 정한다.** Airflow 는 슬롯이 비면 들어가는 작업 중 `priority_weight`
   가 가장 큰 것을 먼저 시작하고, 들어가지 않는 무거운 작업을 건너뛰고 가벼운 작업을 시작하기도 한다. 그래서:
   - 무게: FLOOR·계보 10, 접기 5, 굽기 1 (`weight_rule` absolute).
   - 재시도: 작업마다 `retries`(기본 1, 5분 뒤). 굽기는 0 — 재시도는 21시간을 한 번 더 쥘 뿐이고 다음 날 이어 굽는다.
   - 차례 지키기: `takes_turns` 작업(굽기)은 같은 풀에서 자기 옆에서 돌 수 없는 작업(FLOOR·계보)이 자기 마지막
     시작 뒤에 한 번씩 시작하기 전에는 다시 시작하지 않는다. Airflow 의 문인 `start-scheduled-job.sh` 가 시작을
     기록하고 미룬다(종료 0, 아무것도 시작하지 않음). 이것이 없으면 여러 날 굽기가 실행마다 빈 슬롯을 먼저 잡아
     FLOOR 를 며칠씩 굶길 수 있다.
   - 상한: `job_specs.longest_wait_minutes` 는 기다리는 작업 옆에서 돌 수 없는 작업마다 한 실행(재시도 포함:
     (retries+1) × 시간 상한 + 지연)을 더하고, 함께여야만 막는 작업 묶음은 충분히 끝날 때까지를 더한다. 같거나 큰
     무게의 작업은 한 번씩 앞설 수 있고, 작은 무게의 작업은 차례가 올 때 이미 돌고 있을 수 있다. 이 상한이 자기 일정
     주기 20번을 넘으면 실패다. 지금 값: FLOOR 2,055분(약 34시간), 계보 2,295분(약 38시간), 접기 1,035분(약
     17시간 — FLOOR 와 계보가 둘 다 시간 상한까지 돌고 재시도된 경우), 굽기 770분.
3. **메모리 예산은 슬롯이 허락하는 모든 조합을 센다.** 예산 계약의 `scheduled_jobs` 는 풀에 든 작업마다 무엇을
   돌리는지 적는다: 호스트 프로젝트의 compose 서비스, 계약이 상한을 적은 컨테이너, 또는 그 systemd 단위의
   `MemoryMax`. 작업 하나는 그중 가장 큰 것을, 풀은 슬롯 합이 들어가는 모든 작업 집합의 합 중 가장 큰 것을 쥔다.
   합계 = 상주 + max(가장 큰 일회성 작업, 예약 작업 최대) + 예비. `MemoryMax` 가 없는 단위, 메모리 출처를 적지
   않은 작업, 없는 작업을 적은 항목, 호스트가 돌리지 않는 서비스를 가리키는 출처는 실패다
   (`scripts/guard/every-container-has-a-memory-cap.sh`, 자기 시험에 심은 위반 8개).
   지금 값: 접기 8g + 굽기 14g = 22g = 릴리스 빌드 22g → 60.94g / 62g.
4. **릴리스 빌드와 수동 Spark 적재는 예약 작업과 겹치지 않는다.** 빌드는 등록 작업이 돌면 시작을 거부한다(ADR-0137).
   수동 적재(`lakehouse-migrate.sh` 등 20g)는 DAG 를 멈춘 뒤에 돌린다. 그래서 셋 중 가장 큰 것 하나만 센다.
5. **접기는 측정한 크기의 Spark 를 쓴다.** `compose.lakehouse.yml` 의 `spark-small`(2560m = 접기 측정 최대 × 1.3).
   compose 정책이 `extends`·앵커를 금하므로 `spark` 를 그대로 옮겨 적고, 상한과 이름 말고는 같아야 한다는 것을
   `test_the_small_spark_differs_from_spark_only_in_its_cap_and_name` 이 검사한다. driver 플래그는 4g 그대로이고, 커지면 그 접기만 cgroup OOM 으로 실패한다(Slack 경보).
   계보 검토는 실제 일이 아직 없어(probe 만) 잴 수 없으므로 20g `spark` 에 남는다.
6. **굽기는 측정한 크기로 묶는다.** 두 레인 내보내기의 행 상한은 900,000(샤드 `11` 의 측정이 직접 덮는 값)이고,
   스캔은 상한을 넘는 첫 행에서 멈춘다(상한만큼만 쥐고 거부). 단위 `foundation-by-pnu-serving-bake.service` 는
   `MemoryMax=14G`(측정 11.1GB × 1.3). 두 레인은 한 단위가 차례로 돈다: 필지 14g 와 건물(측정 미완)을 나란히
   두면 예산(23.06g 여유)에 들어간다고 보일 수 없다. 한 레인이 실패해도(상한에 걸린 OOM 포함, `OOMPolicy=continue`)
   다른 레인은 돌고, 단위는 실패한다. 14G 는 로컬 출력으로 잰 값이다. R2 경로(동시 쓰기 128개와 최대 90만 개의
   목록 키)는 감독 실행에서 다시 잰다.
7. **릴리스가 빌드하는 tippecanoe 이미지도 자기 빌더 상한을 갖는다.** `tools/release-build.contract.json` 의
   `builders.tippecanoe`(측정값은 그 항목의 `memory_reason`). 빌더는 이미지마다 따로 만든다.

## Consequences

- 매시 접기는 21시간 굽기 옆에서 돈다. 대신 FLOOR 는 최악 약 34시간, 계보 검토는 약 38시간 밀릴 수 있다(굽기
  한 실행 + 이미 돌던 접기 + 같은 무게의 상대, 재시도 포함). 굽기는 Gold 에 새 스냅숏이 있을 때만 돈다.
- 굽기는 FLOOR 와 계보가 한 번씩 돌 때마다 한 번만 시작한다. 21시간에 끊긴 전국 굽기는 다음 차례에 이어 굽고,
  FLOOR·계보가 늦게 돌면 그날 굽기는 미뤄진다(로그에 `deferred`). 첫 전국 필지 굽기는 실행 약 4번, 날짜로는 4일
  이상이다.
- Gold 가 전국 굽기 한 번보다 자주 바뀌면 굽기마다 "moved during the bake" 로 멈춘다: 발행은 없고, 반쯤 쓴 세대는
  서빙되지 않은 채 남으며(로그에 `abandoned: generation N`), 지우는 것은 수동이다. Gold 를 만드는 쪽이 굽기 주기에
  맞춰야 한다.
- 전국 필지 굽기(행 상한 900,000): 잎 샤드 252개(첫 실행은 거부·분할되는 부모 27개 추가), 샤드마다 전 표 스캔
  약 155초 → 스캔 약 11시간. R2 쓰기 39,861,511개를 실측 약 160개/초로 약 69시간. 합 약 81시간, 21시간 실행
  4번에 걸쳐 목록 이어 굽기로 끝난다. 상한 200만이면 117샤드·약 75시간이라 상한을 낮춘 비용은 약 6시간이다.
- 알려진 비용: 파일 하나를 통째로 디코딩하는 바닥(약 7.8GB)과 빈 샤드도 전 표를 스캔하는 것. 접두사 필터를
  스캔 안(행 그룹·통계)으로 밀어 넣으면 둘 다 준다. 후속 작업이다.
- 새 예약 작업을 `spark` 풀에 넣으려면 예산 계약에 메모리 출처를 적어야 하고, 그 조합이 호스트에 들어가야 한다.

## 개정 기록

- 2026-10-10: 굶주림 상한의 셈법을 [ADR-0171](./0171-scheduled-jobs-are-chained-by-the-data-their-runs-changed.md) §5 가 고쳤다. 더 가볍고 슬롯이 같거나 많은 작업은 앞질러 시작하지 못하므로, 차례가 왔을 때 이미 돌고 있는 가장 나쁜 묶음으로 한 번만 센다. 입력으로 시작하는 작업의 주기는 먹이는 작업과 대체 시각 중 가장 짧은 것이다. 상한(20 주기)은 그대로다. 위 결정 본문은 고치지 않았다.
- 2026-11-12: §2 의 "무게: FLOOR·계보 10, 접기 5, 굽기 1" 은 [ADR-0558](./0558-a-job-outranks-every-job-of-its-pool-that-reads-what-it-writes-from-the-pipeline-graph.md) 이 갈았다. 작업이 적는 무게는 열 칸씩 띄운 단계이고, Airflow 가 쓰는 무게는 파이프라인 그래프에서 계산한다(생산자가 소비자보다 앞). 계보 검토는 단계를 적지 않는다.

## 개정 각주 — 2026-11-23, ADR-0605

슬롯 무게(`pool_slots`), 슬롯 조합을 다 세는 메모리 셈, 굶김 상한(`STARVATION_CYCLES`)은 [ADR-0605](./0605-scheduled-job-pools-are-cut-by-the-resource-they-guard-and-counted-by-dagsters-own-pools-and-a-jobs-wait-is-measured-not-computed.md) 가 대신한다: 풀은 지키는 자원으로 나누고(spark 1·duckdb 2·gpu 1), 한 run 은 한 칸이며, 기다림은 잰다.
