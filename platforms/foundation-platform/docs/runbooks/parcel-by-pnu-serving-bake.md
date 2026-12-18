---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-12-18
---

# 필지 by-PNU R2 서빙 — 굽기·발행·검증 런북

루트 ADR-0096 레인의 운영 절차다. 굽기는 AWS Dagster 레인 `by_pnu_<레인>_bake` 가 돌린다(루트
[ADR-0616](../../../../docs/adr/0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md)).
코드 정본은 네 곳이다:

- Gold: AWS 판 표 `gold.parcel_profile`(`gold_parcel_panel_versions_build`)
- 레인 한 번의 실행: `services/foundation-outbox-publisher/src/by_pnu_bake_lane.rs` 의 `run-by-pnu-bake`
  (무엇을 굽고 언제 발행하는지는 `by_pnu_bake_lane/plan.rs`)
- 레인 목록·명령·쓰기 경로·멈춤: `config/aws-platform.contract.json` `.dagster` 의 `by_pnu_<레인>_bake`
- 서빙 Worker: `services/foundation-by-pnu-gateway` 의 필지 레인(`wrangler.parcel.jsonc`, 루트 ADR-0160; 경로·캐시·CORS 의 정의는
  `config/r2-connections.contract.json` 의 `parcel_by_pnu_gateway`)

객체에서 묶음 파일로의 레인 전환 절차는 [건물 전환 런북](./building-section-pack-cutover.md)과
[필지 전환 런북](./parcel-section-pack-cutover.md)이 소유한다.

## 0. 전제

- 사람이 레인을 돌리는 길은 Dagster UI 하나다([AWS 플랫폼 런북](./aws-platform.md) "Dagster 의 UI 열기"). 실행에 붙이는
  태그는 8절.
- 레인을 멈추는 스위치는 계약의 `paused`(와 `paused_reason`) 하나다. 손으로 센서를 끄면 경보가 드리프트로 울린다
  (`orchestration/foundation_dagster/alerts.py`).
- 자격증명은 레인마다 짧게 발급된다(루트 [ADR-0623](../../../../docs/adr/0623-an-aws-job-starts-by-condition-reaches-the-lakehouse-through-short-credentials-vended-per-lane-and-has-no-time-number-of-its-own.md)).
  값은 절대 출력하지 않는다. 존재 여부(SET/MISSING)만 말한다.

## 1. gold.parcel_panel 은 더 만들지 않는다

호스트 Spark 생산 잡(`parcel_panel_silver_to_gold.py`)은 2026-12-17 지웠다. 같은 칸은 AWS 의 판 표
`gold.parcel_profile` 이 짓는다(Dagster 레인 `gold_parcel_panel_versions_build`, 발행기 안의 DuckDB,
루트 ADR-0564). R2 에 남은 `gold.parcel_panel` 은 필지 레인의 첫 AWS 굽기(넘겨받기)가 한 번 읽고 함께 빠진다
(루트 ADR-0564 §6-5).

## 2. R2 굽기

레인 명령 `run-by-pnu-bake` 가 같은 발행기의 명령들을 차례로 자식으로 돌린다: 서빙 상태
(`show-<레인>-by-pnu-serving-state`) → 변경 집합(`export-gold-versions-change-set`) → PNU 앞자리 샤드별 묶음 굽기
(`export-<레인>-by-pnu-section-packs`, 재시도·쪼개기 포함) → 발행(`publish-<레인>-by-pnu-section-packs`) → 밀려난 세대 은퇴
(`retire-<레인>-superseded-pack-generations`). Dagster 에 보고하는 것은 이 명령 하나다.

- 굽기는 **create-only** 다. 끊긴 실행이 남긴 진행·샤드 계획·샤드 요약은 레인의 상태 폴더에 있고, 레인이 실행마다
  상태 객체로 저장한다 — 다음 실행이 이어 굽는다.
- 객체 레인 시절의 단독 명령 `export-parcel-by-pnu-serving` / `publish-parcel-by-pnu-serving-manifest` 는 남아 있지만,
  필지·건물 레인은 계약상 묶음 전용(`pack_only`)이라 서빙에 쓰이지 않는다.

## 3. manifest 발행

발행 로그의 `base_generation`·`reflected_gold_iceberg_snapshot_id`·`object_count` 가 굽기 요약과
일치해야 한다.

manifest 는 v2 다([루트 ADR-0141](../../../../docs/adr/0141-by-pnu-serving-publishes-changed-documents-as-patch-generations.md) 4절):
기본 세대(`base_generation`·`base_object_count`·`document_schema_version`), 패치 목록(`patches`, 최신이 앞,
항목마다 `generation`·`gold_iceberg_snapshot_id`·`upserted`·`deleted`·`prefixes`), 마지막으로 반영한 Gold 스냅숏
(`reflected_gold_iceberg_snapshot_id`), 응답 가능한 PNU 수(`object_count`). 게이트웨이는 v1 manifest 를 패치 없는
v2 로 읽는다.

- **발행마다 바뀌기 전 manifest 를 남긴다.** `{root}/manifest-history/{발행시각}-{sha256}.json` 에 create-only 로
  쓴 뒤에 manifest 를 바꾼다. 되돌리기는 7절.
- **배포 순서: 게이트웨이 먼저.** 옛 Worker 는 `schema_version: 2` 를 못 읽어 전부 503 이 된다. 그래서 발행 명령은
  레인의 첫 v2 manifest 를 쓰기 전에 공개 호스트의 `request_path.capabilities`(예: `/parcels/by-pnu/_capabilities`)를
  묻고, 응답의 `manifest_schema_versions` 에 2 가 없으면 manifest 를 그대로 두고 거부한다.
- 같은 세대 제자리 덮어쓰기(`ALLOW_OVERWRITE`)와 같은 세대 재지정(`ALLOW_REPOINT`)은 없어졌다. 환경에 남아 있으면
  익스포터와 발행 명령이 값과 무관하게 거부한다. 바뀐 문서는 패치 세대로 간다(8절).


## 4. Cloudflare

Worker 배포는 릴리스가 한다: `scripts/deploy/worker_autodeploy.py`(cloudflare-apply.yml 의 workers 잡, 루트 ADR-0175·0637).
입력이 바뀐 Worker 만 올리고, 미리보기 → 운영 순으로 옮긴 뒤 엣지 탐침으로 연기 시험을 하며, 실패하면 직전 판으로
되돌린다. 손으로 `wrangler deploy` 하지 않는다.

- R2 비공개 확인(읽기만): `wrangler r2 bucket dev-url get <bucket>` 이 disabled, `domain list` 가 비어 있어야 한다.
- zone 설정 조회(url_normalization 등)는 wrangler OAuth 스코프 밖이다 — 정규화는 행동으로
  검증한다: 닷세그먼트를 넣은 GET 이 200 이면 정규화가 살아 있다.

## 5. HTTP 검증 (엣지)

| 검사 | 기대 |
|---|---|
| `GET /parcels/by-pnu/{pnu}` | 200, 두 번째부터 `X-Cache: Hit from cloudfront`(공개 이름은 서울 앞문 뒤, 루트 ADR-0461) |
| 비정규 PNU·다른 경로 | 404 |
| POST | 405 |
| 미허용 Origin | 403 |
| `If-None-Match` 재요청 | 304 |

지연 실측(2026-09-09, 무료 플랜): PoP 가 LAX 로 잡혀 캐시 HIT TTFB ~0.47s(그중 TLS ~0.30s,
연결 재사용 시 ~0.17s). 원인은 Free 존의 주소 대역이었고, 2026-11-10 부터 공개 이름은 서울 CloudFront 앞문이 받는다
(루트 ADR-0461·0470, [전달 계층](../../../../docs/architecture/edge-delivery.md)).

## 6. 값 대조 (postgres 와 전 필드)

표본 필지들의 엣지 JSON 과 postgres `catalog.parcel_*` 행을 섹션별로 대조한다. 실증에서는
7섹션(zonings·price·characteristics·forest_ledger·transfer_history·land_rights·
land_right_total) × 3필지 = 21검사 전부 일치했다. 대조는 양쪽 공통 필드의 다중집합 비교로
하고, 명칭 차이는 매핑한다(엣지 `history_seq` ↔ pg `transfer_history_seq`).

함정: R2 응답 JSON 파일은 반드시 `encoding='utf-8'` 로 열 것 — Windows 기본 cp949 가
한글 필드에서 죽는다.

## 7. 실패 시

- Worker 가 503: manifest 부재·비파싱이다. 3절 발행 상태부터 본다(설계된 전면 거부).
- 굽기 중단: 다음 실행이 같은 세대로 이어 굽는다(2절의 create-only 재사용).
- 되돌리기 전에는 **반드시 레인을 먼저 멈춘다**: 계약에서 그 레인을 `paused: true`(이유 포함)로 바꾼 변경을 배포한다.
  되돌리면 manifest 의 반영 스냅숏도 되돌아가므로, 멈추지 않으면 다음 실행이 같은 Gold 에서 같은 변경 집합을 다시
  계산해 되돌린 변경을 새 패치로 다시 발행한다. Gold 를 고치거나 원인을 해소한 뒤에 다시 켠다.
- 패치 되돌리기([루트 ADR-0141](../../../../docs/adr/0141-by-pnu-serving-publishes-changed-documents-as-patch-generations.md) 4절):
  발행 명령을 `..._CONFIRM_PUBLISH=true ..._ROLLBACK_TO_MANIFEST_KEY=<manifest-history 키>` 로 돌린다. 그 기록이
  같은 기본 세대이고 그 패치 목록이 지금 목록의 뒤쪽 일부(최신 패치 몇 개를 뺀 것)일 때만 받는다. 패치 객체는
  지우지 않으므로 앞으로 다시 가는 것도 같은 명령이다.
  - 되돌린 패치 번호는 버킷에 객체가 남아 있어 다시 쓰이지 않는다: 발행 명령이 객체를 가진 모든 패치 디렉터리보다
    큰 번호만 받는다.
  - manifest 쓰기는 발행이 처음 읽은 판 위에서만 된다(R2 `If-Match`). 그 사이 다른 발행이 manifest 를 옮겼으면
    "changed while this publish ran" 으로 거부되고 아무것도 쓰지 않는다 — 지금 판을 보고 다시 판단한다.
- 묶음 세대 되돌리기([루트 ADR-0274](../../../../docs/adr/0274-the-by-pnu-bake-does-only-the-work-a-change-needs.md) 5절):
  묶음을 서빙하는 레인의 되돌리기 수단은 직전 묶음 상태다: 직전 묶음 세대, 그것이 없으면(레인이
  세대 하나뿐일 때) 서빙 세대에서 최신 묶음 패치를 뺀 상태. per-PNU 객체는 묶음 굽기가 갱신하지
  않으므로 되돌리기 수단이 아니다(낡은 문서를 오류 없이 낸다). 필지·건물 레인은 계약상 묶음 전용(`pack_only`)이라
  Worker 는 객체를 읽지 않고(묶음 없는 manifest 는 503), 발행기는 `section_packs` 가 없는 기록으로의 되돌리기를
  거부한다.
  1. 리허설(아무것도 옮기지 않음): 발행 명령에 `..._ROLLBACK_DRY_RUN=true` 를 더하면 직전 묶음 상태를 찾아 검사하고
     쓸 manifest 를 출력만 한다. 그 상태가 온전히 서빙되는지는 레인 모니터를 `MONITOR_HISTORY_STATE=<기록 이름>` 으로
     미리보기 주소에서 돌려 확인한다(`?packs=h<기록 이름>`; 운영 주소는 이 매개변수에 404 로 답한다).
  2. 실행: 발행 명령을 `..._CONFIRM_PUBLISH=true ..._ROLLBACK_TO_PREVIOUS_PACK_STATE=true` 로 돌린다(특정 기록은
     `..._ROLLBACK_TO_MANIFEST_KEY`). 직전 세대가 이미 지워졌으면(서빙 시작 7일 뒤, 루트 ADR-0242) 거부한다 — 그때의
     되돌리기는 Gold 에서 다시 굽는 것이다.
- 기본 세대 복구: 기본 세대는 앞으로만 간다. 과거 기본 세대로 되돌리는 명령은 없다. 기존 객체를 보존하고,
  검증된 과거 내용을 더 높은 새 세대로 준비·검증·발행하는 복구 경로를 먼저 리허설한다.
  이 런북은 그 복구 리허설이 완료됐다는 증거가 아니다.
- Gold 복구: 기존 표의 스키마와 Iceberg 스냅샷을 먼저 보존한다. 생산자는 스키마 추가 후
  직접 덮어쓰기와 재조회 검증을 수행하므로, `--validate-only`만으로 실제 쓰기·복구까지
  검증됐다고 표시하지 않는다. `row_digest`가 없는 과거 판은 일일 변경분 비교의 기준으로
  사용할 수 없으며, 새 계약으로 전체 굽기를 검증한 기준 판이 먼저 필요하다.

## 8. 굽기 레인 (필지·건물·종류 레인 공통)

| 무엇 | 정본 |
| --- | --- |
| 레인 목록·명령·크기·쓰기 경로·멈춤 | `config/aws-platform.contract.json` `.dagster` 의 `by_pnu_<레인>_bake` (명령 `run-by-pnu-bake`, `LANE`) |
| 한 번의 실행 | `by_pnu_bake_lane.rs` (2절의 단계) |
| 굽기 방법을 고르는 규칙 | `by_pnu_bake_lane/plan.rs` |
| 할 일이 있는지 | `foundation-outbox-publisher show-<레인>-by-pnu-serving-state` (읽기 전용) |
| 굽는 Gold 를 누가 만드는지 | AWS 레인 `gold_*_versions_build` — 입력이 바뀌면 굽기 전에 판 표를 다시 짓는다(루트 ADR-0564) |

사람이 시작하는 실행(Dagster UI)은 태그로 레인에 값을 준다(`orchestration/foundation_dagster/collect_lane.py` 의 `attended_environment`):

| 태그 | 레인이 받는 값 | 뜻 |
| --- | --- | --- |
| `perfectory-platform/full-bake-reason` | `..._FORCE_FULL_REASON` | 이유를 적은 전량 굽기(재기준) |
| `perfectory-platform/bake-prefixes` | `..._PREFIXES` | 새 세대의 그 앞자리 샤드만 먼저 굽고 발행하지 않는다. 다음 실행이 나머지를 같은 세대에 굽고 발행한다 |

실행을 시도 하나로 좁히는 것은 태그가 아니라 실행 설정이다(`ops.<레인>.config.sido` → `..._SIDO`, `sido_partitions.RunScope`; 사장 2026-12-17: 1월까지 사람이 돌리는 AWS 실행은 시도 하나). 시도로 나뉜 레인은 그 시도 파티션을 돌린다.

한 번의 실행이 지키는 것:

- 샤드마다 굽기 대상 스냅숏을 `EXPECTED_GOLD_ICEBERG_SNAPSHOT_ID` 로 넘기므로, 굽는 중 Gold 가 바뀌면 다음 샤드가
  스캔 전에 거부한다. 새 세대의 샤드는 `FRESH_GENERATION` 으로 돌며, 범위에 이미 객체가 있으면 거부한다.
- 모든 샤드가 같은 스냅숏·같은 세대이고 개수 합이 맞을 때만 발행한다(`plan::complete`). 하나라도 어긋나면 발행하지
  않고 실패한다 — 2026-09-10 에 495만 개가 모자란 굽기가 조용히 끝났던 일을 막는 자리다.
- 넘겨받기(서빙 상태가 다른 Gold 표에서 구워짐)의 첫 실행은 계약의 `by_pnu_serving_patches.takeover_first_sido` 시도
  하나만 굽고 발행하지 않는다. 그다음 실행이 나머지를 같은 세대에 굽고 통째로 발행한다(W129).
- 긴 전량 굽기는 고정한 스냅숏에서 끝내고, 다음 실행이 그 뒤 변경분을 패치로 올린다(루트
  [ADR-0310](../../../../docs/adr/0310-a-long-bake-finishes-at-its-pin-then-patches-forward.md), 로그 `finishing the full bake
  pinned to Gold snapshot ...`). 고정 스냅숏이 만료됐거나, 끝난 샤드의 문서 스키마가 지금과 다르거나, 완료 검사에서
  거부된 세대(`refused_incomplete`)면 이어 굽지 않고 그 위 세대로 현재 스냅숏을 굽는다. 남은 세대는 append-only
  원칙상 예약 작업이 지우지 않는다.

### 굽기 방법 ([루트 ADR-0141](../../../../docs/adr/0141-by-pnu-serving-publishes-changed-documents-as-patch-generations.md), [ADR-0274](../../../../docs/adr/0274-the-by-pnu-bake-does-only-the-work-a-change-needs.md))

한도는 `config/r2-connections.contract.json` 의 `by_pnu_serving_patches` 하나가 정본이다(`max_patches`,
`max_cumulative_change_ratio`, `max_delta_fraction`, `pnu_prefix_length` — 값은 그 파일에서 읽는다). 레인은 상태
명령이 옮겨 준 값을 읽는다.

`max_patches` 와 `pnu_prefix_length` 는 **새로 쓰는** manifest 에만 걸린다. 읽는 쪽(gateway Worker, 발행 명령,
상태 명령)은 같은 블록의 고정 상한 `manifest_patch_ceiling` 과 manifest 가 스스로 적은 `pnu_prefix_length` 만 본다.
`manifest_patch_ceiling` 은 조정값이 아니며 낮추지 않는다(낮추면 그보다 긴 manifest 가 503 이 된다).

| 경우 (`plan.rs` 의 순서) | 방법 |
| --- | --- |
| 고정 스냅숏으로 덜 끝난 전량 굽기가 있음 | 전량(이어 굽기, ADR-0310) |
| 서빙 묶음의 형식이 계약과 다름 | 전량 |
| 넘겨받기(서빙 상태의 Gold 표 ≠ 레인의 Gold 표) | 전량(위 첫 시도 규칙) |
| 사람 실행의 `full-bake-reason` 태그 | 전량 |
| 익스포터의 문서 스키마가 기본 세대와 호환되지 않음(필드 추가만이면 변경 집합이 정한다, 루트 ADR-0320) | 전량 |
| 기본 세대가 이미 `max_patches` 개 이상의 패치를 지님 | 전량(압축) |
| 변경 집합 `explained_full`: `max_delta_fraction` 초과, 기록이 설명함(코드 판·문서 판·입력 스냅숏 중 하나가 움직임, 계약 `over_max_delta_fraction`) | 전량(루트 ADR-0346) |
| 변경 집합 `not_a_delta`: 초과, 설명 없음 | **거부**, 발행 없음 — Gold 를 확인한 뒤 `full-bake-reason` 태그로 사람이 돌린다 |
| 변경 집합 `comparison_gone`(로그 `no_comparison_snapshot`): 반영 스냅숏이 Gold 에 없음 | **거부**, 발행 없음 — "변경 없음"이 아니다. 재기준은 `full-bake-reason` 태그 |
| 변경 없음 | `reflected_gold_iceberg_snapshot_id` 만 옮기는 발행(reflect) |
| 누적 변경(기존 패치 + 이번) > `max_cumulative_change_ratio` × 기본 세대 문서 수 | 전량(압축) |
| 그 밖 | 패치 |

- 변경이 없는 날 빈 패치를 쓰지 않는 이유: 빈 패치로 `max_patches` 를 채우면 조용한 일주일이 전량 굽기로 끝난다.
- 삭제 PNU 는 툼스톤(`{"deleted": true, ...}`, 계약의 `tombstone_max_bytes` 이하)이 된다.

### 반영 스냅숏 고정

모든 발행은 manifest 가 반영하는 Gold 스냅숏에 Iceberg 태그 `served-<unit>-<발행시각>-<스냅숏>-<발행 id>` 를 단다.
발행 id 는 발행마다 새로 만드는 UUID v7 이라, 같은 스냅숏을 같은 초에 두 번 발행해도 이름이 겹치지 않는다. manifest
는 자기 태그를 `reflected_gold_snapshot_tag` 에 적는다(루트 ADR-0146).

- 새 manifest 가 살아난 뒤, **지금 살아 있는 manifest 가 적은 태그보다 오래된** 같은 레인의 태그만 푼다. 더 새 태그는
  아직 manifest 를 쓰지 않은 다른 발행의 것이라 남긴다.
- manifest 쓰기가 실패하면 manifest 를 다시 읽는다. 실제로는 써졌으면(응답만 잃음) 태그를 남기고 발행을 성공으로
  끝낸다. 비교 교환에서 졌다고 확인됐고 살아 있는 manifest 가 이 스냅숏을 반영하지 않을 때만 새 태그를 푼다. 그 밖의
  애매한 경우는 태그를 남긴다(스냅숏을 다음 발행까지 더 살려 둘 뿐이다).
- 태그를 달 수 없으면 발행은 거부된다(되돌리기만 경고 후 진행). 태그는 Iceberg 표 커밋이라 카탈로그 **쓰기** 권한이
  필요하다. 읽기 전용 토큰이면 발행은 manifest 를 움직이기 전에 `needs a token with catalog write permission` 으로 거부된다.

태그 확인(읽기 전용): 카탈로그 `loadTable` 응답의 `metadata.refs` 에 `served-parcel-by-pnu-…` 가 살아 있는 manifest 의
`reflected_gold_snapshot_tag` 와 같은 이름으로 있어야 한다.

## 9. 서빙 신선도 경보

[루트 ADR-0306](../../../../docs/adr/0306-a-by-pnu-lane-alerts-when-what-it-serves-is-older-than-its-freshness-budget.md),
[루트 ADR-0444](../../../../docs/adr/0444-a-by-pnu-lane-is-stale-when-it-is-behind-its-inputs-not-when-its-manifest-is-old.md).
레인은 manifest 가 오래돼서가 아니라 **입력보다 뒤처졌을 때** 낡은 것이다. AWS 에서 이것은 Dagster 경보 센서
(`orchestration/foundation_dagster/alerts.py`)가 Slack 으로 보낸다:

- `Lane is behind its inputs` — 굽기 레인의 입력(Gold 판) 데이터 판이 마지막 굽기가 읽은 판을 지났는데 하루 동안
  따라잡지 못했다(Dagster 의 "Unsynced").
- `Lane failed` — 다시 시작할 것이 없는 실패. 레인 하나에 사건 하나, 그 레인이 성공하면 `Lane recovered` 한 줄.

엣지 쪽은 `scripts/ops/by-pnu-edge-probe.py` 가 사용자처럼 GET 두 번으로 읽고, 계약
`by_pnu_section_packs.freshness_budget_hours` 로 신선도를 본다(루트 ADR-0327).

**뜻**: 사용자가 받는 문서가, 이미 들어온 입력 변경을 그 시간 동안 반영하지 못했다. 실행이 성공·`nothing to do` 라고
말해도 같다 — 2026-10-16~28 에 모든 레인이 10~12일 묵은 manifest 를 서빙하는 동안 작업 상태와 서빙 검사가 모두
초록이었다. 반대로 원천이 새 판을 내지 않은 레인(연간·월간 원천)은 manifest 가 아무리 오래돼도 울리지 않는다.

처음 볼 것:

1. **레인 실행 기록** — Dagster UI 에서 `by_pnu_<레인>_bake` 의 최근 실행과 그 로그의 결정 줄(방법과 이유). `nothing
   to do` 이면 Gold 가 안 움직인 것이다 → 그 Gold 레인(`gold_*_versions_build`)을 본다. 거부(`not_a_delta`,
   `no_comparison_snapshot`)면 8절 표.
2. **멈춤** — 계약에서 그 레인이 `paused` 인지(이유는 `paused_reason`).
3. **AWS 읽기** — 운영 상태는 선언된 운영 검사(`orchestration/foundation_dagster/prod_check.py`, 루트 ADR-0648)로 읽는다.

전량 굽기(새 세대)는 오래 걸릴 수 있고 그동안 서빙은 이전 발행 그대로다. 그 사이 경보는 사실이다 — 굽기가
발행으로 끝나면 레인이 따라잡고 `Lane recovered` 가 온다.
