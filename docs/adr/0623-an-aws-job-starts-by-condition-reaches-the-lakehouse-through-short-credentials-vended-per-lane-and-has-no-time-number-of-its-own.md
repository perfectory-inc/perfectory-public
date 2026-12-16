# ADR 0623: AWS 의 일은 때가 되고 진행 중인 run 이 없을 때 시작하고, 레이크하우스에는 레인마다 짧게 발급한 자격으로만 닿으며, 제 시간 수를 지니지 않는다

- Status: Accepted (사장 결정 2026-11-26, 브레인스토밍 `concepts_brief.aws-jobs-and-credentials.md` §8 의 끝 상태)
- Date: 2026-11-26
- 다루는 것: AWS 에서 도는 모든 일(수집기, Silver, Gold)의 시작 조건, 레이크하우스 자격, 멈춤 규칙, 건강 신호.
- 고치는 곳: [ADR-0616](./0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md) §1·§2-3·§2-8·§2-9·§4·§8·§10 의
  해당 문장(그 자리에는 이 ADR 을 가리키는 한 줄만 남는다).
- 그대로: [ADR-0476](./0476-production-shape-ledgers-are-published-by-the-host-and-ci-reads-them-with-no-copy.md) 은 호스트 레인이 물러날 때까지
  호스트의 방식이다(run 마다 20 분 임시 열쇠). 이 ADR 은 AWS 레인만 다룬다.

## Context

A2 의 첫 수집기 초안(#1758)은 손으로 정한 수 하나(40 분)에 세 가지 일을 시켰다. 그 수는 run 을 끊었고, 열쇠의 수명을 정했고,
드러나지 않게 두 run 의 겹침도 막았다(40 < 60 분 간격). 사장은 2026-11-26 에 둘을 고쳤다. 첫째, 자격은 고정 시간이 아니라 일이 사는 동안이다.
둘째, 고정 시계(`35 * * * *`)는 손으로 정한 예약이다.

확인한 사실:
- R2 임시 자격 증명(`POST /accounts/{id}/r2/temp-access-credentials`).
  - `ttlSeconds` 는 0 ~ 604,800 이고 기본값이 없다.
  - 권한은 object 또는 admin 이고, 접두사나 객체로 좁힐 수 있다. 부모 토큰을 넘지 못한다.
  - 한 자격을 일찍 철회하는 길은 문서에 없다. 부모 토큰을 철회하면 이미 발급된 것이 죽는지도 확인되지 않았다.
  - 그래서 접근의 끝으로 보장되는 것은 만료뿐이다.
- R2 Data Catalog 는 API 토큰만 받고, 버킷 단위 저장소 읽기를 요구한다. 그 토큰을 쥔 일은 버킷 전체를 읽는다(법원경매 Bronze 의 사람 이름도).
- 발행기의 R2 클라이언트는 지금 고정 자격을 만든다. AWS SDK for Rust 는 만료를 함께 받은 자격을 만료 전에 스스로 다시 얻는다
  (`credential_process`, `aws-config`).
- ILIS 수집기의 원천 계약에는 진척과 실패에 따른 멈춤 규칙이 이미 있다(`stall_minutes`, `stop_after_consecutive_failures`, `retry_after_hours`).
  원천은 정해진 날 없이 올리고, 작업의 약속은 하루다(`landed_within_hours` 24).
- 다른 플랫폼의 같은 문제(기억이고, 그 문서와 대조하지 않았다): 한 일의 수명만큼 사는 열쇠는 어디에도 없다.
  AWS STS·ECS 역할, GCP, Unity Catalog, Lake Formation 은 모두 짧은 열쇠를 살아 있는 동안 다시 받는다.

## Decision

### 1. 시작 조건

1. 수집기는 `AutomationCondition.cron_tick_passed(<신선도 박자>).since_last_handled() & ~AutomationCondition.in_progress()` 로 시작한다.
   - 틱은 처리될 때까지 남는다(`since_last_handled`). 그래서 run 이 도는 동안 지난 틱은 버려지지 않고, 그 run 이 끝난 뒤에 처리된다.
   - 박자는 그 원천의 신선도 약속에서 나온다. 모든 수집기는 하루 한 번 새로 받는다(사장 결정 2026-11-26). 온비드는 코디네이터의 확인 뒤에 정한다.
   - 하루 박자의 시각은 원천 계약이 그 까닭과 함께 적는 값이다(ILIS 는 `full_walk_hour_utc`).
2. Silver·Gold 는 `eager()` 다(ADR-0616 §4 그대로).
3. AWS 에는 평범한 `ScheduleDefinition` 이 없다. 겹침은 `~in_progress()` 가 막는다. 시계를 지우는 변경이 그 막음을 함께 들인다.
4. 앞 run 이 끝나면 곧바로 다시 도는 고리는 쓰지 않는다. 원천에 가장 무례하고, 하루 약속에 얻는 것이 없다.
   원천이 싼 변경 신호를 주면 그것으로 시작한다(ILIS 는 없다).

### 2. 레이크하우스 자격

1. **길은 하나다: 발급 창구.** Lake Formation·Unity Catalog 처럼 범위를 정한 자격을 나눠 주는 표준 방식이다.
   - 창구는 함수 `perfectory-platform-r2-vend` 이고, Cloudflare 토큰 둘(민팅, 카탈로그 읽기)은 그 함수만 읽는다.
   - 어떤 일도 토큰을 쥐지 않고, 카탈로그에 묻지 않는다.
2. **레인은 부르는 쪽에 묶인다.** 레인마다 태스크 역할 하나와 창구의 alias 하나가 있다. 그 역할은 제 alias 만 부를 수 있다.
   창구는 레인을 요청 본문이 아니라 alias 에서 안다.
3. **범위가 비면 거부한다.** 빈 접두사 목록은 버킷 전체이기 때문이다. 쓰기 접두사가 없는 레인도 거부한다.
4. **두 부름.**
   - 핀: 레인이 읽는 표마다 현재 스냅숏(`metadata_location`, manifest list, snapshot id, 시각)과 읽기 범위다. run 마다 한 번이다.
   - 자격: 쓰기 임시 자격(레인의 쓰기 접두사)과 읽기 임시 자격(그 표들의 위치만), 그리고 `Expiration`.
     유효 시간은 플랫폼 상수 하나이고, `aws-platform.contract.json` 에 한 번 적는다.
   - 자격을 다시 받아도 핀은 움직이지 않는다.
5. **갱신.**
   - 발행기는 `credential_process` 프로필로 자격을 읽고, SDK 가 만료 전에 스스로 다시 받는다.
   - 1단계는 멈춰도 되고 읽는 대로 커밋하는 수집기(ILIS)이고, 갱신 없이 간다. 유효 시간에 닿은 run 은 마지막 요청 하나만 잃고, 다음 틱이 잇는다.
   - 2단계는 Silver·Gold·DuckDB 같은 멈추면 안 되는 일보다 먼저 온다. 거기서 갱신을 들인다. 갱신을 넘는 multipart 올리기를 실제 R2 에서 시험한다
     (올리기 시작 → 열쇠 만료 → 다시 받기 → 다음 조각 → 마침).
   - 두 단계 사이에는 고정 열쇠도 받는다. ai-server 가 겹쳐 도는 동안 그 길을 쓴다.
6. **접근이 끝나는 때는 태스크가 끝나고 한 유효 시간 안이다.** 철회는 약속하지 않는다(R2 가 문서로 두지 않았다).
   비상시에는 부모 토큰을 돌린다(런북). 그것이 이미 발급된 자격을 죽이는지는 확인되지 않았다고 런북에 적는다.
7. **창구의 기록.** 레인, Dagster 의 run id, 만료를 남긴다. 값은 남기지 않는다.
8. **DuckDB 단계(A4·A5)도 같은 핀으로 읽는다.**
   - 표마다 `metadata_location` 을 `iceberg_scan` 으로 읽고, 읽기 자격을 S3 비밀로 쓴다.
   - 카탈로그를 `ATTACH` 하지 않는다.
   - 발행기의 손으로 쓴 읽기는 같은 핀의 manifest list 를 쓴다(카탈로그 제공자 `vended`).
9. **노출의 천장.** 오케스트레이터는 모든 레인의 역할을 넘겨야 한다. 그래서 그것이 뚫리면 레인 범위의 합에 닿는다. 토큰에도 버킷 전체에도 닿지 않는다.
10. **아직 정하지 않은 것.** Silver·Gold 가 Iceberg 에 커밋하는 길이다. 카탈로그 쓰기 토큰도 버킷 전체다.
    창구가 레인의 표에 커밋을 대신하거나, 카탈로그가 범위 자격을 스스로 줄 때까지 기다린다. AWS 의 첫 Silver·Gold 커밋 전에 정한다.
11. 민팅 코드는 한 벌이다(창구의 모듈). 호스트의 shape-ledger 스크립트도 그것을 가져다 쓴다.

### 3. 멈춤

1. run 안의 속도와 멈춤은 원천이 정한다. 원천의 신호(429, Retry-After)와 원천 계약의 원천마다 규칙(`stall_minutes`,
   `stop_after_consecutive_failures`, `retry_after_hours`)이다. 4xx 규칙도 원천마다다: ILIS 는 내린 공고에 늘 400 으로 답한다.
2. run 의 상한은 플랫폼 하나다: 신선도 약속(하루, 86,400 초). 그보다 긴 run 은 이미 약속을 어겼다.
3. AWS 레인은 제 시간 수(`time_limit_minutes`, 작업마다의 `max_runtime`)를 지니지 않는다.

### 4. 건강

1. AWS 코드 위치는 호스트 레인이 쓰는 신선도 검사(`source_read_checks`)를 싣는다.
2. 조용한 run(`unchanged`·`waiting`·`skipped`)은 통과하는 검사를 낸다. 하루 박자에서는 그것이 "돌았고 새것이 없다"의 유일한 신호다.
   토큰이 아직 없는 창구(inert)는 실패하는 검사로 보인다.
3. 하루 박자에서 한 번 실패하면 하루 약속을 놓친다. 받아들인다. 신선도 검사가 알리고 다음 틱이 다시 한다.

### 5. 레인의 정의

레인은 범위만 적는다: 쓰기 접두사와 읽는 표. 시간 수는 적지 않는다.
유효 시간과 run 상한은 플랫폼의 값이고, 박자는 신선도 약속, 시각은 원천 계약의 값이다.

## Consequences

- #1758 의 시계(`35 * * * *`), 40 분, `ttl_margin_seconds`, 작업 목록에서 TTL 을 끌어내는 일, `dagster/max_runtime` 태그를 지운다.
  갱신이 들어오면 발행기에 주던 열쇠 환경 변수 여섯과 창구의 일회성 답도 지운다.
- ILIS 는 AWS 에서 하루 한 번이다. ai-server 의 같은 작업은 넘기는 PR 까지 시간마다 그대로다(ADR-0616 §7 의 사흘 겹침).
- 레인마다 역할 하나와 alias 하나가 늘어난다(비용 없음). 창구는 Lambda 의 무료 등급 안이다.
- 순서: 이 ADR → 창구와 기반(범위 거부, 레인 역할·alias, 두 부름, 만료, 기록, 민팅 한 벌) → ILIS 레인 → 2단계(갱신, multipart 시험).
- 열린 것: Silver·Gold 의 커밋 길(§2-10), 부모 토큰 철회의 효과, Cloudflare 민팅의 속도 한도, 갱신을 넘는 multipart.

## 기각한 대안

| 대안 | 왜 |
|---|---|
| 유효 시간 = 작업의 시간 한도 | 손의 수 하나가 세 뜻을 다시 진다. 긴 run 은 도중에 실패한다 |
| 긴 유효 시간 하나 | 새면 며칠 동안 산다 |
| 끝날 때 철회 | R2 에 없다. 죽은 태스크(Spot, 메모리 초과)에서는 돌지도 않는다 |
| 끝나면 곧바로 다시 | 원천에 가장 무례하다 |
| 시간마다 | 하루 약속에 24 배를 묻는다 |
| 크기 등급마다 실측한 시간 상한 | 아직 잰 run 이 없다(`measured_run_seconds` 가 비었다). 진척 감시와 약속에서 나온 상한으로 충분하다. 비용 근거가 생기면 그때 |

---

2026-11-27 개정 메모(결정의 빈칸을 채운다, §1-1 "온비드는 코디네이터의 확인 뒤에 정한다"): 온비드도 하루 한 번이다(사장 결정
2026-11-27). 사장이 2026-11-26 에 먼저 확인하라고 한 것을 Silver 에서 쟀다: 11-10~11-26 에 처음 보인 회차 가운데 끝난 2,227 개 중
12 개(0.54 %)가 24 시간, 9 개가 12 시간 안에 목록을 떠났다(중앙 167.7 시간). 회차는 입찰이 끝나면 목록을 떠나고, 목록이 보여 주지 않은
회차는 입찰 결과를 묻지 않으므로 하루 박자는 그것을 영영 잃는다. 사장은 그 손실을 받아들였다. 박자와 그 까닭은 원천 계약의 `beat` 가
적는다(시각은 호출 예산이 세는 KST 하루가 시작한 직후, 00:10 KST).

2026-11-27 (W109c): §2-8 의 `metadata_location` 위 `iceberg_scan` 은 카탈로그 읽기가 대신하고, §2-10 에 열려 있던 Silver·Gold 커밋 길은 Lakekeeper 다: 루트 [ADR-0624](./0624-the-lakehouse-catalog-is-self-hosted-open-source-lakekeeper-and-it-holds-only-table-pointers-commits-credentials-grants-and-protection.md) §2·결정 10-2.

2026-11-27 (W101c): §5 의 갱신이 모든 레인에 들어왔다. 계기: 온비드의 첫 AWS run(15:11Z)은 하루 한 run 이라 2 시간 12 분을 돌았고, 끝에야 쓴
첫 R2 객체에서 `SignatureDoesNotMatch` 로 멈췄다(열쇠 1 시간). 한 건도 남기지 않았고 상태 객체도 쓰지 못했다(마지막 상태 저장도 같은 열쇠였다).
1단계의 조건("읽는 대로 커밋하는 수집기")을 온비드에 대 보지 않고 옮긴 것이 빈칸이었다. 이제 발행기의 R2 클라이언트는
`FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_CREDENTIAL_PROCESS` 가 있으면 SDK 의 `credential_process`(`aws-config` 의 `CredentialProcessProvider`)로
자격을 받고, SDK 가 만료 전에 그 명령을 다시 부른다. 레인이 주는 명령은 `collect_lane.py credential-process <작업> <run>` 이고, 레인 역할로
제 alias 의 창구에 다시 묻는다. 유효 시간은 플랫폼 값 하나(`collect.credential_ttl_seconds`) 그대로이고 레인마다 같다. 레인의 상태 저장도
run 뒤에 새로 받은 열쇠로 한다. 시험: 유효 시간이 run 보다 짧으면 두 번째 쓰기 전에 다시 묻고, 길면 한 번만 묻는다
(`r2/credential_tests.rs`); 모든 레인의 환경이 그 명령을 싣는다(`test_aws_collect_lane.py`). 남은 것: 발행기에 주던 열쇠 환경 변수 지우기(위
"지운다", 다음 PR: 요구 목록이 `describe-requirements` 를 바꾼다), 갱신을 넘는 multipart 를 실제 R2 에서 시험하기.

2026-11-28 ([ADR-0626](./0626-every-kind-of-data-name-has-one-home-every-other-spelling-is-generated-and-a-name-outside-the-rules-is-refused.md) §1, §9): 레인마다의 쓰기 접두는 손으로 적지 않고 `naming.areas` 와 원천 등록부에서 생성한다.

2026-11-29 (W109f): §1 의 두 조건은 한 조건이 되었다(`orchestration/dagster/aws/definitions.py` `start_condition`). Dagster 1.13.27 의
`since_last_handled()` 는 자산의 첫 평가(`initial_evaluation`)도 처리된 것으로 세어, `eager()` 도 박자 조건도 새 자산을 스스로 띄우지
않았다(W109e: 첫 적재와 첫 수집을 사람이 띄웠다). 모든 레인은 이제 `eager()` 에서 빠진 입력 기다림을 뺀 것이고, "처리됨"은 요청과 물질화뿐이다
(Dagster 문서 customizing on_missing 의 `replace("handled", newly_requested() | newly_updated())`). 수집기는 그 조건의 입력 갱신 자리에
제 박자의 틱(`cron_tick_passed`)을 둔다. 그래서 새 자산이나 빠진 자산은 첫 평가에서 한 번 서고, 그 뒤로는 수집기는 박자마다, 적재는 입력이
바뀔 때마다 한 번 선다. 틱이 처리될 때까지 남는 것과 `~in_progress()` 는 그대로다. 이 조건을 처음 싣는 배포에서, 한 번도 물질화하지 않은
수집기 자산(새 것을 쓴 적이 없는 레인)은 한 번 선다. 시험: `test_dagster_aws_collectors.py` `TheConditionStartsIt`.

**2026-12-02 덧붙임(W119d, §1-2): 적재는 입력의 데이터 버전이 바뀔 때 선다.** 명령이 돈 레인 run 은 이제 모두 구체화한다(ADR-0616 §6 의
같은 날 덧붙임: Dagster Pipes 가 스텝의 출력을 모두 요구한다, 업스트림 이슈 dagster-io/dagster#22117·#26244). 그러면 `eager()` 의 입력
갱신(`any_deps_updated`, 곧 `newly_updated()`)은 새것이 없는 수집 run 에도 적재를 세운다. 적재의 조건은 그 자리에
`any_deps_match(data_version_changed())` 를 둔다(`aws/definitions.py` 의 `INPUTS_CHANGED`, 라벨 `inputs_changed`). 나머지(빠진 입력을
기다리지 않음, "처리됨"은 요청과 물질화, `~in_progress()`)는 2026-11-27 개정 그대로다. `data_version_changed()` 는 첫 평가에서 비어 있으므로,
이 조건을 싣는 배포 뒤에 입력이 처음 바뀔 때가 첫 시작이다. 시험: `test_dagster_aws_collectors.py` 의 `TheConditionStartsIt`·`WhatARunReports`·
`TheContractHoldsTheLoad`.

2026-12-02 (W101c, 코디네이터 결정): **호스트 유닛 없는 AWS 전용 작업(`aws_jobs`).** 이전이 끝나면 모든 작업이 AWS 전용이다. 그래서
작업 목록은 호스트 유닛이 없는 작업을 받는다. 정의의 `aws_jobs` 절이 그 표시다. 생성기는 그것을 `jobs.v1.json` 의 `aws_jobs` 에 호스트
작업 옆으로 쓴다. 호스트의 독자들(job_specs, 배포의 jq, foundation-jobs)은 `jobs` 만 읽으므로 그런 작업을 보지 않는다. 유닛도
드롭인도 호스트 상한도 만들어지지 않는다.

- 그런 작업은 id·묶음·설명·그래프 변과 선택으로 `commits`(`nothing` 뿐)·`expected_outcome` 만 적는다.
- 생성기(`aws_jobs_checked`)가 거부하는 것: 호스트 필드, 그 작업 이름의 유닛 파일, 그래프에 없는 변, 호스트 목록과 겹치는 id,
  같은 id 의 `handover: none` 레인과의 짝이 없는 것(양쪽 다).
- 그래프에서 만드는 산출물(Lakekeeper 선언, 작업의 표 목록, 작업 없는 데이터셋 검사)과 collect_lane 은 두 목록을 다 읽는다. 레인의
  설명과 kind 는 모두 그 작업의 것이다. 호스트 작업이 AWS 전용 작업이 쓰는 표에서 시작되면 그 작업은 쓰는 이가 있는 것으로 센다
  (호스트에서는 대체 일정으로만 선다). job_specs.on_aws 는 AWS 전용 작업을 옮겨 간 것으로 센다.
- `commits: nothing` 인 작업은 제 변의 시작을 읽고 끝은 쓰지 않는다(입력은 시작들, 출력 없음, 표 목록은 시작들, 권한은 select).
- 같은 PR 에서 호스트 사본이 영영 꺼진 레인의 작업 열 개를 옮겼다: 온비드 수집, 고용·산재와 국민연금 사업장 파일, 주소 전자지도,
  산업용지 공고 수집 셋(팩토리온·ILIS·KICOX)과 그 적재, 산단 고시 수집과 그 적재. 그 레인들은 `handover: none` 이 된다. 그 유닛·
  드롭인·호스트 상한·상태 디렉터리·런타임 비밀 항목, 그 유닛만 돌리던 호스트 스크립트와 그 시험을 지웠다. 되돌리기는 꺼진 유닛이
  아니라 되돌리는 커밋이다. RTMS 레인(호스트 사본이 처음부터 없음)도 `aws_jobs` 의 작업이다. 국토부 실거래 수집(제공자가 AWS
  주소를 끊는다)과 LH 공고 수집(레인 없음)은 호스트에 남는다.

2026-12-02 (W101c, 사장·코디네이터 "바로 하라"): **호스트 사본이 없는 레인은 그 호스트 작업이 꺼진 채 한 릴리스 동안 목록에 남을 수 있다.** 릴리스 활성화는 돌던 릴리스가 켜 둔 작업을 빼는 후보를 거부하므로, 호스트 작업은 두 릴리스로 떠난다: 먼저 끄고(`enabled: false`), 그것이 산 뒤 `aws_jobs` 로 옮긴다. `handover: none` 레인과 AWS 전용 작업의 짝 검사(`scripts/catalog/declared_definitions.py` aws_jobs_checked)는 그 사이의 릴리스에서 꺼진 호스트 작업도 받는다. 켜진 호스트 작업은 여전히 거부한다(돌던 사본이 있는 레인은 호스트 사본이 없는 레인이 아니다). 처음 그렇게 간 것은 data.go.kr 파일 수집 둘(`data_go_kr_file_data_collect`, `registered_factory_collect`)이다. 키 없는 파일 받기라 할당량이 없고 지난 판 훑기도 없으며 같은 바이트는 같은 내용 주소의 객체가 되므로 빈 상태에서 시작해도 안전하다. 그래서 호스트 사본의 첫 상태를 기다리지 않고 레인을 `none` 으로 두고 호스트 작업을 끈다. 그 호스트 Silver 적재(파일 데이터 14표, 등록공장)는 계획을 호스트 원장에서 읽으므로 뿌리 전환 PR-B 가 옮길 때까지 멈춘다(일부러).
그것이 산 뒤(같은 날) 두 작업은 `aws_jobs` 로 옮겨 가고 그 수집 유닛 둘과 드롭인·런타임 비밀 항목을 지웠다. 두 작업이 함께 쓰는 순환 스크립트(`data-go-kr-file-data-cycle.sh`, `registered-factory-cycle.sh`)의 `collect` 갈래는 뿌리 전환 PR-B 가 적재와 함께 스크립트를 지울 때까지 남는다(W121 결정).

**2026-12-03 덧붙임(W101e, 코디네이터 결정, S 의 선행): 필지고유번호 변동연혁 수집기(`parcel_number_change_history`)를 AWS 레인으로.**
S 가 `silver.parcel_number_change_history` 를 Lakekeeper 로 옮기므로, 같은 변을 먹이는 호스트 수집기도 S 안이나 그 앞에 AWS 레인이 된다.
레인은 같은 id 의 `handover: handoff` 이다. 호스트 작업이 꺼진 동안만 돈다(S 의 전환이 끈다). `collect-vworld-parcel-number-change` 는
30527 만 남긴 카탈로그로 목록을 받고, 계약의 두 이름 꼴(시도 zip, 표 정의서)에 맞지 않는 파일이 있으면 거부한다. 그다음 나열된 모든
파일을 내용 주소 키로 Bronze 에 담는다. 원장이 가진 판(파일 번호와 제공자 갱신일, ADR-0168)은 건너뛰므로 제 상태 파일이 없다
(`state: ledger`). 행은 읽지 않고 handoff 도 쓰지 않는다: AWS 적재(`parcel_number_change_history_silver`)가 Bronze 객체를 읽고 모양을
검사한다. V-World 로그인은 판 레인의 칸(`perfectory-platform/source/vworld-dataset-login`)을 함께 쓴다.

**2026-12-03 덧붙임(W101e, 코디네이터 결정): 제공자 파일이 여럿인 레인은 파일을 Dagster 파티션으로 두고, JobBus 를 대신한다.**
건축HUB 표제부 레인(`building_register_titles_collect`)은 계약의 `files` 를 가진다. 박자의 run 은 계획만 세운다(`collect-building-hub-bulk`,
제공자 목록만 읽고 원장은 쓰지 않음). 스텝은 계획의 파일 가운데 아직 파티션이 아닌 것을 동적 파티션 `<job>_files` 에 더하고, 더한 것이
있을 때만 레인 자산의 데이터 버전을 바꾼다. 같은 run 에서 더한 파티션은 그 run 이 구체화할 수 없다(파티션은 run 을 요청할 때 범위로
정해진다, dagster 1.13.27 `automation_tick_evaluation_context._build_run_requests_with_backfill_policy`). 그래서 자산
`collect/<job>/files`(`BackfillPolicy.single_run`, `AutomationCondition.on_missing()`)가 새 파티션을 연속 범위마다 run 하나로 받는다.
그 run 은 `files.command`(`collect-building-hub-files`)에 파일 목록(`FILE_IDS`)을 주고, 명령은 계획을 다시 세워 그 파일만 Bronze 에
담고(이미 있는 파일은 건너뜀) ZIP 구성원을 잰 뒤 파일마다 결과를 Pipes 요약으로 돌려준다. 스텝은 파일마다 Bronze 객체(키·크기·
체크섬)를 그 파티션의 메타데이터로 적는다. 한 run 의 파티션은 데이터 버전이 하나뿐이므로(dagster 1.13.27
`execute_step._get_output_asset_events`), 버전은 그 run 파일들의 체크섬 요약값이다. 같은 파일이면 아래가 서지 않는다. 실패한 파일이
있으면 성공한 파일을 먼저 적고 run 을 실패시킨다. 그러면 실패한 파일만 실패로 남고, Dagster 의 run 재시도(`files.run_retries` 1,
`retry_on_asset_or_op_failure`)가 범위를 다시 돌린다. 두 번 실패한 파일은 실패로 남고 alerts.py 가 알린다. 사람은 레인의 files job 으로
그 파티션을 다시 돌린다. 레인 자산을 읽는 적재는 레인의 파일 자산에 기댄다(파일이 거기서 땅에 닿는다). JobBus 의 임대·시도 횟수·
dead-letter 는 이것으로 대신하고, JobBus 의 확인 트랜잭션만 쓰던 `collection.raw_written` 사건은 소비자가 없으므로 함께 은퇴한다
(Kafka 꺼짐, 공짱 webhook 미배포; root ADR-0636 이 사건 형식을 은퇴로 기록한다). JobBus 코드 삭제는 W123f 의 몫이다.

**2026-12-04 덧붙임(W123n, 코디네이터 결정): 파일 run 은 제 파일의 목록 엔드포인트만 목록화한다.** 위 덧붙임의 파일 run 은 파일마다 run
하나이고(Dagster 1.13.27 자동화 센서는 백필을 내지 않으면 파티션마다 run 을 만든다), 그 run 은 계획과 같은 수집 계획 전체를 다시
목록화했다. V-World 정리 레인의 RAON 파일 run 하나(약 270 s)에서 약 108 s 가 V-World 전 엔드포인트(약 1.5 만 파일) 목록이었다
(2026-12-03 측정). 579 파일이면 전체 목록 579 번이다. 목록용 `ds_id` 와 내려받기용 `download_ds_id` 가 달라 파티션 키만으로는 좁힐 수
없다. 이제 계획 명령이 준 파일마다 목록 엔드포인트를 보고하고(`endpoints`), 계획 스텝이 제가 더한 파티션의 것을 구체화 메타데이터
`file endpoints` 에 남긴다. 파일 run 은 그 파티션들을 더한 계획의 기록을 새것부터 찾아 그 엔드포인트만 명령에 넘기고
(`..._FILE_ENDPOINTS`), 명령은 수집 계획에서 그 엔드포인트의 작업만 목록화한다. 기록이 없는 파티션(손으로 다시 돌린 옛 것)이나
카탈로그에서 사라진 엔드포인트는 전체를 목록화한다. 적응 폭은 짓지 않는다: 백로그 뒤 날마다 RAON 파일은 몇 개라 폭 1 로 족하다
(코디네이터, 날마다 양이 늘면 다시 본다).

**2026-12-04 덧붙임(W123o, 코디네이터 결정): 계획이 작업에 많은 파일을 주는 레인은 그만큼을 한 run 으로 돈다.** 파일 하나의 run
(7cae805b, 555 MB, 195 s)에서 전송은 28 s 였고, run 의 Fargate 시작 46 s·단계 11 s·x86 작업 시작 57 s·목록 18 s·작업 정지와 Pipes
읽기 26 s 가 약 86% 였다(실측). 계약 `files.task.files_per_run` 이 카탈로그의 `selection_archive_max_files_per_run`(계획이 작업에 주는
수, 지금 13)을 가리키고, 그 레인의 files 센서는 백필을 내며(`emit_backfills`) files 자산은 `BackfillPolicy.multi_run` 으로 그 수씩
run 을 나눈다. dagster 1.13.27 에서 백필 없는 센서는 파티션마다 run 을 만들고 정책을 읽지 않으며(`automation_tick_evaluation_context`),
백필의 run 은 센서의 run 태그(역할·우선순위·재시도)를 그대로 갖는다(`asset_backfill._submit_runs_and_update_backfill_in_chunks`).
그래서 매일 계획의 파일은 한 run, 밀린 묶음은 그 수씩 풀의 폭만큼 함께 돈다(계산: 13개 run 약 560 s, 폭 4 에서 시간당 약 330개,
전에는 약 55개). 밀린 폭의 복원(W123n)은 그 레인의 files 를 노리는 끝나지 않은 백필이 있으면 기다린다. 다른 레인은 그대로다.

**2026-12-04 덧붙임 고침(W123o):** 위 덧붙임의 "끝나지 않은 백필이 있으면 기다린다"를 지운다. 백필은 제 마지막 run 이 끝날 때 아직
REQUESTED 라, 기다리면 아무도 폭을 되돌리지 않는다(백필 spgrlvvq: 11:26Z 에 끝나고도 `key/VWORLD_LOGIN` 이 4 로 남아 11:29Z 에 손으로
지웠다). 백필의 run 은 첫 반복들에 모두 만들어지므로(files 의 상류인 계획이 이미 구체화됨, run 18개가 1분 안에) 레인의 마지막 run 이
되돌리는 W123n 규칙 그대로 맞다. 같은 백필의 실측: 96개 중 83개가 1시간 43분에(Fargate Spot 회수로 run 4개가 끊김, W128), 13개짜리
작업 하나가 9.23 GB 를 1,342 s 에(작업당 약 6.9 MB/s) 받았다. 시작·정지는 줄었고 이제 V-World 의 스트림당 속도가 병목이다.

## 2026-12-08 덧붙임: 시간 한도에서 멈춘 run 의 남은 일은 Dagster 상태다 (W121g, 코디네이터 결정)

HUB 가족 레인은 구성원을 이름순으로 돌다 시간 한도에 닿으면 멈추고 "다음 run 이 거기서 이어 간다" 였는데, 다음 run 은 입력이
바뀔 때만 와서 12-05 의 가족 run 뒤 표 8 개가 Lakekeeper 에서 비어 있었다. 우리 이어 가기 규칙을 만들지 않고 Dagster 상태로 둔다.

- 적재 레인의 표는 저마다 자산이고(`can_subset`), run 은 Dagster 가 고른 표만 받는다(`<env_prefix>_SELECTED_TABLES`).
- 명령이 끝낸 표를 outcome 요약의 `tables` 로 대면, 그 표만 materialize 되고 고른 다른 표는 검사 `within_time_limit` 이 실패로
  남는다. 기다리는 적재와 실패한 run 은 그 검사를 통과로 남긴다(잘린 것이 아니다: 대기 cron 과 run 재시도가 그들의 몫).
- 레인 조건은 그 검사가 새로 실패한 표만, 그 표의 run 이 돌지 않을 때 한 번 요청한다(`cut_off`). 레인의 첫 표(ready 검사를 가진
  표)에는 붙이지 않는다: 검사 연산자가 그 옆에 있으면 대기 cron 의 tick 이 요청하지 않았고(Dagster 1.13.27, 시험으로 확인), 가족은
  구성원을 이름순으로 돌아 첫 표를 먼저 끝낸다.
- 시간 한도에 닿을 수 있는 모든 적재 레인이 쓰는 한 부품이다(`definitions.py`: `WITHIN_TIME_LIMIT`, `cut_off`, `finished_keys`,
  `selected_tables_environment`, `in_selection`).

## 2026-12-09 덧붙임: 적재는 제가 읽는 표를 쓰는 적재 뒤에 시작한다 (W135, 코디네이터 결정)

적재 레인(`started_by: inputs`)의 생산자는 수집기뿐이었다(`collect_lane.producers` 가 적재를 뺐다). 그래서 다른 적재가 쓴 표를
읽는 적재는 그 표가 바뀌어도 시작하지 않고, 같은 수집기의 변화에 나란히 시작해 앞 적재가 커밋하기 전의 머리를 읽었다
(예: `gold_parcel_ownership_versions_build` 는 `vworld_parcel_edition` 만 따라가고 `silver_refresh_land_ownership` 을 기다리지 않았다).

- 적재의 생산자에 **그 레인이 입력으로 읽는 표를 쓰는 적재 레인**을 더한다. 표의 주인은 Lakekeeper 선언의 write 권한(표마다 쓰는 이
  하나)에서 유도하고, 손 목록은 없다. 시작 조건은 그대로다(입력의 data_version 이 바뀌면, `INPUTS_CHANGED`).
- 입력은 select 권한에서 **`pinned_reads`** 를 뺀 것이다. 앞 단계가 기록한 스냅숏(머리가 아님)으로만 읽는 표는 그 레인의 계약에
  표 → 이유로 적는다. 그 표의 변화는 입력이 아니다.
- 적재들이 서로를 입력으로 읽어 고리를 이루면 정의를 싣지 않는다. 오류가 그 레인들을 이름한다(`collect_lane.load_cycle`). Dagster 는
  op 의 고리를 레인 이름 없이 거부하므로 먼저 이름한다. 진짜 고리면 계약이 틀린 것이고, 한쪽이 고정 스냅숏을 읽는다고 적어야 한다.
- 시험: 실제 레인에 고리가 없고, Gold 판 빌드가 제 Silver 적재를 따른다(`test_aws_collect_lane.LoadsAfterLoads`).
- 영향: 적재 레인 다수가 생산자를 더 얻는다(예: `legal_dong_code_snapshot_silver`·`lineage_stewardship` 를 읽는 Silver 새로 고침들).
  그 표가 새 data_version 을 낼 때마다 그 독자들이 한 번씩 더 돈다. 글자 그대로의 '입력이 바뀌면 다시 계산'이다.


## 2026-12-09 덧붙임: 레인의 실패한 단계는 run 안에서 한 재시도 정책으로 다시 돈다 (W134, 코디네이터 승인)

2026-12-09 계보 도출(`lineage_derive`)이 일시 실패 뒤 멈췄다. 카탈로그 권한 백엔드가 14분 동안 503 을 냈고, 그다음에는
reconciler 가 아직 만들지 않은 표와 아직 반영되지 않은 권한이 도출을 거절했다. 적재의 run 재시도 3번(`dagster/max_retries`)은
기다림 없이 바로 떠서 4분 안에 다 쓰였다(15:44·15:45·15:46·15:47). 그 뒤 레인 조건은 입력이 다시 바뀔 때까지 run 을 요청하지 않았다.
Dagster 1.13.27 의 run 재시도에는 기다림 설정이 없다(`run_retries`: `enabled`, `max_retries`, `retry_on_asset_or_op_failure` 뿐).

- **재시도 정책은 하나다.** 계약 `collect.step_retry` 에 한 번 적는다(시도 4, 기다림 60초, `EXPONENTIAL`, `PLUS_MINUS`).
  레인 공장(`definitions.py` `step_retry_policy`)이 모든 레인 단계와 그 파일 단계에 같은 Dagster `RetryPolicy` 를 준다.
  - 기다림은 `(2^n - 1) × 60`초, 곧 약 1·3·7·15분이고 합해 약 26분이다. 지터가 그 둘레로 흩뜨린다.
  - 같은 run 안에서 다시 돈다. 그동안 그 ECS 작업은 켜져 있다. 일시 실패 한 번에 최대 약 26분이며, 코디네이터가 받아들였다.
  - 수집기의 재시도는 실패한 시도가 저장한 상태에서 다시 시작한다. 적재의 단계는 멱등이라 두 번 더하지 않는다.
- **다시 해도 같은 결과인 멈춤은 재시도하지 않는다.**
  - 규칙이 끝낸 run(결과 `stopped`: 제공자 차단·계정 거절, 계획한 API 가 모두 할당량 초기화까지 쉼)은 `Failure(allow_retries=False)` 를 올린다.
    Dagster 의 재시도 정책은 이것을 건너뛴다(1.13.27 `plan/utils.py`).
  - 막는 검사의 실패(한도를 넘긴 못 받은 파일)는 Dagster 가 재시도하지 않는다(`DagsterError` 는 재시도 정책을 지나친다).
- **run 재시도는 일꾼이 죽은 run 만 다룬다.** `dagster.yaml` `run_retries`(한 번, `retry_on_asset_or_op_failure: false`)이 Spot 회수나
  잃은 작업만 다시 띄운다. 레인의 재시도 태그(`dagster/max_retries`, `dagster/retry_on_asset_or_op_failure`)와 계약의
  `collector_run_retries`·`load_run_retries`·`files.run_retries` 는 없앤다.
- 시험(`test_dagster_aws_collectors`):
  - `test_a_cut_step_is_retried_in_its_run_and_a_stopped_one_is_not`: 잘린 단계는 run 안에서 다시 돌고, `stopped` 는 한 번만 돈다.
  - `test_a_file_lacking_past_the_bound_fails_the_run_after_the_plan_added_its_files`: 재시도 정책이 있어도 못 받은 파일 검사의 실패는 한 번만 돈다.
  - `test_only_a_run_whose_worker_died_is_started_again`: 단계 실패의 run 은 다시 뜨지 않고, 일꾼이 죽은 run 은 다시 뜬다.
  - `test_every_lane_step_carries_the_lanes_one_retry`: 모든 레인 단계가 계약의 정책 하나를 가진다.

## 2026-12-10 덧붙임: 산업단지 정본 적재는 제 Gold 빌드 뒤에, outbox 중계는 그 뒤에 (W130c)

- 레인 `industrial_complex_canonical_load` 는 `gold.industrial_complex_profile` 을 select 로만 읽고 AWS 원장(RDS `catalog.industrial_complex`)에 쓴다.
  12-09 덧붙임(W135)의 '적재 뒤의 적재'가 그 표를 쓰는 `gold_complex_catalog_versions_build` 를 생산자로 준다. 따로 만든 규칙은 없다.
- 그래프에서 outbox 로 `emits` 간선을 가진 노드를 쓰는 적재 뒤에는 outbox 중계가 돈다(`collect_lane.emits_events`, ADR-0636 §2).
  정본 적재는 행의 변경 사건을 행과 함께 쓰기 때문이다.
- 시험: `test_aws_collect_lane.TheCanonicalLoadFollowsItsGoldBuild`.

## 2026-12-10 덧붙임: 실패한 적재는 대기 cron 의 tick 마다 스스로 다시 요청된다 (W134, 코디네이터 msg_2ba53b03e1ba)

2026-12-09 15Z 부터 카탈로그가 503 을 내는 동안(OpenFGA, #2183 이 고침) HUB 가족과 RT 의 run 이 모두 실패했다. 단계 재시도(약 26분)보다
길었다. #2183 뒤에도 그 레인들의 조건은 입력이 다시 바뀔 때까지 요청하지 않았고, W121g 가 손으로 다시 실행했다(3971e8c8, a6ebb454).
12-04 에 HUB 레인 20개가 죽었을 때도 같았다.

- 적재(`started_by: inputs`)의 표마다 시작 조건에 `failed_again` 을 더한다. 표의 최근 run 이 실패했고(`execution_failed()`), 규칙이
  끝낸 run 이 아니면(검사 `not_stopped` 가 실패하지 않음) 대기 cron(`collect.waiting_load_cron`, 15분)의 tick 마다 한 번 요청한다.
  run 하나가 성공하면 멈춘다. Dagster 의 부품만 쓴다. 따로 만든 센서나 원장은 없다.
  - `execution_failed()` 는 그 표를 계획한 최근 run 이 실패했고 그 run 이 표를 materialize 하지 않았을 때 참이다. run 이 요청되면 거짓이 된다
    (1.13.27 `asset_graph_view._compute_execution_failed_unpartitioned`). 그래서 tick 마다 한 번 요청하고, 도는 동안에는 요청하지 않는다.
  - 기다림의 늘어남은 run 안의 단계 재시도(약 1·3·7·15분)가 맡는다. Dagster 의 선언형 자동화에는 늘어나는 간격이 없어, run 사이는 대기 cron 의
    15분이다. 입력이 기다리는 적재와 같은 cron 을 쓴다. 둘 다 '카탈로그가 아직 안 된다'이다.
- 규칙이 끝낸 run(`Failure(allow_retries=False)`)은 표마다 검사 `not_stopped` 를 실패로 남긴다. 그 표는 다시 요청되지 않는다.
  입력이나 코드가 바뀌면 평소대로 시작한다. 막는 검사의 실패(계약 규칙)는 그 run 이 표를 materialize 한 뒤라 `execution_failed()` 가 거짓이다.
- 경보: 다시 요청되는 실패는 사건이 아니다. 레인마다 사건 하나와 회복 한 줄만 보낸다(ADR-0616 2026-12-10 덧붙임, `alerts.alarm_on_lane_incidents`).
  `not_stopped` 는 run 상태 검사라 검사 경보로 보내지 않는다.
- 위 2026-12-08 덧붙임의 '검사 연산자가 옆에 있으면 대기 tick 이 요청하지 않았다'는 프로세스 안 그래프에서만 생긴다.
  Dagster 의 `ChecksAutomationCondition._get_check_keys` 가 노드의 검사 집합을 `&=` 로 제자리에서 줄이는데(1.13.27, upstream main 도 같음),
  프로세스 안 `AssetGraph` 는 노드 자신의 집합을 준다. 데몬은 작업공간 그래프로 평가하고 그 노드는 부를 때마다 새 집합을 만든다
  (`RemoteWorkspaceAssetNode.check_keys`). 시험은 데몬처럼 평가한다(`TheConditionStartsIt.setUp`).
- 시험:
  - `test_dagster_aws_collectors.test_a_load_whose_run_failed_is_asked_again_at_each_waiting_tick_and_one_a_rule_stopped_is_not`
  - `test_dagster_aws_collectors.test_a_failed_load_records_whether_a_rule_stopped_it`
  - `test_dagster_aws_alerts.test_a_lane_that_fails_again_is_sent_once_until_a_run_of_it_succeeds`

## 2026-12-10 덧붙임: 다시 요청은 예산까지, 그다음은 바뀔 때까지 (W134, 코디네이터 msg_6c019fb12c74)

위 덧붙임 배포 뒤 레인 7개가 tick 마다 다시 요청되었다. 원인은 결정적이었다. `industrial_complex_edge_export` 는 R2 HEAD 403,
`by_pnu_parcel_*_bake` 6개는 거부된 인자였다. run 마다 단계 재시도(5번, 약 50분)가 태스크를 잡았고 회복은 없었다.

- **예산.** 레인들의 재시도 예산 하나를 쓴다(계약 `collect.step_retry` `max_retries`, 첫 run 뒤 run 수, 지금 4). 경보가 쓰는 수와 같다.
  표의 run 이 코드와 입력이 그대로인 채 연달아 실패해 그 수를 넘으면(`definitions.FAILED_RUNS`), 그 run 의 `not_stopped` 가 실패한다.
  규칙이 끝낸 run 과 같아져 `failed_again` 이 더 요청하지 않고, 그 단계도 다시 시도하지 않는다.
- **바뀔 때까지.** 같은지는 표의 코드 버전과 입력들의 최신 data version 으로 본다(`definitions.versions_seen`). Dagster 가
  materialization 의 provenance 로 적는 바로 그것이다. 그중 하나가 바뀌면 조건이 평소대로 시작하고(`LOGIC_CHANGED`), 그 run 은 셈을
  1부터 다시 한다. 코드 버전은 레인의 릴리스 파일과 그것이 읽는 계약을 덮는다(ADR-0635). 이미지 안 바이너리만 고친 릴리스는 다음 입력
  변화나 사람의 시작에서 돈다.
- **셈은 Dagster 에.** 셈과 본 버전은 실패한 run 의 `not_stopped` 메타데이터(`failed runs`, `versions seen`)에 실린다. 다음 실패는
  그 검사의 최근 평가를 읽는다. 같은 run 의 재시도는 그 run 하나로 센다. 기다린 run 과 성공한 run 의 `not_stopped` 는 셈이 없어 셈이 끊긴다.
  따로 만든 원장은 없다.
- **경보.** 예산을 다 쓴 run 은 다시 요청되지 않으니 그 run 에서 사건이 열리고(ADR-0616 2026-12-10 덧붙임), run 이 성공할 때까지 열려 있다.
  경보의 연속 실패 셈(`alerts.failed_streak`)은 그대로 둔다. 단계가 판정하지 못한 실패(`not_stopped` 가 없는 run)를 덮는다.
- 타일 레인의 파티션 재시도(`tile_lane.partition_condition`)는 이 덧붙임 밖이다. 합치기가 모든 접두를 기다린다.
- 시험:
  - `test_dagster_aws_collectors.test_a_load_failing_again_with_nothing_changed_stops_past_the_retry_budget_and_counts_its_runs`
  - `test_dagster_aws_collectors.test_a_load_failing_with_nothing_changed_is_asked_again_up_to_its_budget_and_again_once_its_inputs_change`

## 2026-12-10 덧붙임: 코드 변경은 그 레인이 다음에 요청할 때까지 남는다 (W134, 코디네이터 msg_0fd5c77292a2)

- **측정.** 소유 적재의 옛 코드 run 이 15:35–15:56Z 에 돌고 있을 때 코드가 바뀌었다(W129, 2026-12-10).
  `code_version_changed()` 는 한 tick 만 참인 사건이다. 그 tick 에는 run 이 돌고 있어서 `eager()` 가 요청하지 않았다.
  run 이 끝나 구체화하자 그 구체화가 "처리됨"이 되었다. 그래서 새 코드 53903972 는 한 번도 돌지 않았다.
  ADR-0635 의 "코드가 바뀌면 적재가 다시 돈다"가 모든 적재 레인에서 깨져 있었다.
- **결정.** 공통 `start_condition` 한 곳(`definitions.CODE_CHANGED`)에서 고친다. 코드 변경은 그 레인의 센서가 다음에 요청할 때까지
  남는 상태다(`code_version_changed().since(newly_requested())`). 사건 둘로 상태를 만드는 Dagster 의 문서화된 방법이다
  (declarative automation, status vs events).
  - 그 적재나 입력의 run 이 하나도 돌지 않는 첫 tick 에 한 번 요청한다. 변경 전에 요청된 옛 코드 run 은 이 상태를 끝내지 못한다.
  - 변경을 본 그 tick 의 요청은 상태를 끝내지 않는다. 그 run 이 옛 코드로 돌았을 수 있으므로 한 번 더 요청한다.
  - 요청한 run 이 실패하면 다시 묻지 않는다. 실패는 `failed_again` 의 몫이다(위 덧붙임). 그래서 실패가 tick 마다 되풀이되지 않는다.
- **Dagster 기본 기능을 먼저 찾았다.** Dagster 1.13.27 과 upstream main(2026-12-10)에는 "아직 구체화되지 않은 코드 버전" 같은 상태
  피연산자가 없다. `code_version_changed()` 는 커서만 두는 사건이다. UI 의 Unsynced(stale 원인 CODE)는 자동화 조건이 아니다.
  임의 Python 조건은 센서를 사용자 코드 서버에서 돌려야 한다(`use_user_code_server`, Preview). 그래서 기본 피연산자 둘을 엮었다.
- 수집기는 그대로다. 수집기의 코드 버전은 아무것도 시작하지 않는다.
- 시험: `test_dagster_aws_collectors.TheConditionStartsIt.test_a_code_change_while_a_run_of_the_old_code_is_in_progress_starts_the_load_once_that_run_ends`.
  - 옛 코드 run 이 도는 동안 새 코드로 평가하면 요청이 없다. run 이 끝난 다음 tick 에 한 번 요청하고, 그다음은 없다.
  - 코드 변경이 없으면 run 뒤에 아무것도 요청하지 않는다. 요청 바로 다음 tick 에 본 변경은 한 번 더 요청한다.
  - main 의 `definitions.py` 에서는 `[1, 0, 0, 0, 0, 0]` 으로 실패한다. 변경을 삼킨다.

## 2026-12-10 덧붙임: 다 쓴 재시도 예산으로 멈춘 표는 릴리스가 바뀌면 한 번 다시 묻는다 (W134, 코디네이터 msg_63af7a6038b2)

- **사고.** `industrial_complex_edge_export` 는 12-10 06:50~12:20Z 에 열 번 실패하고 재시도 예산을 다 썼다(`NOT_STOPPED` 실패).
  고친 코드(#2252)가 그 뒤에 배포됐지만 레인은 다시 돌지 않았다. 레인 103개 가운데 78개는 게시자의 Rust 만 돌리고
  `platform_files` 가 없다. 그래서 code version 이 없고, Rust 만 고친 배포는 "코드가 바뀜"으로 보이지 않는다. 입력이 바뀔 때까지
  멈춘다.
- **결정.** 센서 `spent_loads_on_new_release` 가 적재 레인의 표마다 마지막 `NOT_STOPPED` 판정을 본다. 다 쓴 예산으로 멈췄고
  (메타데이터 `retry budget spent`), 그 run 의 릴리스가 지금과 다르면 그 표를 한 번 다시 묻는다. 릴리스는 코드 서버가 도는
  이미지(`DAGSTER_CURRENT_IMAGE`)이고, ECS run launcher 가 run 마다 그 이미지를 띄운다(run 의 code origin 의
  `container_image`). run key 는 레인과 릴리스이므로 한 릴리스가 한 표를 두 번 묻지 않는다. 다시 실패하면 예산을 다시 쓰고
  다음 릴리스, 입력, 코드를 기다린다. 규칙으로 멈춘 표와 이번 릴리스에서 멈춘 표는 묻지 않는다.
- **비용.** 고쳐지지 않은 레인은 릴리스마다 run 하나를 더 쓴다. 명령마다 code version 을 두면(정리 장부 W134 12-10 줄) 그 명령이
  닿는 소스가 바뀐 릴리스에서만 묻게 된다.
- 시험: `test_dagster_aws_collectors.WhatARunReports.test_a_load_stopped_on_a_spent_budget_is_asked_again_once_when_the_release_changes`.

## 2026-12-11 덧붙임: run 안의 재시도는 지나갈 수 있는 실패에만 (W129, 코디네이터 msg_c45ecc8d929f)

2026-12-09 의 재시도 정책은 실패를 가리지 않고 run 안에서 네 번 더 돌렸다. 하루(12-10..11) 동안 굽기 run 81 개가
그렇게 실패했다. 실패한 run 마다 약 51 분(대기 1+3+7+15 분과 시도 다섯)이 들었고, 합쳐 약 37 vCPU-h 였다. 원인은 모두 같은
코드·입력에서 다시 나는 실패였다: 연 때의 디스크 검사, Basin 계약 조회, 저장 드라이버. 적재는 그 위에 실패한 뒤 대기 cron 의
tick 마다 다시 요청되므로(12-10 덧붙임), 결정적인 실패 하나가 run 다섯 × 시도 다섯으로 돌았다.

- **분류는 한 곳이다.** `collect_lane.retried_in_run(load, report)` 가 실패한 단계를 run 안에서 다시 돌릴지 정한다. 명령의
  종료 코드(`Report.code`: Pipes 실행기, 태스크 레인, 타일 레인이 모두 싣는다)로만 정한다.
  - 플랫폼의 실패: 명령이 돌지 않았거나(그 앞의 AWS 호출), 신호로 끝났거나(OOM kill, 잃은 작업자), 어떻게 끝났는지 모른다.
    다시 돈다.
  - 입력 거부: 종료 코드 65. 발행기의 `foundation_publisher_core::refusal::REFUSED_EXIT_CODE` 와 같은 수이고, 시험이 둘을
    묶는다. 다시 돌지 않는다. Kubernetes `podFailurePolicy` 의 `FailJob` 이 종료 코드로 가르는 선과 같다.
  - 그 밖의 종료: 적재는 run 안에서 다시 돌지 않는다. 다음 요청은 `failed_again` 이 대기 cron 의 다음 tick 에 예산 안에서
    한다. 지나가는 장애(12-09 의 카탈로그 503)에 필요한 재시도가 그것이다. 수집기는 다시 돈다. 다음 박자 전에는 아무것도 다시
    묻지 않고, 수집기는 저장한 상태에서 이어간다.
- 규칙으로 멈춤(`stopped`)과 다 쓴 예산(`spent`)은 그대로다. 둘 다 이 분류보다 먼저 재시도를 끈다.
- **효과.** 결정적인 적재 실패 하나는 run 다섯 × 시도 하나가 된다(전에는 시도 다섯). 같은 코드·입력에서 다섯 번째 run 뒤에는
  예산이 멈춘다.
- 시험: `test_aws_collect_lane.AFailureIsRetriedInItsRunOnlyWhenARetryCanPass`,
  `test_dagster_aws_collectors.WhatARunReports.test_a_step_runs_again_in_its_run_only_on_a_failure_a_retry_can_pass`.
- 고침 (2026-12-11, W134): 센서는 한 틱에 모든 적재 레인(84개)의 `NOT_STOPPED` 판정을 한 번 읽고, 멈춘 표의 run 을 한 번에
  읽는다. 처음 판은 레인마다 따로 읽었다(틱마다 84번). 코드 서버의 틱은 60초 제한을 함께 쓰고, `alarm_on_lane_incidents` 가 12-10
  19:50Z 부터 비슷한 낱개 읽기(약 160번)로 매 틱 시간 초과였다(W136). 시험이 한 틱의 읽기 횟수를 센다.
- 고침 (2026-12-11, W134, 코디네이터): `SPENT` 를 쓰기 전 릴리스(#2228~#2292)의 `NOT_STOPPED` 는 `FAILED_RUNS` 만 적었다. 그
  릴리스가 정한 대로 그 수가 예산을 넘었으면 다 쓴 것으로 읽는다(`spent_budget`). `industrial_complex_edge_export` 는 12-10 12:20Z 에
  그렇게 멈춰 새 릴리스에도 다시 묻지 않았다. 그때의 규칙 멈춤이 예산을 넘는 수를 가졌으면 한 번 다시 묻고, 그 run 이 `SPENT` 를 써서
  다시는 묻지 않는다. 시험: `test_a_check_written_before_the_spent_marker_counts_its_failed_runs`.

## 2026-12-15 덧붙임: OOM 은 결정적이고, 모든 단계의 실패는 한 길로 분류된다 (W145, 코디네이터 msg_9661165db0e4)

12-11 덧붙임의 분류(`collect_lane.retried_in_run`)는 레인 자산(`definitions.lane_definitions`)만 거쳤다. 타일 레인의
단계(`tile_lane.run_task`·`inputs`), 레인 파일 단계(`files_definitions`), 판 레인(ADR-0652)은 `Failure` 를 기본값
(`allow_retries=True`)으로 던져, 결정적 실패도 RetryPolicy 가 네 번 더 돌렸다.

- **OOM.** SIGKILL(`-9`, 셸을 거치면 `137`, `collect_lane.OOM_KILLED`)은 같은 태스크 크기에서 같은 한도에 닿는다. run 안에서
  다시 하지 않는다. 더 큰 크기는 계약 변경이다. 다른 신호(작업자를 잃은 SIGTERM)는 여전히 플랫폼의 것이라 다시 한다.
- **한 길.** 단계의 `NotReady`·`RunFailed` 는 `collect_lane.step_failure` 로만 `Failure` 가 된다(`allow_retries` 는
  `retried_in_run`). 명령이 단계와의 약속을 어긴 보고(빠진 값, 다른 파티션)와 몇 분 안에 오지 않는 기다림은
  `collect_lane.deterministic_failure`(재시도 없음)다.
- **가드.** `test_dagster_aws_retry_classification`: `orchestration/dagster/aws/*.py` 의 모든 `Failure(...)` 는 `allow_retries` 를
  밝힌다. 기본값의 `Failure` 가 다시 들어오면 실패한다.

## 2026-12-16 addendum: run retries take a transient failure, one decision keeps a deterministic one off (SSOT item 23, W136)

A failed run starts again with no person: `orchestration/dagster/aws/dagster.yaml` `run_retries` (`retry_on_asset_or_op_failure: true`, `max_retries: 2`), Dagster's own re-execution from the failure. It takes what the lanes' one `RetryPolicy` (contract `collect.step_retry`, about 26 minutes in the run) did not outlast: on 2026-12-16 04:52Z the NAT outage cut 15 partitions of the zoning tile backfill, and nobody could start them again without SSO.

Dagster's run retry does not read a step's `Failure(allow_retries=False)` (1.13.27 `_core/execution/retries.py` `auto_reexecution_should_retry_run`); it reads the run tag `dagster/retry_on_asset_or_op_failure` when the run fails. So the lanes' one decision that a failure does not pass, `collect_lane.deterministic_failure` (and `step_failure` for a failure `retried_in_run` does not retry), tags its run `false` (`collect_lane.no_run_retry`), and a blocking check that refuses (unfetched files past their bound, a data contract, a tile release gate) tags it the same way. Such a run starts again only if its worker died.

Kept: a load's `FAILED_RUNS`/`SPENT` budget (definitions.py). It bounds the runs `failed_again()` starts at the waiting cron's ticks and the one ask per release (`spent_loads_on_new_release`), each a run of its own group; the run retries' count is per run group, so it does not bound them.
