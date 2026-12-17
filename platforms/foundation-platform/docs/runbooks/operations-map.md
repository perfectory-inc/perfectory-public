---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-12-17
---

# 데이터 흐름 지도 — 호스트 시절의 자격 파일과 알림은 은퇴했다

호스트의 `operations-map.env`, Prometheus·Alertmanager 로 보내던 지도 알림은 데이터 호스트와 함께 은퇴했다
(루트 [ADR-0659](../../../../docs/adr/0659-decisions-voided-by-the-host-retirement-and-the-removal-of-airflow-datahub-kafka-and-trino.md)).
이 문서는 루트 ADR-0208 이 가리키는 자리로만 남는다.

ai-server 에 남은 인텔리전스 유닛의 실패 알림은
[저비용 운영 강화 런북의 슬랙 절](./foundation-platform-low-cost-production-hardening.md#ai-server-의-실패-알림은-슬랙에-닿는다)이다.
