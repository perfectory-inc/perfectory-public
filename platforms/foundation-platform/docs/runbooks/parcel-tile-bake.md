---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-12-18
---

# 필지 타일 전국 굽기 — 레이크하우스 오븐 런북

[루트 ADR-0133](../../../../docs/adr/0133-parcel-tiles-are-rebaked-nationally-from-the-lakehouse.md) §7과
[루트 ADR-0194](../../../../docs/adr/0194-retire-the-five-postgres-copies-that-r2-already-holds.md) 5번의 운영 절차다.
필지 지도 타일을 PostGIS 왕복 없이 레이크하우스(R2·Iceberg)에서 전국으로 다시 굽는다.

| 무엇 | 정본 |
| --- | --- |
| 굽는 판(edition) | `infra/lakehouse/contracts/vworld-parcel-source-objects.json` 의 `served_edition` (승격 원장 `promotions` 의 마지막 항목, [VWorld 판 런북](./vworld-parcel-editions.md) 3a 절) |
| 굽기 순서 | 발행기의 `parcel_tile_bake` 코드(`services/foundation-outbox-publisher/src/main.rs`) |
| 실행 | AWS 레인 `parcel_tile_bake`: 자산 넷(`orchestration/foundation_dagster/tile_lane.py`)의 run 이 명령 `run-tile-step` 으로 제 단계(`FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE_STEP`)를 한다(`config/aws-platform.contract.json`, 루트 ADR-0618 §2) |
| 컨테이너 이미지·메모리 상한·작업 디스크 | `config/tile-bake-containers.contract.json` (작업 루트 `work_disk.production_root`) |
| 동등성 표본 | `config/tile-equivalence.contract.json` (ADR-0133 §4, ADR-0135) |
| 작업 폴더 | 그 레인의 `WORK_ROOT`(`config/aws-platform.contract.json` 의 `parcel_tile_bake`) |

## 1. 한 번의 실행

1. 입력 관측 자산이 서빙 머리의 시도 상태를 본다. 바뀐 시도가 없으면 굽지 않는다.
2. (선반) 대조 관문(ADR-0113 §7)은 루트 ADR-0645 §8 로 선반에 올라 돌지 않는다. 되살리려면 그 제거 PR 을 되돌린다.
3. `parcel_boundary_served_gold.py` 가 `gold.parcel_boundary_served` 를 커밋하고 v2 조각을 쓴다.
4. `bake-lakehouse-tiles` 가 GDAL·tippecanoe 로 굽고, 관문(최대 줌 feature id 전수)과 첫 판 동등성 관문을
   통과하면 R2 에 create-only 로 올리고 승격한다. 승격 전 실패는 서비스에 아무것도 바꾸지 않는다.
   필지는 시도마다 따로 굽는다(루트 ADR-0316, 계약 `partition_by_feature_id_prefix`). 행·굽기 입력이 그대로인
   시도는 `<WORK_ROOT>/parcels-partitions/<시도>/<내용 해시>.pmtiles` 를 다시 쓰고, 바뀐 시도만 GDAL·tippecanoe 를
   돌린 뒤 시도 판을 합쳐 전국 판을 만든다(발행기 안의 합치기, 루트 ADR-0613; tile-join 은 돌지 않는다). 저널 줄 `lakehouse-tile-bake-partitions` 에 구운 시도와 재사용 수가 있다.
   모든 시도가 캐시에 차면 합치기는 다음 run 에서 혼자 돌고(`remaining=tile-join` — 단계의 이름이다), 합친 판은
   `parcels-partitions/joined/` 에 create-only 로 남는다. 그다음 run 이 관문·업로드·승격을 한다(root ADR-0576). 저널 줄
   `lakehouse-tile-bake-joined` 에 합치기 초(`seconds=`) 또는 재사용(`reused=`)이 있다.
   합치기 run 의 합치기는 도구 1회 상한이 아니라 계약 `tile_join_run_budget_seconds`(run 시작부터 6300초)에
   묶인다. 그 안에 못 끝나면 `the partition merge exceeded its time bound` 로 실패하고 합친 판은 남지 않는다. 끝나면 저널 줄
   `lakehouse-tile-bake-joined … tiles= copied= merged= seconds=` 가 걸린 시간과 풀어 합친 타일 수를 낸다.
   이 폴더는 쌓기만 하며 지우지 않는다(판마다 바뀐 시도 몫만 늘어난다).
5. 필지는 4단계 앞에서 먼저 **패치**를 시도한다(루트 ADR-0323, 계약 `vector_tile_gateway.patches`).
   - 핸드오프를 한 번 읽어 feature 색인(id·내용 해시·상자)을 만든다.
   - 서빙 중인 스냅숏의 색인 `<WORK_ROOT>/parcels-feature-index/<스냅숏>.<입력 해시>.idx` 와 비교해 더러운 타일을 낸다.
   - 그 이웃만 같은 GDAL·tippecanoe 로 굽고, 누적 패치 `…/parcels-<release>.patch-<n>.pmtiles` 를 create-only 로 올린다.
   - 그 뒤 Catalog 에 발행 한 줄(`catalog.vector_tile_patch`)을 쌓고, 그것을 고른 runtime manifest 를 CAS 로 승격한다(루트 ADR-0650).
     활성 release 와 serving generation 은 그대로이고, 클라이언트의 타일 URL 만 `…/parcels-<release>/p<n>/{z}/{x}/{y}` 로 옮긴다.
     되돌리기는 이전 발행을 고른 manifest 로 승격하는 것이다(행은 지우지 않는다).
   - 저널 줄은 `lakehouse-tile-bake-patch-plan`(바뀐 수·더러운 타일·한도), `-patch-neighbourhood`, `-patch-gate`,
     `-patch-ok` 다.
   - 색인이 없거나, 굽기 입력이 바뀌었거나, 누적 패치가 기본판 타일의 5% 를 넘으면 `-patch-skipped reason=…` 을
     남기고 4단계(전량, 새 기본판)로 간다. 색인 폴더도 쌓기만 한다(판마다 약 1.6GB).

PostGIS 는 읽지도 쓰지도 않는다. 마지막 줄은 승격했으면 `foundation-job-outcome changed`, 아니면 `unchanged` 다.

## 2. 켜기

AWS 레인 `parcel_tile_bake` 는 멈춘 채 등록됐다: 지도 편집 접기 전환이 편집 원장을 옮길 때까지다(코디네이터 2026-12-09,
`config/aws-platform.contract.json` 의 그 레인 설명). 켜는 PR 이 멈춤을 풀고 모든 시도를 한 번 굽는다. 호스트 시절의 예행
(`by-pnu-pack-operator.sh parcel-tiles rehearse`)은 데이터 호스트와 함께 은퇴했다(루트 ADR-0659).

## 3. 되돌리기

승격 전 실패는 되돌릴 것이 없다. build 가 `failed` 로 남고 활성 판은 그대로다.

패치(1절 5단계)는 manifest 를 이전 내용으로 되돌리면 된다(ADR-0323 §5). 이전 패치 객체는 R2 에 그대로 있다.
순서는 다음과 같다.

1. 먼저 `parcel_tile_bake` 를 멈춘다. 멈추지 않으면 다음 실행이 같은 Gold 로 같은 패치를 다시 낸다.
2. manifest 를 되돌린다.
3. 다음 발행은 이미 객체가 있는 세대 번호를 건너뛴다.

승격 뒤에는 **이전 판을 다시 승격하는 명령이 없다**(`readdress-static-release` 는 활성 판의 바이트만 새 주소로
옮긴다). 이전 판의 PMTiles 객체는 R2 에 create-only 로 남아 있다. 틀린 판은 앞으로 고친다. 원인(Silver·서빙본)을
고친 뒤 다시 굽는다. 그래서 첫 승격은 1절의 관문을 모두 통과한 뒤에만 한다.

## 4. 실측

2026-10-13 운영 서버(release 1d7bcd4e)에서 판 202606 전국(39,861,511필지)을 단계별로 쟀다(ADR-0133 §7,
ADR-0194 5.2). 승격은 하지 않았다. 대조 관문이 판을 거부했고(아래), 오븐의 GDAL·tippecanoe 단계는 DB·R2 없이 같은
이미지·상한·인자로 따로 돌렸다. 같은 디스크(`/data`, HDD)에서 동등성 증명의 PostGIS 정렬 스캔이 함께 돌아, 시간은
경합 상태의 상한이다.

| 단계 | 시간 | 최대 메모리(상한) | `/data` 최대 |
| --- | --- | --- | --- |
| 대조 관문 `parcel_matching_gate.py` (`local[8]`, `--no-registry`; 지금은 선반, 루트 ADR-0645 §8) | 13.5분 | — | — |
| 서빙본 `parcel_boundary_served_gold.py` (`local[8]`, driver 16g) | 59분(Spark 41분 + 조각 해시 검증) | — | 조각 64개 25.0GB |
| GDAL `ogr2ogr -makevalid` | 60분 | 199MiB (4g) | 43.7GB (CSV 21.3 + GeoJSONSeq 22.3) |
| tippecanoe v2.79.0, z14–16 | 109분 | 5.42GiB (8g) | 33.7GB (GeoJSONSeq + 판) |
| 결과 판 | — | — | 5.55GB (PostGIS판 5.37GB) |

- 합계는 약 4시간이다. ADR-0133 §7의 예산 360분 안이지만 유닛 한계 160분(스파크 풀 굶김 한계)은 넘는다. 그래서 이
  작업을 켜기 전에 풀 결정(ADR-0138)을 다시 연다. 예: Spark 두 단계만 spark 풀에 두고, 굽기는 별도 작업으로 나눈다.
- 작업 디스크: 핸드오프 25.0GB에 대해 최대 43.7GB였다(1.75배, 핸드오프 포함 2.75배). 시도 조각으로 굽는 지금은 한 조각의
  GeoJSONSeq 만 함께 있다: 2026-11-13·19 조각을 구운 세 run 의 `/data` 정점이 25.0–27.3GB(1.09배 이하), 합치기만 한 run 이
  10.1–14.5GB 였다. 계약의 배수는 이 둘에서 2 다(루트 ADR-0611; 8 은 처음 추정이었고 11-23 에 27GB 쓸 굽기를 134GB 남은
  디스크에서 거부했다). 굽기는 unit 잠금을 쥐고 앞선 run 이 남긴 작업 폴더를 먼저 지우고, 반쪽마다 상태 파일이 이름 대지 않는
  run 의 `served/` 를 지운다(로그·요약·판정은 남는다).
- 대조 관문은 202606을 거부했다. 공식 목록(2026-10-04)에 없는 법정동이 6,483,504필지, 읍면동 경계가 없는 필지가
  6,460,785필지다(2026-07 개편 지역). 202609는 22,740 + 2필지다. ADR-0133 §5에 따라 이 판으로는 굽지 않는다.
- 대조 관문은 이제 발행기 안 DuckDB 다(루트 ADR-0600). 2026-11-21 202609 전국(39,876,546필지, 등록부 검사 포함, 2
  스레드·2GiB): 시도마다 23–230초, 모은 id 묶기 678초, 합계 1,895초, 정점 1,475MiB. 판정은 같은 입력의 Spark 판정
  (2026-11-20 운영 연습, 2,584초)과 바이트까지 같았다.

## 5. 지도 타일 신선도 경보

[루트 ADR-0522](../../../../docs/adr/0522-every-served-lane-and-tile-layer-of-the-lane-index-is-held-to-the-freshness-budget-even-when-nothing-else-measures-it.md)
의 경보(`FoundationTileUnitBehind`·`NotServed`·`Unmeasured`)는 호스트의 자산 조정기가 쟀고, 데이터 호스트와 함께 은퇴했다
([루트 ADR-0659](../../../../docs/adr/0659-decisions-voided-by-the-host-retirement-and-the-removal-of-airflow-datahub-kafka-and-trino.md)).
타일 레인의 실패는 Dagster 의 그 run 이 알린다.
