---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-12-18
---

# 건축물대장 층별 정보(FLOOR) — Silver 레인 새로 고침의 한 레인

`silver.building_register_floor` 는 AWS 레인 `building_register_floor`(발행기 `run-silver-refresh`, `LANE=building-register-floor`)가
싣는다: 한 대장 판의 층별개요·표제부 ZIP 을 run 안에서 내보내고 전유부처럼 비교한다(루트 ADR-0635 2026-12-10 덧붙임).
운영 절차는 [Silver 레인 새로 고침 런북](./silver-refresh.md) 하나다. 원천 판은
`infra/lakehouse/contracts/hub-building-register-floor-source-objects.json` 이 정한다.

호스트의 FLOOR 주기(`foundation-building-register-floor.service`, 제어 컨테이너, 이력 검사·적재 명령)는 데이터 호스트와 함께
은퇴했다([루트 ADR-0659](../../../../docs/adr/0659-decisions-voided-by-the-host-retirement-and-the-removal-of-airflow-datahub-kafka-and-trino.md)).

이 레인은 덧붙이기만 한다. 잘못 실린 판은 지우지 않는다(append-only): 다음 판의 기록과 `row_versions`(editions)가 읽는 판을 정한다.
