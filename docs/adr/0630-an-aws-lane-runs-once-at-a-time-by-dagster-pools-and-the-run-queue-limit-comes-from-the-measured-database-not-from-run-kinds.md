# ADR 0630: AWS 의 레인은 한 번에 run 하나만 돈다(Dagster 풀) — 줄의 한도는 잰 데이터베이스에서 나오고, run 종류별 한도는 없다

- Status: Accepted (코디네이터 2026-12-02 W120: 계획 수락, Q1 "(a), 단 끊긴 run 이 하루 일을 다시 하면 (b)" → (b); Q2 dev 레일의 이전은 보류: 사장이 늘 켠 dev 레일을 없애고 그 카나리를 CI 의 임시 환경에서 돌릴지 정하는 중이다, prod 데이터베이스는 어느 쪽이든 dev 레일의 짐 없이 잰다)
- Date: 2026-12-02
- 고치는 곳: [ADR-0616](./0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md) §5
  (풀은 쿼터가 있거나 겹치면 안 되는 수집기에만 → 모든 레인에 칸 1; Gold 의 커밋 충돌에 풀을 두지 않는다 → 레인의 두 run 은 겹치지 않는다;
  db.t4g.micro 의 연결 계산으로 정한 "모두 10, 수집 3, Silver 1" → 아래 3·4), [ADR-0623](./0623-an-aws-job-starts-by-condition-reaches-the-lakehouse-through-short-credentials-vended-per-lane-and-has-no-time-number-of-its-own.md)
  §3(플랫폼의 한 천장 = 하루 → 한시적으로 사흘, 아래 1).
- 그대로: run 재시도(ADR-0616 §4 의 표), 시작 조건(ADR-0623 §1), 레인 계약(`config/aws-platform.contract.json` `collect.lanes`).
- 함께 읽는 것: [ADR-0612](./0612-the-dagster-run-queue-has-no-tag-limit-because-a-run-its-full-pool-holds-back-still-takes-a-place-of-every-tag-limit-it-carries.md)(호스트의 줄에 태그 한도를 두지 않은 이유),
  ADR-0605(호스트의 풀), ADR-0574 §5(크기 = 잰 최고 × 1.5), ADR-0624(카탈로그, dev 레일).

## Context

**사장의 질문(2026-12-02).** 실거래가 수집과 공매 수집은 같이 도나, 하나씩 도나? run 이 길어져도 AWS 가 일을 다 받나?

**같이 돈다.** run 은 저마다 ECS 태스크다(ADR-0616 §2-1). 12-01 공매 매일 run(15:11-18:23Z)과 RTMS 역사 백필 run 3e6d12f9(18:24Z 부터,
W101c 추정 약 41 h)는 겹쳤다. 그러나 줄의 한도(`dagster.yaml` `concurrency.runs`: 모두 10, 그중 `perfectory-platform/kind` 가
collect 인 run 3, silver 인 run 1)는 수집기 15 개쯤과 표 48 개가 옮겨 오면(뿌리 전환 PR-A·PR-B) 막힌다: 35 h 백필과 3 h 공매가
수집 칸 셋 중 둘을 쥐고, 2.5 h 산단 공고(ILIS) 재적재 하나가 다른 모든 표의 적재를 막는다. 그 한도는 "db.t4g.micro 의 연결 약 80"
이라는 계산에서 나왔다.

**잰 것(2026-11-25 ~ 12-02 00:50Z, CloudWatch·ECS·Service Quotas, 읽기만).**

| 한계 | 잰 최고 | 한도 | 남은 것 |
|---|---|---|---|
| RDS 연결(`DatabaseConnections`, 1분 최대) | 36(12-01 23:36Z, RTMS·ILIS 적재·수집 둘). run 없는 때 중앙값 26, 최대 29 | 약 80(공식, 읽지 않음) | 약 44 |
| RDS 메모리(`FreeableMemory` 최소, `SwapUsage` 최대) | 61 MiB, 스왑 229 MiB | 1 GiB | 없음 |
| RDS CPU(`CPUUtilization` 시간 평균) | 16 % 상시. `CPUCreditBalance` 11-29 06Z 부터 0, 12-01 부터 초과 크레딧 과금(시간당 약 7.5) | 기준선 10 %(t4g.micro, unlimited) | 없음 |
| Dagster 데몬 CPU(ECS 서비스, 0.25 vCPU) | 12-02 01Z 까지 한 시간 평균 79 %, 최대 100 % | 0.25 vCPU | 없음 |
| Fargate 온디맨드 vCPU(`L-3032A538`) | 약 2.5 | 140 | 약 137 |
| 한꺼번에 도는 run | 4(12-01 23:39Z) | 10 / 수집 3 / Silver 1 | 닿은 적 없음 |

- run 없는 때의 연결 26 중 약 24 는 Dagster 가 아니다: dev Lakekeeper 레일(카탈로그 둘, OpenFGA 하나, `config/lakekeeper-dev.contract.json`
  `databases.instance: null` = 플랫폼의 공유 인스턴스)이 11-27 02:07Z 에 섰을 때 연결이 0-2 에서 8-12 로, 06:43Z 에 24 로 올랐고,
  `FreeableMemory` 가 약 160 MiB 에서 85 MiB 로 떨어지고 스왑이 쌓이기 시작했다. Dagster 의 세 서비스만 돌던 11-26 에는 연결 1-2, CPU 6 % 였다.
- RDS CPU 의 계단(11-27 10Z +5 %p, 11-28 18Z +4 %p)은 데몬 CPU 의 계단(15 → 30 → 39 %)과 같은 시각이다. dev 레일의 서비스는 1 % 다.
  데몬의 자동화 평가가 레인마다 DB 를 묻는다: 레인이 늘면 같이 는다.
- run 하나의 몫(1분 연결을 그 분에 돈 run 과 맞춤, 11-27 12Z ~ 12-02 00:45Z): 공매만 +0(중앙값), RTMS 만 +3(중앙값)·+8(최대),
  RTMS 와 ILIS 적재 +5·+10. 선언된 상한은 run 의 Dagster 일꾼 1-2(dagster-postgres 0.29.27 NullPool)와 발행기의 sqlx 풀 10(기본값)이다.

**두 번의 중복 run(이틀).** 진행 중이면 시작하지 않는 지킴이는 조건(`~in_progress()`)이라 센서가 내는 run 에만 걸린다.
W101c 가 손으로 띄운 공매 따라잡기는 예약 run 이 한 일을 다시 했고, 손으로 띄운 RTMS ECS 태스크는 레인의 첫 run 과 겹쳤다.

**읽은 것(dagster 1.13.27·dagster-aws 0.29.27 의 소스).**

| 사실 | 어디서 |
|---|---|
| 줄은 run 마다 태그 한도를 먼저 세고 그다음 풀을 본다: 풀이 막은 run 도 그 패스에서 태그 한도의 자리를 쓴다 | `_daemon/run_coordinator/queued_run_coordinator_daemon.py` `_get_runs_to_dequeue` |
| 풀의 단위가 `run` 이면 진행 중인 run 은 끝날 때까지 제 op 들의 풀마다 칸 하나를 센다. run 의 풀은 실행 계획에서 나온다(`run_op_concurrency.all_pools`): 누가 run 을 냈는지와 상관없다 | `_core/op_concurrency_limits_counter.py` `GlobalOpConcurrencyLimitsCounter` |
| `concurrency.pools.default_limit` 은 한도가 따로 없는 풀에 처음 쓸 때 그 값을 넣는다 | 같은 파일 `_initialize_pool_limits` |
| `EcsRunLauncher` 는 run 의 태그만 읽는다(`ecs/task_overrides`·`ecs/cpu`·`ecs/memory`): 자산 그래프에서 낸 run 에는 레인의 역할이 없다 | `dagster_aws/ecs/launcher.py` |
| 줄은 `dagster/priority` 내림차순, 같은 값은 선착순 | `_priority_sort` |
| `run_monitoring.max_runtime_seconds` 를 넘은 run 은 태그 `dagster/max_runtime` 이 없으면 끝내고(`terminate` = ECS StopTask) 실패로 적는다. 도는 run 의 태그는 바꿀 수 없다 | `_daemon/monitoring/run_monitoring.py` `check_run_timeout` |

**끊긴 run 이 잃는 것(코디네이터의 조건, 2026-12-02 확인).** 끊으면 ECS 는 컨테이너의 PID 1(`dagster api execute_run`, 진입점·init 없음)에
SIGTERM 을, 30 초 뒤(`stopTimeout` 없음 = 기본값) SIGKILL 을 보낸다. Dagster 는 SIGTERM 을 SIGINT 로 받아 스텝에
`DagsterExecutionInterruptedError`(`BaseException`, `KeyboardInterrupt` 아님)를 던진다. 그때 `collect_lane.run()` 은
`with subprocess.Popen(...)` 안이고, Python 3.14 의 `Popen.__exit__` 는 `KeyboardInterrupt` 가 아니면 자식이 끝나기를 기다린다.
자식(발행기 `collect-data-go-kr-rtms`)은 SIGTERM 을 받지 않고 끝날 때까지 아무것도 찍지 않으므로(줄 702·703 뿐) 기다림은
SIGKILL 까지 간다. 그래서 상태를 R2 에 올리는 `collect()` 의 `finally` 는 돌지 않는다. 발행기는 달마다 상태를 **태스크의 로컬 파일**에
쓴다(`state.save` 매달); R2 의 상태 객체는 run 의 끝에 한 번 쓰인다. 다음 run 은 이전 run 의 상태에서 시작하고 계획(`plan_months`)은
그 상태만 보므로, 끊긴 run 이 낸 달 전부를 다시 묻는다(객체는 체크섬 키라 같은 것으로 떨어지지만 호출과 하루 예산은 다시 쓴다).
**3e6d12f9 를 24 h 에 끊으면 그날까지의 일을 다시 한다.**

## Decision

### 1. 천장은 백필이 끝날 때까지 사흘 — 그 뒤 하루로

`run_monitoring.max_runtime_seconds` 는 259200(사흘)이다: 한 번뿐인 RTMS 역사 백필 run 3e6d12f9 의 W101c 추정 41 h × 1.5 = 62 h 를
덮는 가장 작은 날 수. 도는 run 의 태그를 바꿀 수 없으니 인스턴스의 값만이 그 run 을 지킨다. 레인별 `dagster/max_runtime` 태그는 두지
않는다(코디네이터: 백필은 한 번이고 매일 run 은 짧다). 그 run 이 끝나면 86400 으로 되돌린다(아래 6 의 둘째 PR). 끊긴 run 이 진행을
잃는 갈래(로컬 상태가 R2 에 닿지 못함)는 이 ADR 의 일이 아니다: 수집 엔진·발행기의 일로 코디네이터에게 넘긴다.

### 2. 레인 하나는 한 번에 run 하나 — Dagster 의 풀

- 레인마다 Dagster 풀 하나, 이름은 레인의 id(계약의 `collect.lanes` 키 = 작업 id)다. 레인의 자산 op 가 그 풀을 단다
  (`multi_asset(pool=...)`).
- `dagster.yaml`: `concurrency.pools.granularity: run`, `default_limit: 1`. 한도를 따로 정하는 풀은 없다.
- 풀은 op 에 붙어 run 의 실행 계획에서 나오므로 **run 을 낸 길과 상관없이** 걸린다: 센서, 예약, UI 의 시작, 레인의 job, 백필.
  레인의 둘째 run 은 줄에서 기다린다(센서는 진행 중인 레인에 run 을 내지 않는다, ADR-0623 §1).
- 사람이 레인을 시작하는 길은 **레인의 Dagster job** 하나다(이름 = 레인 id, 레인의 run 태그를 싣는다: 역할·크기·레인). 손으로 띄운 ECS
  태스크는 길이 아니다: Dagster 가 모르는 run 은 어떤 풀도 막지 못한다.
- 지킴이: 시험이 AWS 정의를 Dagster 자신의 줄(`QueuedRunCoordinatorDaemon` 의 dequeue)에 넣어, 같은 레인의 두 run(센서의 run 과 레인
  job 의 run, 자산 그래프의 run)이 겹치지 않고 다른 레인의 run 은 그 옆으로 나감을 보인다. 막는 사고: 위의 두 중복 run.
- 상류의 틈 하나: Dagster 1.13.27(과 upstream master)은 처음 보는 풀을 그 dequeue 패스에서 만들고(`default_limit`) 다음 패스부터 센다
  (`GlobalOpConcurrencyLimitsCounter`: 풀 목록을 만들기 전에 읽는다). 레인의 첫 run 이 줄에 든 그 패스에 같은 레인의 run 이 하나 더
  있으면 둘 다 나간다. 센서는 줄에 있는 run 도 진행 중으로 보아 둘째를 내지 않으므로, 그 창은 배포 뒤 레인마다 처음 한 번, 사람이 같은
  몇 초 안에 둘째를 낼 때뿐이다. 시험이 그 상류 동작을 고정한다: 바뀌면 이 줄을 다시 읽는다.

### 3. run 종류별 한도는 없다 — 총 한도는 데이터베이스에서

- `tag_concurrency_limits`(수집 3, Silver 1)를 지운다. ADR-0612 의 이유가 여기서도 그대로다: 태그 한도는 풀보다 먼저 세어, 풀이 막은
  레인의 둘째 run 이 같은 종류의 다른 레인 자리를 쓴다.
- `max_concurrent_runs` = ⌊(`max_connections` − 예약 연결 − 서비스의 잰 최고) ÷ run 하나의 연결 상한⌋. 넷 다 계약 값이다
  (`config/aws-platform.contract.json`): `max_connections` 는 파라미터 그룹으로 정한 값, 예약은 RDS 의 superuser 몫, 서비스의 최고는
  run 없는 때의 1분 최대(29)에서 dev 레일이 늘 쥔 몫(11-27 의 두 계단, 약 22)을 뺀 7, run 하나의 상한은 선언된 12(일꾼 2 + sqlx 10;
  잰 최고 8 × 1.5 와 같다).
- 시험이 `dagster.yaml` 의 수를 그 계산과 같게, 그리고 **레인 수 ≤ `max_concurrent_runs`** 를 지킨다: 모든 레인이 한꺼번에 돌 수 있고,
  줄은 레인의 둘째 run 만 쥔다. 레인을 더하는 PR 이 그 식을 넘기면 시험이 거부한다: 그때 그 PR 이 잰 것으로 다음 단계를 고른다
  (큰 등급, 연결 풀러(RDS Proxy 또는 PgBouncer), 또는 적재가 원장 연결을 덜 쓰게).

### 4. 데이터베이스는 잰 것에 맞춘다

- 플랫폼의 RDS 는 db.t4g.medium(4 GiB, 2 vCPU, 기준선 20 %)이다: 레인 16 개를 모두 한꺼번에 돌리는 연결과(위 3), 잰 메모리 사용
  (약 1.2 GiB, 스왑 포함) × 1.5 와 CPU 16 % 를 담는 가장 작은 등급. small(2 GiB)은 연결 식에서 레인 16 개를 담지 못한다.
- `max_connections` 은 플랫폼 인스턴스의 파라미터 그룹에 정한다(카탈로그 prod 인스턴스와 같은 방식, `infra/aws-lakekeeper/database.tf`):
  연결 경보의 몫이 수가 된다.
- 크기는 dev Lakekeeper 레일의 짐 없이 정한다(코디네이터 2026-12-02): 레일의 자리는 사장이 정하는 중이다(Status). 레일이 공유
  인스턴스에 남는 동안 그 약 23 연결은 연결 경보(80 %)가 본다.
- 원장과 Dagster 저장소를 나누지 않는다: 원장의 몫은 run 당 3-8 연결로, 한계가 아니었다. 풀러도 아직 두지 않는다: 연결은 한계가 아니었다.

### 5. 데몬은 0.5 vCPU

데몬은 0.25 vCPU 의 100 % 에 닿아 틱이 늦는다(위 표). ADR-0574 의 규칙으로 0.198 vCPU × 1.5 = 0.30 → Fargate 의 다음 크기 0.5 vCPU,
메모리는 그 크기의 최소 1 GB(`dagster.services.daemon`). 레인이 늘면 다시 잰다.

### 6. 긴 run 과 굶주림 — 우선순위도, 백필 풀도 두지 않는다

긴 run(RTMS 백필 하루 넘게, 공매 3 h, ILIS 재적재 2.5 h)은 제 레인의 칸 하나와 총 한도의 자리 하나만 쥔다. 총 한도가 레인 수 이상이므로
(위 3) 긴 run 이 다른 레인을 기다리게 하지 않는다. 그래서 `dagster/priority` 도, 백필과 매일 일을 나누는 풀도 필요 없다: 가장 단순한 것.

### 7. 순서

| PR | 무엇 | 언제 |
|---|---|---|
| 첫째(이 ADR) | 1(천장 사흘), 5(데몬) | 지금: 3e6d12f9 가 24 h 에 끊기기 전(12-02 18:24Z) |
| 둘째 | 2·3·4, 천장을 하루로 되돌림 | 3e6d12f9 가 끝난 뒤(인스턴스 등급을 바꾸는 재시작이 도는 run 을 끊지 않게) |

## Consequences

- 월 비용(서울, 2026-12-02 AWS Price List): RDS db.t4g.micro 0.025 → db.t4g.medium 0.102 USD/h 로 +56.21, 지금 내는 초과 CPU 크레딧
  (시간당 약 7.5 크레딧 × 0.075 USD/vCPU-h) −6.84, 데몬 0.25 → 0.5 vCPU·0.5 → 1 GB 로 +8.29(Fargate ARM 0.03725·0.00409).
  합 약 +57.7 USD/월. 보고만 한다(출시 전).
- 레인이 늘어 시험이 한도를 넘기면 그 PR 이 다음 단계를 정한다(3).
- 손으로 레인을 시작하려면 Dagster 에서 레인의 job 을 시작한다. 자산 그래프의 "Materialize" 로 낸 run 은 레인의 역할이 없어
  첫 비밀 읽기에서 실패한다(풀은 그래도 걸린다).
- 끊긴 run 이 로컬 상태를 잃는 갈래는 남는다(1): 천장을 하루로 되돌린 뒤 하루를 넘는 run 은 다시 그 갈래에 든다.

## 기각한 대안

- **레인별 태그 한도(`perfectory-platform/lane`, `applyLimitPerUniqueValue`)**: 태그는 센서가 싣는 run 에만 있다. UI·백필의 run 에는
  없어 지킴이가 비고, 태그 한도는 풀보다 먼저 세는 문제(ADR-0612)도 같다.
- **종류 한도를 키우기만(수집 3 → 6 등)**: 긴 run 이 칸을 쥐는 모양이 그대로고, 수는 다시 추측이다.
- **백필 전용 풀·우선순위**: 총 한도가 레인 수 이상이면 할 일이 없다(6).
- **RDS Proxy·PgBouncer 지금**: 연결은 한계가 아니었다. sqlx 의 준비된 문장과 Dagster 의 LISTEN 이 세션을 묶어 풀러의 이득도
  작다. 레인이 식을 넘길 때(3) 다시 본다.
- **레인별 `dagster/max_runtime`**: 백필은 한 번이다(코디네이터).
