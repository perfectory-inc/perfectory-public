---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-12-09
---

# 데이터 카탈로그 운영

직원은 더니어의 데이터 카탈로그 메뉴로 읽는다(루트 ADR-0119, Foundation `/data-catalog/v1/*` 경유). 카탈로그의 사실은
우리가 가진 파일과 API 에 있다(루트 ADR-0609 §1): 실행 기록은 그 작업을 돌린 오케스트레이터(Dagster, Airflow 가 아직 돌리는
작업은 그 DAG), 칸·계보는 계약 파일·Iceberg REST·파이프라인 그래프, 품질 결과는 Dagster 자산 검사다.

DataHub 는 걷어 냈다(루트 ADR-0609 §4, W137). 배포 9단계(`foundation-release.sh datahub`)가 호스트에 남은 `datahub`
compose 프로젝트의 컨테이너와 네트워크를 지운다. 볼륨은 30일 남기고, 지우는 것은 다른 PR 이다. 다시 들이는 길은 같은 ADR
§5 다.

## 품질 검사

작업 `data_quality`(매일 07:20 UTC, `scripts/ops/data-quality-check.py`)가 계약 파일(`contracts/data`)의 기계 규칙을
레이크하우스에 돌린다. 규칙마다 결과를 Dagster 자산 검사로 남긴다(루트 ADR-0609 §2). 검사는 코드 위치가 같은 계약
파일에서 선언한다(`orchestration/dagster/contract_checks.py`). 유닛은 결과를 Pipes `report_asset_check` 줄로 저널에 쓰고,
그 유닛을 돌린 op 가 평가로 기록한다.

| 검사 | 판정 |
|---|---|
| `contract_allowed_values_<칸>` | 값이 있고 `validValues` 에 없는 행이 하나라도 있으면 실패 |
| `contract_columns_present` | 계약의 칸이 실제 표에 하나라도 없으면 실패 |
| `contract_region_codes_paired` | `pnu` 칸이 있는 Silver 표에서, 폐지된 법정동 코드인데 변경표(`silver.legal_dong_code_change`)에 짝이 없는 코드 아래의 행이 하나라도 있으면 실패. 결과에 코드(폐지일)와 행 수가 남는다 |

- 글로 적은 규칙은 돌리지 않고 결과도 적지 않는다.
- 레이크하우스에 아직 없는 표는 실패가 아니라 "absent" 로 센다(지도의 implemented 는 코드가 있다는 뜻).
- 처음 판정되는 계약은 7일 동안 WARN 으로만 남긴다(`warned`). 그 뒤는 ERROR 다. 첫 판정일은 `first-checked.json` 에 있다.
- `contract_region_codes_paired` 는 계약의 나이와 상관없이 그 규칙이 처음 돈 날부터 7일 동안 WARN 이다. 실패를 고치는 곳은 그 표가 아니라 변경표다(짝이 생기면 같은 행으로 통과한다). Gold 는 짝을 거쳐서만 코드를 옮기므로, 짝 없는 폐지 코드의 행은 어느 서빙 필지에도 닿지 않는다.
  집행되는 규칙이 하나라도 실패하면 작업이 실패로 끝나 알림이 간다.
- 스냅숏과 규칙 지문이 직전 평가와 같은 표는 다시 세지 않는다. 직전 평가는 Dagster 의 읽기 전용 웹서버에서 읽는다.
- 결과는 Dagster 화면의 자산 → Checks 와 더니어 운영 현황의 품질 칸(`GET /data-catalog/v1/quality-checks`)에서 본다.

2026-10-01 첫 실행: 계약 35개, 통과 31, 실패 1, 표 없음 7. 실패는 `gold.parcel_panel` 에 계약의 `row_digest`
(ADR-0099, 9/10 추가)와 `attached_via_json`(ADR-0113 §6, 9/30 추가)이 없는 것 — 운영 표가 9/9 이후 다시 만들어지지
않았다.
