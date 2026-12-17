---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-12-18
---

# 산업단지 경계 새 판 — 예약 작업 런북

[루트 ADR-0240](../../../../docs/adr/0240-the-complex-boundary-file-is-loaded-by-a-scheduled-job.md) 의 운영 절차다.
산단 경계 원천(`vworldkr__industrial_complex_boundary`, 파일 하나)은 매일 수집이 받고, 예약 작업 `complex_boundary_release` 가
새 파일을 `silver.industrial_complex_boundary` 에 덧붙이고 산단 타일을 다시 굽는다.

| 무엇 | 정본 |
| --- | --- |
| 작업 | `orchestration/jobs.v1.json` 의 `complex_boundary_release`(`started_by: inputs`) |
| 실행 | AWS 레인 `complex_boundary_release`(Dagster, `config/aws-platform.contract.json` `collect.lanes`). 호스트 유닛과 스크립트는 2026-12-16 에 지웠다(W136) |
| 명령 | 발행기 `run-complex-boundary-release` 하나(변환·적재까지; 호스트 스크립트의 Spark 적재를 대신, W135) |
| 지금 판 | 가장 새 `source_snapshot_id`(가장 늦은 `valid_from_utc`)의 행. 읽는 곳은 `current_official_boundaries` 하나 |
| 기록 | Dagster 의 그 레인 run 로그 |

## 한 번의 실행

Bronze 장부의 산단 경계 ZIP 중 `silver.industrial_complex_boundary` 가 기록하지 않은 것을 오래된 것부터, 단지의 현재 행과
이어 제 판으로 덧붙인다(판 id 는 `vworldkr__industrial_complex_boundary-<객체 이름>`). 바뀌었으면 산단 타일 레인
(`complex_tile_bake`)이 판의 변화를 보고 다시 굽는다([지도 편집 접기 런북](./map-edit-fold.md)의 AWS 절).

요약 줄은 `complex-boundary-release-summary-json {…}` 이고 run 의 결과는 `changed` 또는 `unchanged` 다.

| 요약 | 뜻 |
| --- | --- |
| `unchanged`, `"reason": "already_loaded"` | Silver 가 장부의 ZIP 을 모두 가졌다 |
| `changed`, `editions`·`rows`·`complexes` | 그 판들을 덧붙였다 |

## 켜기

2026-10-20 감독 실행(`unchanged reason=already_loaded`) 뒤 켰다. AWS 레인은 첫 실행에서 Bronze 의 ZIP 으로 표를 다시 지었다
(W135).

## 거부

| 문구 | 할 일 |
| --- | --- |
| `refusing an object key outside the Bronze layout` | 수집 장부·R2 를 조사한다(사고) |
| 발행기 `.prj` 투영 거부 | 제공자가 좌표계를 바꿨다. ADR-0042 와 계약의 `geometry_srid` 를 먼저 본다 |
| 서빙본·PostGIS 투영의 `two active official boundaries` | 같은 판 안에 한 단지 경계가 둘이다. 원천을 조사한다 |
