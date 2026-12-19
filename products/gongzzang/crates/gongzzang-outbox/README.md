---
status: current
owner: gongzzang-제품
doc_type: README
last_reviewed: 2026-11-05
---

# gongzzang-outbox

Gongzzang 제품 이벤트를 durable outbox에서 발행하는 경계입니다. `tick`이
`OutboxRepository::claim_unpublished`(lease)로 이벤트를 가져와 `Sink`로 발행하고, 기본 sink는
`LoggingSink`입니다. 운영에서 도는 발행 daemon 은 없어요(매물이 플랫폼으로 옮겨 가면 이 경계도 같이 빠져요).
Foundation 이벤트와 제품 이벤트는 각 소유 영역의 계약을 따릅니다.

- 검증: `cargo test -p gongzzang-outbox`
