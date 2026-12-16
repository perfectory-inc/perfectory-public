# ADR 0636: 카탈로그 outbox 는 Postgres 표로 남고, AWS 의 Dagster 자산이 전한다

- Status: Accepted
- Date: 2026-12-02
- Amends: [ADR-0410](./0410-the-repository-is-held-to-five-testable-cleanup-rules-and-every-artifact-comes-from-one-declared-definition.md)
  표의 "큐·아웃박스" 줄(A-F18·A-O02: 이미 쓰는 Kafka 위 Debezium Outbox Event Router; A-F21·A-O18: JobBus 를 `pgmq`
  로). 그 줄의 전제(호스트의 Kafka)가 AWS 에는 없다.
- Builds on: [ADR-0079](./0079-the-outbox-gets-a-postman-on-a-schedule.md)(outbox 를 정해진 때 전한다),
  [ADR-0616](./0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md)(데이터 작업은
  AWS ECS 의 Dagster 자산, 호스트 작업 층은 옮기지 않는다)

## Context

2026-12-02 감사(플랫폼 코어 #3)가 짚었다: ADR-0616 은 호스트가 물러난 뒤 outbox 를 누가 전하는지 말하지 않는다.
ADR-0410 의 Debezium 안은 호스트의 Kafka 를 전제했는데 AWS 스택(`infra/aws`)에는 Kafka·MSK 가 없다.

오늘 outbox 가 하는 일(W123 조사, 운영 DB 읽기 전용 SQL, 2026-12-02):

- 생산자가 자기 트랜잭션 안에서 `catalog.outbox_event` 에 쓴다:
  - 카탈로그 작업 단위: `industrial_complex.created/updated`
  - 건축HUB 대량 수집의 JobBus 확인(ack): `collection.raw_written`. Bronze 저장(`bronze_committer.rs`)은 이 이벤트를 쓰지 않는다
  - gold 발행: `vector_tile_runtime_manifest.published`
  - Bronze 저장소의 고아 후보 대체: `orphan_candidate.displaced`(`bronze_repository.rs`)
- 호스트 작업 `outbox_publish`(30분마다, `foundation-outbox` 의 SKIP LOCKED 임대·재시도·격리)가 전한다.
- 효과가 있는 소비자는 하나다: 타일 런타임 매니페스트를 R2 에 쓰는 일.
- 나머지 퍼뜨리기는 꺼진 Kafka 아니면 서명한 웹훅(`FOUNDATION_PLATFORM_OUTBOX_WEBHOOK_ENDPOINTS`, 공짱 수신기)이다. 공짱은 배포돼 있지 않다.
- 지난 30일 실측:

  | 이벤트 | 전한 건수 |
  |---|---|
  | `industrial_complex.updated` | 1,441 |
  | `raw_written` | 57 |
  | 매니페스트 | 3 |

  대기 0, 격리 0 이다.
- AWS 레인의 Bronze 저장소도 RDS 의 같은 표에 쓴다. 지금은 그것을 전하는 이가 없다.

대기업 표준은 "트랜잭션 outbox + 폴링 발행자"(microservices.io Transactional outbox, Polling publisher)다. 로그 꼬리 읽기
(Debezium)는 Kafka Connect 를 둘 때의 선택지다.

견준 안:

- **P1(고른 것).** 표는 RDS 에 두고, 전하는 일은 Dagster 가 한다.
- **P2.** EventBridge 버스로 퍼뜨린다. 외부 소비자가 둘 이상일 때만 값을 한다.
- **P3.** 소비자마다 SQS 를 둔다. 조각이 많고, 지금 필요한 곳이 없다.

## Decision

1. **outbox 는 생산자의 Postgres 표로 남는다.** AWS 에서는 RDS 의 `catalog.outbox_event` 다. 생산자는 지금처럼 같은
   트랜잭션에서 쓴다. Kafka 퍼뜨리기(`kafka_broadcaster.rs`)와 Debezium 계획은 지운다.
2. **전하는 이는 Dagster 자산 `outbox/catalog` 이다**(`orchestration/dagster/aws/outbox.py`, 코디네이터 2026-12-02).
   - 이 코드 위치의 수집기 자산 모두의 하류다. 수집기의 Bronze 저장이 같은 트랜잭션에서 `orphan_candidate.displaced` 를
     쓰므로, 수집기의 데이터 버전이 바뀌면 시작한다(적재 레인과 같은 조건, ADR-0623 §1-2). 일정으로 돌지 않는다.
   - DB 를 보는 센서는 두지 않는다. 코드 서버의 역할은 작업 비밀을 읽지 않는다(`infra/aws/dagster.tf`). DB 는 실행
     작업이 자기 실행 역할 `<project>-outbox-relay` 로 읽는다. 그 역할은 DB 역할 비밀만 읽는다(`infra/aws/outbox.tf`).
   - 실행은 발행기의 기존 `publish-outbox-once` 를 Dagster Pipes(PipesSubprocessClient)로 돌린다. 임대·재시도·격리는
     `foundation-outbox` 그대로다.
   - AWS 의 전하기는 객체 저장소가 없다(`FOUNDATION_PLATFORM_OBJECT_STORAGE_DRIVER=none`). 전하면 객체를 쓰는 이벤트
     (매니페스트 포인터·런타임 매니페스트, `OBJECT_WRITING_EVENT_TYPES`)는 집지 않고 대기로 남겨 보이게 둔다. 효과 없이
     전한 것으로 표시하지 않는다. §3 이 매니페스트를 자산으로 만들면 이 예외는 없어진다.
   - 호스트 작업 `outbox_publish` 는 호스트의 DB 를 전한다. 이 자산은 AWS 의 DB(RDS)를 전하므로 둘은 다른 outbox 다.
     그래서 호스트 작업은 호스트 DB 에 쓰는 마지막 생산자가 옮길 때 `enabled:false` 가 된다(코디네이터 2026-12-03, W123f.
     처음 적은 "이 자산이 처음 성공한 PR 에서" 를 고친다: 그때 끄면 아래 생산자의 이벤트가 호스트 DB 에서 대기로 남는다).
     생산자는 둘이다. (1) 호스트가 돌리는 작업(ADR-0625 의 `runs_on_host`) 중 operations 묶음 밖의 것. 수집기의 Bronze
     쓰기가 orphan_candidate.displaced 를 더하고, 적재·Gold 가 카탈로그 이벤트를 더한다. 2026-12-03 에는 source_sweep,
     court_auction_collect, industrial_complex_address_source_collect, rt_molit_real_transaction_collect,
     parcel_number_change_history, bronze_epoch, bronze_ledger_export, court_auction_silver 다. (2) 호스트의
     `foundation-api`(검토 적용·지도 편집). 둘 중 하나라도 남았는데 끄면 `orchestration/tests/test_aws_outbox_relay.py` 가
     실패한다.
   - `publish-outbox-once` 는 전한·재시도·격리 수와 남은 대기·보류 수를 Pipes 로 이 자산의 materialization 에 낸다.
     검사 `outbox_drains` 는 격리된 줄이 있거나 대기가 앞 run 보다 늘면 경고(WARN)다(코디네이터 2026-12-03).
   - 수집기 밖의 생산자는 아직 호스트에 있다(코디네이터 2026-12-03). `industrial_complex.*` 의 정준 적재(호스트 유닛
     `industrial_complex_canonical_load`)는 AWS 로 옮기는 전환에서 그 자산을 `outbox/catalog` 의 상류로 더한다. API 의
     검토 적용이 쓰는 이벤트를 무엇이 시작하는지는 API 가 옮길 때 정한다.
3. **런타임 매니페스트는 자산이다.** 타일 매니페스트 승격의 하류 자산으로 둔다. outbox 의 곁가지 효과로 두지 않는다.
4. **웹훅 서명은 Standard Webhooks(standardwebhooks.com)를 따른다.**
   - 머리 `webhook-id`·`webhook-timestamp`·`webhook-signature` 를 쓴다. 지금의 `x-foundation-platform-*` 머리를 갈음한다(감사 A-O13).
   - 수신기(공짱)는 그 라이브러리로 확인한다.
5. **JobBus 는 지운다.**
   - 마지막 호출자는 건축HUB 대량 수집이다.
   - W101c 가 그 레인을 AWS 로 옮기면, 파일 하나를 Dagster 파티션 하나로 하고 실행 재시도 정책을 쓴다.
   - 그 PR 에서 `jobbus.rs`·`postgres_jobbus.rs` 와 그 시험을 지운다.
   - `collection.raw_written`(`catalog.collection.raw_written.v1`)은 JobBus 와 함께 은퇴한다(코디네이터 2026-12-02). 유일한
     생산자가 JobBus 확인이었고, 소비자가 없다(Kafka 꺼짐, 공짱 웹훅 미배포). Bronze 자산의 Dagster 구체화가 그 기록이다. 실제
     소비자가 생기면 이 ADR 을 다시 연다.
   - 2026-12-03 덧붙임(코디네이터, W123i): Kafka 방송기(`kafka_broadcaster.rs`)도 JobBus 와 함께 지웠다(시험·xtask `live kafka`·CI 잡 포함). 앞으로 소비자가 생기면 이 코드를 되살리지 않고 관리형 표준으로 이 ADR 을 다시 연다(`deny.toml` 이 `rdkafka` 를 막는다).
6. **EventBridge 는 나중이다.** 외부 소비자가 둘 이상이 될 때 이 ADR 을 다시 연다.

## Consequences

- AWS 에서 RDS 의 대기 행이 다시 전해진다. 호스트가 물러나도 outbox 가 멈추지 않는다.
- 운영할 메시지 버스가 없다. 비용은 자동화 센서 평가(Dagster 데몬 안)와 수집기가 무언가 쓴 뒤의 작은 실행 한 번이다.
- 퍼뜨리기 소비자를 더할 때마다 같은 작업 안의 전달처가 는다. 소비자가 독립 재시도를 원하면 P2 로 간다.

## 2026-12-16 덧붙임 (W136): §3 의 매니페스트는 타일 release 가 쓴다

- **쓰는 이.** 런타임 매니페스트 객체(포인터 `gold/vector-tiles/runtime-manifest.json` 과 불변 사본
  `gold/vector-tiles/manifests/<id>.json`)는 타일 레인 자산 `tiles/<unit>/release` 의 산출이다(ADR-0618 §2). release
  단계(`lakehouse_tile_bake_assets.rs` 의 `release`)가 승격한 뒤, 그리고 이미 보이는 판이라 승격하지 않을 때도, Catalog
  가 활성으로 표시한 매니페스트를 쓴다(`foundation-outbox` 의 `publish_active_runtime_manifest`). 그래서 승격 뒤 쓰기 전에
  죽은 run 은 release 가 다시 돌 때 고쳐진다(실패한 release 는 레인의 cron 이 지나면 다시 시작한다,
  `tile_lane.downstream_condition`).
- **차례.** 두 단위의 release 가 함께 돌면 Postgres 트랜잭션 advisory 잠금(`pg_advisory_xact_lock`) 하나가 차례를
  정한다. 잠금을 잡은 뒤 활성 행을 읽고 두 객체를 쓴 다음 놓으므로, 늦게 쓴 옛 매니페스트가 새것을 덮지 않는다.
- **따로 된 자산으로 두지 않은 까닭.** 매니페스트를 바꾸는 일은 release 의 승격 하나뿐이고, release 는 쓰는 데 필요한
  두 자격(발행기 DB 역할, 타일 버킷 쓰기)을 이미 가진다. 따로 된 자산은 자기 레인(역할·작업 항목·카탈로그 권한)을 하나 더
  만들 뿐이다. 신선도·실패·재시도는 release 자산의 Dagster 기본 기능(자동화 조건, run 실패 경보) 그대로다.
- **자격.** 모든 타일 레인의 타일 버킷 자격이 두 객체에 닿는다. 계약 `vector_tile_gateway.runtime_manifest`
  (`object_key`, `copies_prefix`)에서 `infra/aws/collect.tf` 가 만든다. 레인마다 적지 않는다.
- **지운 두 번째 길.** outbox 가 매니페스트를 쓰던 `CatalogEventBroadcaster` 와 §2 의 보류 예외
  (`OBJECT_WRITING_EVENT_TYPES`, 객체 저장소 없는 전하기가 `published.v2` 를 대기로 두던 것)를 지웠다. 전하기는 객체를
  쓰지 않고 모든 이벤트를 수신처로 전한다.
- **공개 주소.** 타일 엣지가 `https://tiles.perfectory.io/runtime-manifest` 로 낸다(ADR-0254 2026-12-16 덧붙임).
