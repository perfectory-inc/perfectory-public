---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-10-01
---

# 데이터 카탈로그(DataHub) 운영

[ADR-0117](../../../../docs/adr/0117-metadata-has-one-contract-per-dataset-and-one-place-to-look.md)이
정한 데이터 카탈로그의 저장소다.
직원은 더니어의 데이터 카탈로그 메뉴로 읽고(ADR-0119, Foundation `/data-catalog/v1/*` 경유), DataHub 웹 화면은
플랫폼 관리자만 SSH 터널로 쓴다. Foundation API 는 공유 네트워크 `metadata-shared` 에서 `datahub-gms` 로 닿는다.
Foundation 과 같은 장비에서 돈다.

예약 작업의 실행 기록(운영 현황의 예약 작업 칸과 Slack 경보, `GET /data-catalog/v1/scheduled-jobs`)은 DataHub 에서
읽지 않는다. 그 작업을 돌린 오케스트레이터에서 읽는다: Dagster 의 run, 2026-11-25 까지 Airflow 가 돌리는 작업은 그
DAG 의 run 이다(루트 ADR-0609 §1). 실행이 OpenLineage 로 DataHub 에 보내는 기록은 DataHub 를 걷어 낼 때까지(같은 ADR
§4) 쌓이기만 하고 아무도 읽지 않는다.

## 무엇이 어디 있나

| 무엇 | 위치 |
|---|---|
| 업스트림 compose(이미지 digest 고정)와 우리 설정(포트·비밀값·로그인·메모리) | `infra/datahub/compose.yml` (별도 override 파일 없음) |
| 실행 스크립트 | `scripts/deploy/datahub-runtime.sh` |
| 비밀값·상태 | `config/host-layout.contract.json` 의 `datahub.state_dir`(`/var/lib/foundation-platform/datahub`, root 0700) 하나뿐이다. 다른 곳에 설치된 장비(`adopt_from`)는 배포의 `foundation-release.sh datahub` 가 한 번 복사해 옮긴다. 컴포즈 명령은 root 로 돈다 |
| Zitadel 로그인 앱 | identity-platform `config/staff-console-applications.v1.json` 의 `datahub` 줄 |

웹 화면은 `127.0.0.1:19002`, GMS API 는 `127.0.0.1:18095` 에만 열린다. 직원은 SSH 터널로 들어온다.

## 처음 올리기

1. (W130e 부터 막힘) 호스트의 Zitadel 과 그 설정 스크립트는 은퇴했다. 호스트 DataHub 는 host_scope 로 멈춰 있고, 사장 결정(11-23)대로
   지운다. 이 절은 지우기 전까지의 기록이다. 예전에는 이 단계가 `datahub` 앱과 client id·secret
   (`/etc/identity-platform/secrets/datahub-oidc-client.env`)을 만들었다.
2. `scripts/deploy/datahub-runtime.sh init-secrets` — 비밀값 파일을 한 번 만든다. 화면에 찍지 않는다.
3. `scripts/deploy/datahub-runtime.sh up -d` — UI·GMS 응답과 "로그인이 Zitadel 로 넘어감"까지 확인하고
   끝난다. 하나라도 아니면 실패로 끝난다.
4. `scripts/deploy/datahub-runtime.sh provision <직원 이메일>` — 미리 등록된 계정만 들어올 수 있다
   (Zitadel 로그인만으로는 접근이 아니다).

## 실물 수집

`scripts/deploy/datahub-runtime.sh ingest lakehouse-iceberg` 가 `infra/datahub/recipes/lakehouse-iceberg.yml` 로
레이크하우스 카탈로그의 모든 표(이름·칸·타입·스냅숏)를 읽어 온다. 행은 읽지 않는다. 레시피의 `${변수}` 는 실행하는
프로세스의 환경에서 이름으로만 넘기며 값을 찍지 않는다(R2 reader 키·카탈로그 토큰). 매일 실행은 Airflow 가 맡는다
(ADR-0118); 그 전까지는 손으로 돌린다.

선언 흐름(`seed_declared_lineage.py`)은 레이크하우스 표를 같은 `iceberg` 엔티티에 붙인다 — 설명·선언 상태는
사람 편집 설명칸에, 흐름은 작업(job)으로. 그래서 한 표에 계획(설명·흐름)과 실물(칸·스냅숏)이 함께 보인다.

2026-10-01 첫 수집: 표 38개, 실패 0. 계획과 실물의 차이:

| 차이 | 표 |
|---|---|
| 계획에 "implemented" 인데 레이크하우스에 없음 | `silver.parcel_registry`, `silver.parcel_lineage`, `gold.lineage_review_queue`; 법정동코드 등록부와 저장된 시군구 대응표는 루트 ADR-0145 로 폐기(계획에서도 뺐다) |
| 계획에 계약만 있음(정상) | `gold.complex_spatial_locator`, `silver.complex_parcel_memberships` |
| 레이크하우스에 있는데 계획에 없음 | 시험 흔적 8개(`*_smoke`, `*_probe`, `dist_probe.*`, `sail_probe.*`), `gold.building_resources`, `gongzzang_silver.court_auction_property` |

## 데이터 계약 등록

`contracts/data/*.odcs.yaml`(ADR-0123, 생성물)을 등록한다. 계약 파일이 바뀐 릴리스를 배포한 뒤 돌린다.

```bash
bash /opt/foundation-platform/current/scripts/deploy/datahub-runtime.sh ingest data-contracts
```

DataHub 의 `odcs` 수집기가 계약마다 `odcs` 플랫폼에 논리 데이터셋(계약 id 가 이름)을 만들고, 품질 규칙마다
검사 항목(assertion)과 표 구조 검사를 붙이고, 같은 이름의 `iceberg` 표에 연결한다. 수집기는 공식 ODCS
JSON 스키마로 계약을 검증한다(`validation_errors` 가 0 이어야 한다). 계약에서 빠진 표는 다음 실행에서 지워진다.

2026-10-01 첫 등록: 계약 35개, 실제 표 연결 35개(모두 실재 확인), 검사 항목 148개 + 표 구조 35개, 검증 오류 0.

- DataHub 1.7 은 ODCS v3.1 까지 읽는다(v3.2 계약은 "Unsupported apiVersion" 으로 하나도 들어가지 않는다).
- 수집 결과의 절반 이상이 바뀌면 DataHub 가 옛 항목 삭제를 한 번 미룬다(`fail_safe_threshold`). 이름 규칙을 바꾼
  직후라면 한 번 더 돌리면 정리된다.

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
- 처음 판정되는 계약은 7일 동안 WARN 으로만 남긴다(`warned`). 그 뒤와, DataHub 가 전에 판정한 계약은 ERROR 다.
- `contract_region_codes_paired` 는 계약의 나이와 상관없이 그 규칙이 처음 돈 날부터 7일 동안 WARN 이다. 실패를 고치는 곳은 그 표가 아니라 변경표다(짝이 생기면 같은 행으로 통과한다). Gold 는 짝을 거쳐서만 코드를 옮기므로, 짝 없는 폐지 코드의 행은 어느 서빙 필지에도 닿지 않는다.
  집행되는 규칙이 하나라도 실패하면 작업이 실패로 끝나 알림이 간다.
- 스냅숏과 규칙 지문이 직전 평가와 같은 표는 다시 세지 않는다. 직전 평가는 Dagster 의 읽기 전용 웹서버에서 읽는다.
- 결과는 Dagster 화면의 자산 → Checks 와 더니어 운영 현황의 품질 칸(`GET /data-catalog/v1/quality-checks`)에서 본다.

2026-10-01 첫 실행: 계약 35개, 통과 31, 실패 1, 표 없음 7. 실패는 `gold.parcel_panel` 에 계약의 `row_digest`
(ADR-0099, 9/10 추가)와 `attached_via_json`(ADR-0113 §6, 9/30 추가)이 없는 것 — 운영 표가 9/9 이후 다시 만들어지지
않았다. 2026-11-23 까지는 결과를 DataHub 의 검사 항목(assertion)에 적었고, DataHub 가 아는 35개만 기록이 남았다.

## 확인

- 비밀번호 로그인은 꺼져 있다: `POST /logIn` 은 어떤 비밀번호로도 400 이다.
- 컨테이너마다 메모리 상한이 있다(합계 약 8.4GB, 실측 사용 약 4.5GB).

## 버전 올리기

`compose.yml` 을 새 판의 업스트림 파일로 바꾸고, 새 이미지를 받아 digest 로 다시 고정한 뒤 `up -d` 한다.
`system-update` 컨테이너가 저장소 구조를 맞춘다.

병합된 `compose.yml` 변경은 배포가 직접 적용한다: `foundation-deploy.sh` 8단계(`foundation-release.sh datahub`)가
렌더링한 설정 해시가 실행 중 컨테이너와 다른 서비스만 `up -d` 로 다시 만든다(의존 순서는 compose 가 지킨다:
GMS 가 바뀌면 `system-update` 가 먼저 돈다). 바뀐 것이 없으면 아무것도 건드리지 않는다. sudo 로 손수 `up -d` 할 일이 없다.
