---
status: current
owner: gongzzang-제품
doc_type: runbook
last_reviewed: 2026-12-18
---

# Foundation Platform 연동 운영 런북

## 범위

이 런북은 Gongzzang 런타임의 Foundation Platform 호출을 다룬다. Foundation Platform 웹훅 수신과 앵커
가져오기는 2026-12-18 에 지웠다([루트 ADR-0413](../../../../docs/adr/0413-the-parcel-anchor-marker-tile-pipeline-retires-and-returns-as-a-cluster-unit-of-the-tile-bake.md)).

Policy SSOT: [`docs/architecture/platform-integration/operations-policy.v1.json`](../architecture/platform-integration/operations-policy.v1.json).
필수 span 속성(`telemetry.required_span_attributes`), 금지 속성(`telemetry.forbidden_attributes`),
SLO 수치(`slos`), 알림 정의(`alerts`), 필수 부하·장애 시험(`load_fault_tests`)은 모두 그 파일이 정본이다.
이 런북은 수치를 다시 적지 않고, 알림이 울렸을 때 할 일만 적는다.

서비스 token·cookie·authorization header를 절대 로그에 남기지 않는다.

## 알림별 대응

`foundation_platform_catalog_read_slo_burn`

- 먼저 Foundation Platform health, network egress, 최근 deploy를 확인한다.
- circuit이 열렸으면 직접 DB 접근을 추가하지 말고 degraded 응답을 계속 제공한다.

`foundation_platform_catalog_circuit_open`

- 실패가 timeout·429·5xx 중 무엇인지 확인한다.
- ad hoc client로 breaker를 우회하지 않는다.

## 부하·장애 검증

필수 시험 목록과 각 시험 파일은 `operations-policy.v1.json`의 `load_fault_tests`가 정본이다.
운영 준비 조건은 그 시험과 [`index.v1.json`](../architecture/platform-integration/index.v1.json)의
platform-integration policy 계약이 계속 유지되는 것이다.
