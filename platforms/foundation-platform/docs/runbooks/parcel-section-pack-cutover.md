---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-12-18
---

# 필지 by-PNU 묶음 파일 전환 — 끝났다

PNU 하나당 객체에서 묶음 파일로 옮기는 전환은 2026-10-18 에 끝났고, 레인은 묶음 전용(`pack_only`)이다
([루트 ADR-0274](../../../../docs/adr/0274-the-by-pnu-bake-does-only-the-work-a-change-needs.md),
[루트 ADR-0147](../../../../docs/adr/0147-by-pnu-documents-are-served-from-section-packs.md)). 전환 때 쓰던 호스트 운영자 스크립트·측정 유닛·매시 감시
타이머는 데이터 호스트와 함께 은퇴했다([루트 ADR-0659](../../../../docs/adr/0659-decisions-voided-by-the-host-retirement-and-the-removal-of-airflow-datahub-kafka-and-trino.md)). 굽기는 AWS 의 Dagster 자산이다([루트 ADR-0616](../../../../docs/adr/0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md)).

이 문서는 다른 문서가 가리키는 자리로만 남는다. 전환 당시의 절차는 git 기록에 있다.
