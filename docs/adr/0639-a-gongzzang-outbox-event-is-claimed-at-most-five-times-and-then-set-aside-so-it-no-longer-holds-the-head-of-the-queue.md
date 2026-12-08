# ADR 0639: 공짱 아웃박스 이벤트는 다섯 번까지만 청구하고, 그다음엔 따로 두어 줄의 머리를 막지 않는다

- Status: Accepted
- Date: 2026-12-03
- Builds on: 공짱 `20260719000120_outbox_delivery_leases.sql`(lease 청구), foundation-outbox `max_retries`
  (`platforms/foundation-platform/crates/foundation-outbox/src/config.rs`, 격리 `catalog.outbox_quarantine`)

## Context

보안 감사 run-1 NV-13(W125). 공짱 아웃박스 발행기(`gongzzang-outbox-publisher`)는 발행되지 않은 이벤트를
오래된 것부터 `limit` 개 청구하고(`claim_unpublished`), 싱크가 실패하면 아무것도 남기지 않은 채 lease 가
끝나기를 기다려 같은 이벤트를 다시 청구한다.

- 시도 상한이 없다: 늘 실패하는 이벤트(예: 상한을 넘는 사진 객체, NV-15)는 영원히 다시 청구된다.
- 줄의 머리를 막는다: 청구가 오래된 순 `limit` 개라, 그런 이벤트가 `limit` 개 쌓이면 그 뒤의 모든 이벤트가
  발행되지 않는다.
- 무엇이 실패했는지 행에 남지 않는다(로그뿐).
- 발행 중 죽는 프로세스(메모리 초과 등)는 실패를 기록할 기회도 없다.

foundation-outbox 는 같은 문제를 `retry_count` 와 상한 5(`max_retries`) 뒤 격리로 이미 푼다. 공짱은 영역
경계(루트 ADR-0001) 때문에 그 코드를 쓸 수 없고, 같은 규칙을 자기 표에 둔다. gongzzang-api·아웃박스는 지금
어디서도 돌지 않는다(W123) — 배포 전에 고친다.

## Decision

1. `outbox_event` 에 `attempts integer not null default 0`, `last_error text`, `quarantined_at timestamptz`
   를 더한다. 청구 색인 `outbox_claimable_idx` 는 `published_at is null and quarantined_at is null` 인 행만
   담는다.
2. **청구가 시도를 센다.** 한 번 청구할 때마다 `attempts + 1`. 실패를 기록하지 못하고 죽은 프로세스의
   시도도 그렇게 센다.
3. **상한은 5** (`outbox_event_domain::repository::MAX_DELIVERY_ATTEMPTS`), foundation-outbox `max_retries`
   와 같은 값이다.
4. **실패 기록.** 싱크가 실패하면 발행기가 `record_failure` 로 `last_error`(앞 2,000자)를 남긴다. 상한에
   닿았으면 그 자리에서 `quarantined_at` 을 찍고 lease 를 비운다. 닿지 않았으면 lease 를 그대로 둔다 — lease
   만료가 다음 시도까지의 대기다(전과 같다).
5. **실패 기록 없이 상한에 닿은 행**은 다음 청구가 청구하지 않고 격리한다(`last_error` 가 비어 있으면
   `delivery attempts exhausted with no recorded failure`).
6. **격리된 행은 청구 대상이 아니다** — 줄의 머리를 막지 않는다. 다시 보내는 것은 운영자가 원인을 고친 뒤
   `quarantined_at`·`attempts` 를 비우는 한 줄의 갱신이다. 격리된 행은 그때까지 지우지 않는다.
7. 발행기는 시작할 때 이 열들이 없으면 시작하지 않는다(`validate_delivery_lease_schema`).

## Consequences

- 같은 이벤트가 끝없이 다시 청구되지 않고, 독 이벤트가 `limit` 개 쌓여도 뒤 이벤트가 발행된다.
- 발행되지 못한 이벤트가 있을 수 있다: 격리는 `error` 로그 한 줄과 행의 `quarantined_at` 으로 보인다.
  알림으로 올리는 것은 공짱 배포 설계(W123)의 몫이다.
- 스키마 변경은 이 ADR 의 마이그레이션 PR 이 먼저(더하기만, 옛 코드와 호환), 코드 PR 이 그 뒤다
  (`products/gongzzang/migrations/README.md` 블루-그린 규칙).
- 시험: 통합 시험이 늘 실패하는 이벤트가 다섯 번째 실패에서 격리되고 그 뒤 청구되지 않으며, 격리된 머리 뒤의
  이벤트가 발행되고, 실패 기록 없이 다섯 번 청구된 행이 여섯 번째 청구에서 격리됨을 본다.
