# ADR 0630: AWS 의 레인은 한 번에 run 하나만 돈다(Dagster 풀) — 줄의 한도는 잰 데이터베이스에서 나오고, run 종류별 한도는 없으며, 레인의 자동화는 30 초마다 묻지 않는다

- Status: Accepted (코디네이터 2026-12-02 W120: 계획 수락. Q1 "(a), 단 끊긴 run 이 하루 일을 다시 하면 (b)" → (b). 사장 2026-12-02:
  "더 사기 전에 왜 더 쓰는지 고쳐라", 늘 켠 dev Lakekeeper 레일은 없앤다(ADR-0633) — 크기는 그 짐 없이 잰다)
- Date: 2026-12-02
- 고치는 곳: [ADR-0616](./0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md) §5
  (풀은 쿼터가 있거나 겹치면 안 되는 수집기에만 → 모든 레인에 칸 1; Gold 의 커밋 충돌에 풀을 두지 않는다 → 레인의 두 run 은 겹치지 않는다;
  db.t4g.micro 의 연결 계산으로 정한 "모두 10, 수집 3, Silver 1" → 아래 4·5), [ADR-0623](./0623-an-aws-job-starts-by-condition-reaches-the-lakehouse-through-short-credentials-vended-per-lane-and-has-no-time-number-of-its-own.md)
  §1(레인의 조건을 Dagster 의 기본 30 초마다 평가 → 계약의 간격, 아래 2), §3(플랫폼의 한 천장 = 하루 → 한시적으로 사흘, 아래 1).
- 그대로: run 재시도(ADR-0616 §4 의 표), 시작 조건의 모양(ADR-0623 §1), 레인 계약(`config/aws-platform.contract.json` `collect.lanes`).
- 함께 읽는 것: [ADR-0612](./0612-the-dagster-run-queue-has-no-tag-limit-because-a-run-its-full-pool-holds-back-still-takes-a-place-of-every-tag-limit-it-carries.md)(호스트의 줄에 태그 한도를 두지 않은 이유),
  ADR-0605(호스트의 풀), ADR-0574 §5(크기 = 잰 최고 × 1.5), ADR-0633(dev Lakekeeper 레일을 없앰).

## Context

**사장의 질문(2026-12-02).** 실거래가 수집과 공매 수집은 같이 도나, 하나씩 도나? run 이 길어져도 AWS 가 일을 다 받나? 그리고: DB 와 데몬의
CPU 는 왜 자라나?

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

- **연결과 메모리는 dev 레일의 몫이다.** run 없는 때의 연결 26 중 약 23 은 Dagster 가 아니다: dev Lakekeeper 레일(카탈로그 둘, OpenFGA
  하나, `config/lakekeeper-dev.contract.json` `databases.instance: null` = 플랫폼의 공유 인스턴스)이 11-27 02:07Z 에 섰을 때 연결이
  0-2 에서 8-12 로, 06:43Z 에 24 로 올랐고, `FreeableMemory` 가 약 160 MiB 에서 85 MiB 로 떨어지고 스왑이 쌓이기 시작했다. Dagster 의
  세 서비스만 돌던 11-26 에는 연결 1-2, CPU 6 % 였다. 레일은 ADR-0633 으로 없어진다.
- **CPU 는 레인마다 30 초인 자동화 틱이다.** RDS CPU 의 계단(11-27 10Z +5 %p, 11-28 18Z +4 %p)은 데몬 CPU 의 계단(15 → 30 → 39 %)과
  같은 시각이다. dev 레일의 서비스는 1 % 다. 데몬의 로그(12-02 00:40-01:13Z): AssetDaemon 이 레인의 자동화 센서 15 개를 하나씩,
  저마다 약 35 초마다 평가한다 — 분당 25.2 틱, 틱마다 1.15 초, 벽시계의 48 %. 다른 루프(SensorDaemon 의 알림 센서 둘, 감시, 줄)는
  로그 줄의 7 %다. 같은 정의를 Dagster 1.13.27 의 시험 인스턴스에서 돌린 결과: 틱 하나 = SQL 52 문, CPU 약 0.18 초(노트북), 레인의
  크기와 상관없다. 틱이 없는 데몬 반복(5 초마다, `MIN_INTERVAL_LOOP_SECONDS`)은 센서마다 마지막 틱 하나를 읽는다. 그래서 일은
  레인 수 × 평가 횟수로 자란다. 운영의 틱 하나는 데몬에서 약 0.47 vCPU-초다(0.198 vCPU ÷ 분당 25.2 틱).
- run 하나의 연결 몫(1분 연결을 그 분에 돈 run 과 맞춤, 11-27 12Z ~ 12-02 00:45Z): 공매만 +0(중앙값), RTMS 만 +3(중앙값)·+8(최대),
  RTMS 와 ILIS 적재 +5·+10. 선언된 상한은 run 의 Dagster 일꾼 1-2(dagster-postgres 0.29.27 NullPool)와 발행기의 sqlx 풀 10(기본값)이다.

**두 번의 중복 run(이틀).** 진행 중이면 시작하지 않는 지킴이는 조건(`~in_progress()`)이라 센서가 내는 run 에만 걸린다.
W101c 가 손으로 띄운 공매 따라잡기는 예약 run 이 한 일을 다시 했고, 손으로 띄운 RTMS ECS 태스크는 레인의 첫 run 과 겹쳤다.

**읽은 것(dagster 1.13.27·dagster-aws 0.29.27 의 소스).**

| 사실 | 어디서 |
|---|---|
| 줄은 run 마다 태그 한도를 먼저 세고 그다음 풀을 본다: 풀이 막은 run 도 그 패스에서 태그 한도의 자리를 쓴다 | `_daemon/run_coordinator/queued_run_coordinator_daemon.py` `_get_runs_to_dequeue` |
| 풀의 단위가 `run` 이면 진행 중인 run 은 끝날 때까지 제 op 들의 풀마다 칸 하나를 센다. run 의 풀은 실행 계획에서 나온다(`run_op_concurrency.all_pools`): 누가 run 을 냈는지와 상관없다 | `_core/op_concurrency_limits_counter.py` `GlobalOpConcurrencyLimitsCounter` |
| 처음 보는 풀은 그 패스에서 `default_limit` 으로 만들어지고, 그 패스는 풀 목록을 만들기 전에 읽어 다음 패스부터 센다(upstream master 도 같다) | 같은 파일 `_initialize_pool_limits`, `configured_queued_pool_names` |
| `EcsRunLauncher` 는 run 의 태그만 읽는다(`ecs/task_overrides`·`ecs/cpu`·`ecs/memory`): 자산 그래프에서 낸 run 에는 레인의 역할이 없다 | `dagster_aws/ecs/launcher.py` |
| 자동화 센서 하나가 낸 run 들은 그 센서의 `run_tags` 를 싣는다. 다른 run 태그가 필요한 자산 묶음은 제 센서를 둔다(문서의 방법). `minimum_interval_seconds` 기본 30 | `_core/definitions/automation_condition_sensor_definition.py` |
| AssetDaemon 은 5 초마다 돌고(`MIN_INTERVAL_LOOP_SECONDS`, 설정 없음), 간격이 된 센서마다 틱 하나를 순서대로 평가한다 | `_daemon/asset_daemon.py` |
| `run_monitoring.max_runtime_seconds` 를 넘은 run 은 태그 `dagster/max_runtime` 이 없으면 끝내고(`terminate` = ECS StopTask) 실패로 적는다. 도는 run 의 태그는 바꿀 수 없다 | `_daemon/monitoring/run_monitoring.py` `check_run_timeout` |

**끊긴 run 이 잃는 것(코디네이터의 조건, 2026-12-02 확인).** 끊으면 ECS 는 컨테이너의 PID 1(`dagster api execute_run`, 진입점·init 없음)에
SIGTERM 을, 30 초 뒤(`stopTimeout` 없음 = 기본값) SIGKILL 을 보낸다. Dagster 는 SIGTERM 을 SIGINT 로 받아 스텝에
`DagsterExecutionInterruptedError`(`BaseException`, `KeyboardInterrupt` 아님)를 던진다. 그때 `collect_lane.run()` 은
`with subprocess.Popen(...)` 안이고, Python 3.14 의 `Popen.__exit__` 는 `KeyboardInterrupt` 가 아니면 자식이 끝나기를 기다린다.
자식(발행기 `collect-data-go-kr-rtms`)은 SIGTERM 을 받지 않고 끝날 때까지 아무것도 찍지 않으므로 기다림은 SIGKILL 까지 간다.
그래서 상태를 R2 에 올리는 `collect()` 의 `finally` 는 돌지 않는다. 발행기는 달마다 상태를 **태스크의 로컬 파일**에 쓰고, R2 의
상태 객체는 run 의 끝에 한 번 쓰인다. 다음 run 의 계획(`plan_months`)은 그 상태만 보므로 끊긴 run 이 낸 달을 모두 다시 묻는다
(객체는 체크섬 키라 같은 것으로 떨어지지만 호출과 하루 예산은 다시 쓴다). **3e6d12f9 를 24 h 에 끊으면 그날까지의 일을 다시 한다.**

## Decision

### 1. 천장은 백필이 끝날 때까지 사흘 — 그 뒤 하루로

`run_monitoring.max_runtime_seconds` 는 259200(사흘)이다: 한 번뿐인 RTMS 역사 백필 run 3e6d12f9 의 W101c 추정 41 h × 1.5 = 62 h 를
덮는 가장 작은 날 수. 도는 run 의 태그를 바꿀 수 없으니 인스턴스의 값만이 그 run 을 지킨다. 레인별 `dagster/max_runtime` 태그는 두지
않는다(코디네이터: 백필은 한 번이고 매일 run 은 짧다). 그 run 이 끝나면 86400 으로 되돌린다(아래 8 의 둘째 PR). 끊긴 run 이 진행을
잃는 갈래(로컬 상태가 R2 에 닿지 못함)는 이 ADR 의 일이 아니다: 수집 엔진·발행기의 일로 코디네이터에게 넘긴다.

### 2. 레인의 자동화는 계약의 간격으로 — 더 사기 전에 덜 쓴다

- 레인마다 자동화 센서 하나는 그대로다: 레인의 run 은 레인의 역할·크기를 run 태그로 싣고(위 표), 센서 하나가 여러 레인을 맡으면
  같은 틱에 요청된 레인들이 한 run, 한 역할로 묶인다.
- 그 센서의 평가 간격은 `dagster.automation.minimum_interval_seconds`(계약, 300)다. 모든 박자는 하루 한 번이고(레인의 원천 계약)
  적재는 수집을 따르므로, 시작은 한 걸음마다 많아야 5 분 늦는다 — 하루의 약속(ADR-0623 §3) 앞에서 무시할 만하다. 그 값은 예상 레인
  63 개(W109g 의 표 48 개와 수집기 약 15 개)에서 분당 12.6 틱, 약 0.1 vCPU 로 데몬 0.25 vCPU 의 2/3 아래다(ADR-0574). 그 조건을
  채우는 가장 작은 값은 180 초다.
- 잰 효과(같은 정의, Dagster 1.13.27, 데몬의 5 초 반복 10 분): 30 초에서 분당 SQL 902 문·CPU 5.03 초, 300 초에서 126 문·0.72 초
  (노트북). 운영의 전·후(데몬 CPU, RDS CPU, 분당 틱)는 배포 뒤에 같은 CloudWatch 지표로 잰다.
- 데몬은 0.25 vCPU 그대로다: 커진 것은 일의 수였다. 데이터베이스의 크기는 이 간격과 dev 레일의 제거(ADR-0633) 뒤에 남은 것으로
  정한다(아래 5).

### 3. 레인 하나는 한 번에 run 하나 — Dagster 의 풀

- 레인마다 Dagster 풀 하나, 이름은 레인의 id(계약의 `collect.lanes` 키 = 작업 id)다. 레인의 자산 op 가 그 풀을 단다
  (`multi_asset(pool=...)`).
- `dagster.yaml`: `concurrency.pools.granularity: run`, `default_limit: 1`. 한도를 따로 정하는 풀은 없다.
- 풀은 op 에 붙어 run 의 실행 계획에서 나오므로 **run 을 낸 길과 상관없이** 걸린다: 센서, 예약, UI 의 시작, 레인의 job, 백필.
  레인의 둘째 run 은 줄에서 기다린다(센서는 진행 중인 레인에 run 을 내지 않는다, ADR-0623 §1).
- 사람이 레인을 시작하는 길은 **레인의 Dagster job** 하나다(이름 `<레인 id>_job` — 레인 id 는 레인의 op 이름이라 job 이 가지면 Dagster 가
  거부한다 — 레인의 run 태그를 싣는다: 역할·크기·레인). 손으로 띄운 ECS 태스크는 길이 아니다: Dagster 가 모르는 run 은 어떤 풀도 막지 못한다.
- 상류의 틈 하나: Dagster 는 처음 보는 풀을 다음 패스부터 센다(위 표). 센서는 줄에 있는 run 도 진행 중으로 보아 둘째를 내지 않으므로,
  그 창은 배포 뒤 레인마다 처음 한 번, 사람이 같은 몇 초 안에 둘째를 낼 때뿐이다. 시험이 그 상류 동작을 고정한다: 바뀌면 이 줄을 다시 읽는다.
- 지킴이: 시험이 AWS 정의를 Dagster 자신의 줄(`QueuedRunCoordinatorDaemon` 의 dequeue)에 넣어, 같은 레인의 두 run(센서의 run, 레인 job 의
  run, 자산 그래프의 run)이 겹치지 않고 다른 레인의 run 은 그 옆으로 나감을 보인다. 막는 사고: 위의 두 중복 run.

### 4. run 종류별 한도는 없다 — 총 한도는 데이터베이스에서

- `tag_concurrency_limits`(수집 3, Silver 1)를 지운다. ADR-0612 의 이유가 여기서도 그대로다: 태그 한도는 풀보다 먼저 세어, 풀이 막은
  레인의 둘째 run 이 같은 종류의 다른 레인 자리를 쓴다.
- `max_concurrent_runs` = ⌊(`max_connections` − 예약 연결 − 서비스의 잰 최고) ÷ run 하나의 연결 상한⌋. 넷 다 계약 값이다
  (`config/aws-platform.contract.json`): `max_connections` 는 파라미터 그룹으로 정한 값, 예약은 PostgreSQL 17 의 superuser 몫,
  서비스의 최고는 dev 레일 없이 run 없는 때의 1분 최대, run 하나의 상한은 선언된 12(일꾼 2 + sqlx 10; 잰 최고 8 × 1.5 와 같다).
- 시험이 `dagster.yaml` 의 수를 그 계산과 같게, 그리고 **레인 수 ≤ `max_concurrent_runs`** 를 지킨다: 모든 레인이 한꺼번에 돌 수 있고,
  줄은 레인의 둘째 run 만 쥔다. 레인을 더하는 PR 이 그 식을 넘기면 시험이 거부한다: 그때 그 PR 이 잰 것으로 다음 단계를 고른다
  (큰 등급, 연결 풀러(RDS Proxy 또는 PgBouncer), 또는 적재가 원장 연결을 덜 쓰게).

### 5. 데이터베이스는 남은 것에 맞춘다

- 크기는 2(간격)와 ADR-0633(dev 레일 없음) 뒤에 남은 것으로 정한다: 메모리는 잰 최고 × 1.5, CPU 는 등급의 기준선 아래, 연결은 위 4 의
  식이 레인을 모두 담는 가장 작은 등급. 값은 계약(`database`)에 둔다.
- `max_connections` 은 플랫폼 인스턴스의 파라미터 그룹에 정한다(카탈로그 prod 인스턴스와 같은 방식, `infra/aws-lakekeeper/database.tf`):
  연결 경보의 몫이 수가 된다. 연결과 남은 메모리에 경보를 둔다: 11-27 ~ 12-02 에 61 MiB 와 스왑 229 MiB 에도 울린 것이 없었다.
- 원장과 Dagster 저장소를 나누지 않는다: 원장의 몫은 run 당 3-8 연결로, 한계가 아니었다. 풀러도 아직 두지 않는다: 연결은 한계가 아니었다.

### 6. 긴 run 과 굶주림 — 우선순위도, 백필 풀도 두지 않는다

긴 run(RTMS 백필 하루 넘게, 공매 3 h, ILIS 재적재 2.5 h)은 제 레인의 칸 하나와 총 한도의 자리 하나만 쥔다. 총 한도가 레인 수 이상이므로
(위 4) 긴 run 이 다른 레인을 기다리게 하지 않는다. 그래서 `dagster/priority` 도, 백필과 매일 일을 나누는 풀도 필요 없다: 가장 단순한 것.

### 7. 공인 IPv4 — 그대로 둔다

하루 내내 과금되는 약 10 개(11-29 에 243.6 주소-시간)는 늘 켠 태스크 열 개다: Dagster 셋(웹서버·데몬·코드 서버), dev Lakekeeper 셋,
prod Lakekeeper 넷(카탈로그 둘·authz 둘). run 은 하루 몇 주소-시간이다(11-29: 공매 3.45 h 와 몇 분). 서울 값(2026-12-02): 주소 하나
0.005 USD/h, 열 개 36.5 USD/월. 표준의 대안은 더 비싸다: NAT 게이트웨이 0.059 USD/h(43.1 USD/월)에 GB 당 0.059; 인터페이스
엔드포인트는 하나에 영역마다 0.013 USD/h 이고 GHCR·R2·원천은 여전히 인터넷이다; IPv6 는 ghcr.io·apis.data.go.kr·
openapi.onbid.co.kr 에 AAAA 가 없어 IPv4 를 없애지 못한다. 줄이는 길은 늘 켠 태스크의 수다: dev 레일의 셋은 ADR-0633 으로 사라진다
(약 11 USD/월).

### 8. 순서

| PR | 무엇 | 언제 |
|---|---|---|
| 첫째(이 ADR) | 1(천장 사흘), 2(간격) | 지금: 3e6d12f9 가 24 h 에 끊기기 전(12-02 18:24Z) |
| ADR-0633 | dev Lakekeeper 레일을 없앰 | 크기를 재기 전 |
| 둘째 | 3·4·5, 천장을 하루로 되돌림 | 3e6d12f9 가 끝나고 dev 레일이 사라진 뒤(인스턴스 등급을 바꾸는 재시작이 도는 run 을 끊지 않게) |

## Consequences

- 데몬과 RDS 의 CPU 가 레인 수에 덜 묶인다: 틱의 비용은 레인 수 × 60 ÷ 간격으로 자란다. 레인이 크게 늘면 간격을 그 식으로 다시 본다.
- 레인이 시작하기까지 많아야 간격만큼(5 분) 늦는다.
- 레인이 늘어 시험이 한도를 넘기면 그 PR 이 다음 단계를 정한다(4).
- 손으로 레인을 시작하려면 Dagster 에서 레인의 job 을 시작한다. 자산 그래프의 "Materialize" 로 낸 run 은 레인의 역할이 없어
  첫 비밀 읽기에서 실패한다(풀은 그래도 걸린다).
- 끊긴 run 이 로컬 상태를 잃는 갈래는 남는다(1): 천장을 하루로 되돌린 뒤 하루를 넘는 run 은 다시 그 갈래에 든다.
- 월 비용은 둘째 PR 이 데이터베이스의 등급과 함께 적는다. 이 PR 은 비용을 더하지 않고, 지금 내는 초과 CPU 크레딧(약 6.84 USD/월)을 덜어야 한다.

## 기각한 대안

- **데몬과 데이터베이스를 먼저 키우기**: 일의 수가 레인마다 자라므로, 키운 크기도 레인과 함께 다시 모자란다(사장 2026-12-02).
- **센서 하나가 모든 레인을**: 같은 틱의 레인들이 한 run·한 역할로 묶인다. 레인의 역할을 run 밖에서 줄 길이 `EcsRunLauncher` 에 없다.
- **레인별 태그 한도(`perfectory-platform/lane`, `applyLimitPerUniqueValue`)**: 태그는 센서가 싣는 run 에만 있다. UI·백필의 run 에는
  없어 지킴이가 비고, 태그 한도는 풀보다 먼저 세는 문제(ADR-0612)도 같다.
- **종류 한도를 키우기만(수집 3 → 6 등)**: 긴 run 이 칸을 쥐는 모양이 그대로고, 수는 다시 추측이다.
- **백필 전용 풀·우선순위**: 총 한도가 레인 수 이상이면 할 일이 없다(6).
- **RDS Proxy·PgBouncer 지금**: 연결은 한계가 아니었다. sqlx 의 준비된 문장과 Dagster 의 LISTEN 이 세션을 묶어 풀러의 이득도
  작다. 레인이 식을 넘길 때(4) 다시 본다.
- **레인별 `dagster/max_runtime`**: 백필은 한 번이다(코디네이터).

**2026-12-02 덧붙임(W119c): 끊긴 run 도 상태를 올린다.** 위 Context 의 "끊긴 run 이 잃는 것"을 고친다. AWS 레인은 발행기를 Dagster 의
`PipesSubprocessClient(forward_termination=True)` 로 띄운다(`aws/definitions.py` `pipes_launcher`). 스텝이
`DagsterExecutionInterruptedError` 를 받으면 그 클라이언트가 발행기에 SIGINT 를 보내고, 계약의
`dagster.pipes.termination_timeout_seconds`(10)만큼 기다린 뒤 다시 던진다. 레인의 명령에는 SIGINT 처리기가 없으므로 곧바로 끝난다. 그러면
`collect()` 의 `finally` 가 새 열쇠로 상태를 R2 에 올린다. 상태 파일은 어느 순간에 끊겨도 온전하다: 옆에 쓰고 바꿔 단다(`write_json_file`, 온비드·RTMS·
실거래·법정동의 저장). `stopTimeout` 은 dagster-aws 0.29.27 의 실행기가 정하지 못하므로(W120 확인) 그 10 초와 올리기가 Fargate 기본 30 초
안에 든다. 그래서 끊긴 run 의 다음 run 은 끊긴 때까지 낸 것을 다시 묻지 않는다. 실제 끊기로는 아직 보지 않았다: 운영에서 run 을 처음 끊을 때
상태 객체가 생기는지 본다.

## 덧붙임 (2026-12-02, W120)

§4·§5 의 수가 정해졌다(코디네이터 2026-12-02: "small, 그리고 run 은 쓰는 연결만 잡는다").

- **run 이 잡는 연결**: 레인 명령의 풀은 sqlx 기본 10 이 아니라 계약(`config/ledger-database.contract.json`)이 정한다. 순차 2, 나란한
  일은 폭 + 1, 최대 9(#1870). 18 레인 명령 13 개를 코드로 살폈다(법원경매 레인은 같은 날 들어왔다). 열하나는 한 번에 하나씩 하고 중첩 획득이 없다. vworld 파일 적재(4)와
  건물 허브(적재 4, 측정 8)만 나란하다. Enhanced Monitoring 의 백엔드 목록에서 RTMS 수집기는 최대 2 연결이었다.
- **큐 한도**(2026-12-03 다시 잼, 코디네이터 결정): 레인 수가 아니라 DB 연결 예산에서 나온다. run 하나가 최악일 때 잡는 연결은 워커 2 에
  명령의 원장 풀을 더한 것이다. 원장 풀은 계약이 레인마다 밝힌다(`dagster.run_queue`): 순차 2, 나란한 레인(`concurrent_lanes`)은
  폭 + 1 이고 최대 9, 원장을 열지 않는 레인(`ledgerless_lanes`)은 0 이다. 그 선언은 코드가 부르는 것과 같아야 한다
  (`test_publisher_pool.py`). 그렇게 세니 전에는 순차로 센 나란한 레인이 셋 있었다(건물 허브 훑기, 필지고유번호 변동연혁, vworld 훑기).
  루트 전환(S, #1854)으로 레인이 32 개가 되어 모두 한꺼번에 돌면 163 이다. 경보선 120 도 `max_connections` 150 도 넘는다. 그래서
  `max_concurrent_runs` 는 가장 비싼 run 들의 최악 합이 경보선 120 에서 예약 5 와 서비스 7 을 뺀 108 안에 드는 가장 큰 수, 20 이다
  (11·11·11·7·7 과 4 열다섯 = 107, 하나 더하면 111). 그다음 run 은 큐에서 기다린다. 박자는 하루에 흩어져 있어 기다림은 드물다.
  더 큰 인스턴스나 `max_connections` 는 바꾸지 않는다. 레인이 늘어도 한도는 시험이 계약에서 다시 계산하고, dagster.yaml 이 다르면 실패한다.
  파일이 여럿인 레인의 파일 자산(건축HUB 표제부, ADR-0623 의 2026-12-03 W101e 덧붙임)도 레인의 풀에 든다. 그래서 계획 run 과
  파일 run 은 같이 돌지 않고, 레인의 연결은 그대로다(계획은 원장을 쓰지 않는다).
- **유지보수**(ADR-0632): 종류 태그 한도 대신 제 풀 `lakehouse_maintenance` 로 한 번에 하나다. 종류·레인 태그는 라벨로 남는다(UI).
- **클래스**: db.t4g.small. micro 는 원인을 고치고(§2) dev 리그가 빠진 뒤에도(ADR-0633) run 없이 CPU 9.9 % 로 기준선 10 % 에 닿았다.
  여유 메모리는 76 MiB, 스왑은 75 MiB 였다. 서울 월 37.23 USD 로, micro 18.25 + 초과 크레딧과 비교한다.
- **천장**: RTMS 백필 run 3e6d12f9 는 12-02 09:27Z 에 일시적 전송 오류로 스스로 끝났다(상태는 저장됨). 백필이 끝날 때까지 259200 을 유지한다(§1).

**2026-12-03 덧붙임(W101f, 코디네이터 결정): 플랫폼이 끊은 수집기 run 은 스스로 한 번 다시 돈다. ADR-0616 §2-7 을 고친다.** 이 ADR 의
DB 등급 변경(#1872)은 적용할 때 DB 를 몇 분 다시 띄운다. 그때 돌던 run 은 끊긴다. 지금까지 수집기는 스텝이 실패한 run 을 다시
돌리지 않고 다음 박자(하루 뒤)를 기다렸다(ADR-0616 §2-7, ADR-0565 §3). 이제 수집기 레인도 Dagster 의 run 재시도를 한 번 받는다
(`collect.collector_run_retries` 1, `dagster/retry_on_asset_or_op_failure` true, 레인의 run 태그). 재시도의 결정과 시작은 모두 DB 가
있어야 하므로, DB 가 돌아온 뒤에야 시작한다(Dagster 1.13.27 에는 재시도 지연이 없다).

1. **규칙이 끝낸 run 은 다시 돌지 않는다**: 제공자가 수집기를 막았거나 계정을 거절했을 때, 또는 계획한 API 가 모두 할당량 초기화까지
   세워졌을 때다. 이때 명령은 `provider_outcome::Stopped` 이고, Dagster 아래에서는 결과 `stopped` 를 보내고 0 으로 끝난다
   (`exit_if_stopped`). 스텝은 그 낱말을 보고 제 run 의 `dagster/retry_on_asset_or_op_failure` 를 false 로 단다. Dagster 는 재시도를
   정할 때 run 의 태그를 새로 읽는다(`instance/methods/event_methods.py`). DB 오류 문자열은 맞춰 보지 않는다. 연결이 끊긴 것은
   멈춤이 아니다.
2. **재시도는 저장된 상태에서 이어 간다**: 실패한 run 도 상태를 저장하고, 재시도는 그 상태를 읽는다. 그래서 이미 담은 달과 파일은
   다시 묻지 않는다.

시험: `test_a_run_cut_by_the_platform_is_retried_and_a_stopped_one_is_not`, `test_a_retry_reads_the_state_the_failed_run_saved`,
`a_block_a_refusal_or_a_parked_run_is_a_stop_and_a_lost_connection_is_not`, `test_the_run_tags_are_the_lane_s_role_and_size_and_no_time_number`.

**2026-12-04 덧붙임(W101g, 코디네이터 결정): 원천 키를 쓰는 레인은 그 키의 풀에 든다.** data.go.kr 의 초당 한도(HTTP 429, 코드 23
`LIMITED_NUMBER_OF_SERVICE_REQUESTS_PER_SECOND_EXCEEDS_ERROR`, `X-RateLimit-Limit 35`)는 서비스 키에 건다고 본다. 2026-12-04 17:07-17:20Z
노트북에서 같은 키로 API 마다 1.5 초에 한 번 물었는데도 12 API 중 3-6 개가 그 429 를 냈고, 어느 API 인지는 매번 달랐다. 그런데 Onbid 와 RTMS 는
같은 키로 서로 다른 ECS 작업에서 묻고, root ADR-0629 의 키 속도(`KEY_RATE`)는 제 프로세스의 요청만 본다. 그래서 두 run 이 겹치면
어느 속도도 키의 실제 요청을 모른다. `collect_lane.pool(job_id, lane)` 은 레인이 계약에 `secrets` 로 선언한 원천 키가 있으면 풀
`key/<키>` 를, 없으면 레인 이름을 돌려준다. 풀마다 한 자리이니 한 키로는 run 하나만 돈다. 그 run 의 적응 속도가 키의 요청을 모두 보고
한도를 스스로 찾는다. 키의 run 이 하나뿐인데도 코드 23 이 오면 바깥 이용자가 키를 함께 쓰는 것이다(코디네이터가 사장에게 묻는다). 분산 제한기도, 손으로 적은 숫자도 없다. 키를 둘 선언한 레인은 정의 때 거절한다(run 은 풀 하나). 같은 규칙으로
VWorld 로그인 레인 셋(필지 판·지번 변경 이력·데이터셋 쓸기)도 한 번에 하나씩 돈다. juso 키는 레인 하나라 달라지는 것이 없다.
Dagster 풀은 이름만 같으면 자리를 나눈다(1.13.27 `_validate_pool`: 공백 없는 문자열,
https://docs.dagster.io/guides/operate/managing-concurrency). 시험: `test_a_run_of_a_provider_key_holds_every_lane_that_asks_with_the_key`
(Dagster 의 dequeue 그대로).

같은 키의 run 이 함께 기다리면 Onbid 가 먼저다. 레인 계약의 `priority`(Onbid 1, 나머지는 Dagster 기본 0)가 run 태그 `dagster/priority`
가 된다. Dagster 1.13.27 의 dequeue 는 풀을 보기 전에 우선순위로 줄을 세운다(`_priority_sort`). Onbid 가 오래 기다리는 것은 RTMS 의
한 번뿐인 밀린 달 run(키의 최대 속도로 약 2.5 시간) 동안이고, 코디네이터가 받아들였다. RTMS 를 짧은 run 으로 쪼개는 것(달 조각마다 Dagster
파티션)은 키를 몇 시간 잡는 run 이 일상이 될 때 다시 본다. 시험: 같은 이름의 시험에 Onbid 가 먼저 큐에 든 RTMS 를 앞지르는 경우를 더했다.

키를 잡은 run 은 기다리는 run 에 양보한다(코디네이터 결정). 할당량 답이 아닌 429 는 끝없이 기다리므로(root ADR-0629 덧붙임 e), 그 run 이
풀을 몇 시간 잡으면 Onbid 의 매시 run 이 굶는다. 숫자 없이 Dagster 의 상태로 닫는다. 키를 선언한 레인의 op 는 명령이 도는 동안 계약의
`dagster.automation.minimum_interval_seconds` 마다 인스턴스의 큐를 본다(`queued_lanes`, `collect_lane.waiting_on_pool`). 같은 풀의 run 이
줄 서 있으면 `FOUNDATION_PLATFORM_YIELD_FILE` 의 파일을 만든다. 명령은 429 를 기다리다 그 파일을 보면 상태를 저장하고 WARN 'yielded' 로
끝난다. op 는 그 run 에 태그 `perfectory-platform/yielded` 를 단다. 레인의 run 상태 센서 `<레인>_requeue`(Dagster `run_status_sensor`,
SUCCESS)가 그 태그의 run 뒤에 레인의 job 을 다시 띄운다. 기다리던 run 은 먼저 줄 섰고 우선순위도 높으니 먼저 선다. 시험:
`test_a_run_of_a_key_yields_to_a_queued_run_of_its_pool_and_is_started_again_after`(Dagster 의 인스턴스와 센서 문맥).

**2026-12-04 덧붙임(W123n): 레인의 파일 run 은 그 레인의 run 보다 한 단계 뒤에 선다.** V-World 정리 레인의 RAON 묶음 밀린 것
(2026-12-03 21:19Z, 200 파일)은 파일마다 run 하나로 레인의 풀에 줄 섰다(Dagster 1.13.27 의 자동화 센서는 백필을 내지 않으면 파티션마다
run 요청을 만들고 백필 정책을 읽지 않는다: `automation_tick_evaluation_context.build_run_requests`). 큐는 우선순위가 같으면 먼저 든
순서라, 그 뒤에 든 레인의 날마다 계획은 밀린 파일 모두(파일당 약 5 분, 약 18 시간)를 기다렸을 것이다. 위 덧붙임 뒤로는 V-World 로그인
레인 셋이 한 풀이라 셋 모두 그랬을 것이다. 이제 `collect_lane.files_run_tags` 가 파일 run 에 `dagster/priority` 를 레인의 우선순위보다
1 낮게 단다(레인에 `priority` 가 없으면 -1). 같은 풀에 계획이 줄 서면 계획이 다음이고, 계획은 돌고 있는 파일 하나만 기다린다. 손으로 적은
숫자는 없다: "파일은 계획 뒤"라는 규칙 하나다. 시험: `test_a_plan_of_the_pool_goes_before_the_next_file_of_a_backlog`(Dagster 의 dequeue
그대로).

**2026-12-04 덧붙임(W101g, 코디네이터 승인): 정적 파라미터는 적용이 재부팅으로 마저 건다.** #1872 의 적용(19:04-19:12Z)에서 인스턴스는
db.t4g.small 이 되었다. 그러나 파라미터 그룹 `perfectory-platform` 은 `pending-reboot` 로 남았고, `max_connections` 150 은 걸리지 않았다.
등급 변경의 재시작이 그룹을 받기 전에 일어났기 때문이다. 위 §5 의 "등급 변경이 재시작하니 그때 걸린다"는 틀렸다. `terraform_data.database_reboot`
(dagster.tf)는 그룹의 값이 바뀌면 적용 안에서 `reboot-database.sh` 를 돌린다. 이 스크립트는 인스턴스가 available 이 되기를 기다린다. 그다음
RDS 가 그룹을 받는 동안(`applying`)을 기다리고, `pending-reboot` 일 때만 재부팅한 뒤 다시 available 을 기다린다. 이 자원이 처음 생기는 적용이
남은 150 을 건다. 재시작이 끊은 수집기 run 은 한 번 다시 돈다(collect.collector_run_retries). 적용 역할은 이미 `rds:*` 를 가진다.
시험: `test_aws_database_reboot.py`(스택의 연결, 가짜 `aws` 로 재부팅 여부와 `applying` 기다림).

**2026-12-05 덧붙임(W101h, 코디네이터 결정): 풀을 나누는 키는 로그인뿐이다. 2026-12-04 의 키 풀·우선순위·양보를 대신한다.** 그 덧붙임은
data.go.kr 의 초당 한도가 키에 걸린다고 봤다. 측정으로는 API 마다다(root ADR-0629 덧붙임 g). 그래서 run 은 API 마다 제 속도로 묻는다.
RTMS 와 Onbid 는 같은 키여도 묻는 API 가 겹치지 않으므로, 함께 돌아도 어느 속도도 남의 요청을 놓치지 않는다. 그래서 data.go.kr 키는
풀을 나누지 않는다. 두 레인은 저마다 제 이름의 풀에서 돈다. 풀을 나누는 것은 로그인 키뿐이다. 원천이 한 계정에 세션 하나를 주기
때문이다(VWorld 로그인 레인 셋). 로그인인지는 목록이 아니라 계약에서 읽는다. 키의 칸이 계정 이름과 비밀번호를 담으면 로그인이다
(`collect.source_secret_fields`, `collect_lane.is_login`). 함께 기다릴 일이 없으니 Onbid 의 `priority` 도 지운다. 429 를 기다리는 run
이 키를 쥐지 않으니 양보(`yield_watch`, `queued_lanes`, `<레인>_requeue` 센서, `perfectory-platform/yielded`)도 지운다. 파일 run 의
`dagster/priority -1`(W123n)은 로그인 풀의 계획이 파일 밀린 것 앞에 서게 하므로 그대로다. 시험:
`test_a_login_holds_every_lane_that_signs_in_with_it_and_a_service_key_holds_none`(Dagster 의 dequeue 그대로).
