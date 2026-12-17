---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-12-18
---

# VWorld 연속지적도 판 — 확인·수집·수락·Silver 적재 런북

[루트 ADR-0148](../../../../docs/adr/0148-cadastral-parcel-editions-are-held-side-by-side.md) 의 운영 절차다.
VWorld 연속지적도(MK/30563)는 판(provider edition, `YYYYMM`)마다 전국을 다시 낸다. 판은 원천 계약에 하나씩
적고, `silver.parcel_boundary` 에 판마다 제 `source_snapshot_id` 로 나란히 쌓는다. 지도와 카탈로그는 계약의
`served_edition` 하나만 읽는다. 법정동 짝 맞추기의 지번 단계(ADR-0144 §3.2)는 폐지된 동마다 그 날짜를 감싸는 판
둘을 읽는다.

| 무엇 | 정본 |
| --- | --- |
| 판과 그 객체·추출일·핸드오프 자리, 지도가 쓰는 판 | `infra/lakehouse/contracts/vworld-parcel-source-objects.json` (`editions`, `served_edition`) |
| 판에서 파생되는 것(`source_snapshot_id`, `valid_from_utc`, 핸드오프 키, 짝 맞추기의 판 쌍) | `infra/lakehouse/spark/jobs/vworld_parcel_editions.py` (셸은 이 명령으로만 계약을 읽는다) |
| 매일 확인·수집 작업 | AWS 레인만(`aws_jobs`, 호스트 유닛 없음; root ADR-0623 덧붙임 2026-12-02): 레인 `vworld_parcel_edition`, 명령 `collect-vworld-parcel-edition`(계획·목록·받기와 계약 규칙의 판 받아들이기) |
| 작업 기록 | Dagster 의 자산 `collect/vworld_parcel_edition` run 로그, 수집기 상태는 레인의 R2 상태 객체(`config/aws-platform.contract.json` 의 `collect.state_reason`) |
| Silver 적재 | AWS 레인 `parcel_boundaries_silver`(발행기 `run-parcel-boundaries-silver`, root ADR-0631·ADR-0635) |

## 1. 끝에서 끝까지

```text
vworld_parcel_edition (AWS 레인, 매일)
  1. 확인   plan → inventory (필지 데이터셋 하나) → provider-edition
            계약이 가진 판이면 "provider=<판> held" 를 남기고 끝
  2. 수집   새 판이면 그 판에서 바로 내려받는 파일 전부 → Bronze
            제공자 갱신일이 같은 파일은 다시 받지 않는다(같은 파일 번호를 판마다 다시 쓰므로 번호로 가리지 않는다)
  3. 수락   ZIP 마다 중앙 디렉터리를 범위 요청으로 읽어 항목을 만들고, 아래 3 절의 검사를 통과하면 수락 객체 하나
parcel_boundaries_silver (AWS 레인)
  4. 적재   계약과 수락된 판에서 표에 행이 없는 (판, 시도)를 싣는다(4 절)
lineage_stewardship (AWS 레인)
  5. 짝     그 판을 짝 맞추기의 지번 근거로 읽는다(판 쌍은 계약이 정한다, 5 절)
```

서빙판을 옮기는 것(3a 절)만 사람의 커밋이다.

## 2. 켜기

2026-10-16 감독 실행(`provider=202610 held`) 뒤 켰다. 수집은 AWS 레인뿐이다. V-World 로그인
(슬롯 `perfectory-platform/source/vworld-dataset-login`, [AWS 플랫폼 런북](./aws-platform.md))이 놓일 때까지 레인은 묻지 않는다.

## 3. 새 판을 계약에 넣기

**AWS 레인(2026-12-02, W101c)에서는 이 절의 손 걸음이 없다.** 레인 `vworld_parcel_edition`
(`collect-vworld-parcel-edition`)은 아래 검사를 Rust(`vworld_parcel_editions::propose`)로 하고, 통과하면 그 항목을
`control/parcel-editions/accepted/<판>/<객체 sha256>.json` 에 생성 전용 객체 하나로 쓴다(계약 `accepted_editions`).
모든 계약 독자는 그 객체들을 계약의 `editions` 뒤에 얹는다(루트 ADR-0490 §5). 그래서 계약 파일에 없는 판을 더할 뿐, 계약 파일이 가진 판을 바꾸지 않는다. 서빙판을 옮기는 것은 여전히
승격이다(3a 절). 검사는 이렇다:

- 객체마다 그 판의 shapefile 이 정확히 하나 있다(`LSMD_CONT_LDREG_<코드>_<판>.shp`)
- 다른 판의 객체·파일 이름과 겹치지 않는다
- 시도 객체가 있는 곳에는 시군구 객체가 있다(시도 벌은 싣지 않고, 큰 시도 파일 여섯은 RAON 전용이라 받지 않는다)
- 판마다 핸드오프 자리가 다르다(`…/edition=<판>`)
- 앞 판보다 덜 덮지 않는다(계약의 `new_edition_bounds`): 시군구 객체가 덮는 시도는 합병일 때만 바뀌고(한 시도가
  빠지면 다른 시도가 나타나야 하고, 다른 시도 코드는 모두 3 개까지), 시군구 수는 앞 판의 5% 안에서만 다르다.
  목록이 반쯤 바뀐 날에 받은 판은 `a partial collection, not a new edition` 으로 거부된다. 다음 날 다시 돈다
- `extracted_on` 은 모든 멤버의 날짜 범위다. 한 파일의 멤버가 변경일에 걸치면 그 판은 그 변경의 뒤 판이 아니다

판을 이미 가진 날에 제공자가 같은 기준월로 파일을 다시 올렸으면(갱신일이 판의 `extracted_on.latest` 뒤) run 로그에
`WARNING provider re-uploaded N file(s) of held edition <판>` 이 남는다. 막지 않는다: 계약은 앞 업로드를 말하므로,
다시 받아 측정할지는 사람이 정한다.

## 3a. 승격 (root ADR-0291 §2·§4, ADR-0379, ADR-0490)

`served_edition` 은 계약의 승격 원장(`promotions`) 마지막 항목과 같아야 한다 — `vworld_parcel_editions.validate` 가 다른 값을
거부한다. 그래서 판을 옮기는 것은 `promotions` 에 한 줄을 덧붙이고 `served_edition` 을 같이 바꾸는 커밋 하나다. 배포 뒤 필지를
읽는 Gold 가 두 판이 다른 PNU 만 다시 짓고, by-PNU 레인은 모두 지어질 때까지 기다렸다가 함께 내보낸다.

호스트가 하던 준비 판정(`parcel_edition_readiness`, 매시)·자동 승격과 그 호스트 원장(`host_promotions_ledger`)·되돌리기·
뒤처짐 알림(`FoundationParcelServedEditionBehind` 등)은 데이터 호스트와 함께 은퇴했고 AWS 로는 옮기지 않았다
([루트 ADR-0659](../../../../docs/adr/0659-decisions-voided-by-the-host-retirement-and-the-removal-of-airflow-datahub-kafka-and-trino.md),
[루트 ADR-0616](../../../../docs/adr/0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md)). 지금은 새 판이
수집·수락돼도(위 1절) 서빙판은 스스로 옮겨지지 않고, 뒤처져도 알리는 것이 없다.

## 4. Silver 적재 (판 하나)

발행기의 `run-parcel-boundaries-silver`(root ADR-0631)가 이 절의 두 단계를 한 명령으로 한다:
계약의 판과 판 수집이 받아들인 판에서, 표에 행이 없는 (판, 시도)마다 그 시도의 ZIP(계약의 `load_granularity`)을 범위
요청으로 읽어 변환하고, 아래 Spark 단계가 하던 검사(PNU, PNU 에서 나온 코드, SRID 4326, 다각형 WKB, 경계 상자, 체크섬,
PNU 마다 현재 행 하나)를 거쳐 시도마다 커밋 하나로 붙인다. 무엇을 빚졌는지는 표의 행이 말한다: 202606 의 행은 객체를
짧은 이름으로 기록해서(root ADR-0068) 커밋 기록으로 고르면 판 전체를 다시 싣는다. AWS 레인 `parcel_boundaries_silver` 가
이 명령을 돌린다.

202606 은 2026-08-28 호스트 Spark 로 39,861,511 행을 19 분에 실었다(드라이버 16g; 기본 1g 는 OOM 이고 표만 생긴 채 0 행이
된다). 그 손 절차와 호스트 스크립트는 은퇴했다(루트 ADR-0659).

### 확인

```sql
SELECT source_snapshot_id, count(*), min(valid_from_utc), max(valid_from_utc)
FROM r2.silver.parcel_boundaries GROUP BY 1;
-- 기대: vworldkr__parcel-202606 39,861,511 / 2026-06-01, vworldkr__parcel-202609 약 3,990만 / 2026-09-01
```

### 하면 안 되는 것

- 202606 판의 핸드오프 자리 바로 아래에 있는 `30563-*--sha256-*.jsonl.gz` 256개를 싣지 않는다. 2026-09-27 에 손으로
  변환한 9월 판으로, `vworldkr__parcel:202609` 와 수집 시각(`2026-09-27T00:54:42Z`)을 지닌다. 판의 핸드오프 자리가
  다르므로 적재기는 그것을 읽지 않고, 읽게 되더라도 잡이 다른 id 를 가진 행을 거부한다. 지우지 않는다(append-only).
- `silver.parcel_boundaries_202609_smoke`(12,352 행, 한 시군구, 2026-10-01T18:04Z 수동 실행)는 그대로 둔다. 정본이 아니다.
- `--iceberg-write-mode overwrite` 를 쓰지 않는다. 분할이 없는 표라 표 전체를 갈아 버린다.

## 5. 짝 맞추기의 판 쌍

`lineage_stewardship` 의 0a 단계(AWS 레인 `run-lineage-stewardship`)가 `--jibun-evidence editions` 로 돈다. 폐지된
동마다 계약에서 폐지일 전에 다 뽑힌 마지막 판과 뒤에 다 뽑힌 첫 판을 고른다(`vworld_parcel_editions.bracketing`).
추출일이 폐지일에 걸친 판은 어느 쪽도 아니다.

| 목록의 `jibun` | 뜻 | 할 일 |
| --- | --- | --- |
| `needs a parcel edition extracted before <날>; the source contract holds none` | 그 날보다 앞선 판이 없다 | 그 전 판을 구한다(6 절). 없으면 판단 대기로 남는다 |
| `needs a parcel edition extracted after <날>; …` | 그 날 뒤의 판이 아직 없다 | 다음 판을 기다린다(이 작업이 받는다) |
| `needs parcel edition <판> (vworldkr__parcel-<판>), which is not loaded into the parcel table` | 계약에는 있고 표에 없다 | 4 절의 적재 |
| `N codes below wait: …` | 시군구·시도 아래 동이 기다린다 | 위와 같다 |

2026-10-05 의 대기 코드: 인천 83(2026-07-01) → 202606·202609 적재 후 정해진다. 경기 219(2026-01-02, 01-31, 03-01)와
충북 13(2026-03-25)은 앞선 판이 없다. 대구 16(2026-09-30)은 202610 이후 판이 필요하다.

## 6. 더 오래된 판 (2026-01 이전)

MK/30563 페이지는 현재 판 하나만 준다(2026-10-05: 276 파일, 기준월 2026-09 272 + 폐지된 인천 구 2026-06 3 + 칸 정의서 1).
과거 판은 VWorld 의 다른 데이터셋 `NA/23`(일별 연속지적도형정보, 시도 단위, CC BY)에 있다. 2026-10-05 목록:

| 구분 | 수 | 기준일 |
| --- | --- | --- |
| 전체데이터 (시도 17 또는 16 파일) | 184 | 2025-11-04, 2025-12-04, 2026-01-04, 2026-02-08, 2026-03-08, 2026-04-08, 2026-05-08, 2026-06-08, 2026-07-19, 2026-08-08, 2026-09-08 |
| 변동데이터 (전국 하루치) | 341 | 2025-10-05 ~ 2026-10-01 매일 |

경기 2026-01-02 는 2025-12-04 와 2026-01-04 판, 2026-01-31 은 2026-01-04 와 2026-02-08 판, 2026-03-01 은 2026-02-08 과
2026-03-08 판, 충북 2026-03-25 는 2026-03-08 과 2026-04-08 판이 감싼다. 받는 것은 소유자 승인 뒤의 일이다(전국 판 하나가
약 10GB). 이 데이터셋은 칸 정의와 파일 단위가 MK/30563 과 달라 적재 경로를 따로 확인해야 한다.

2026-11-21 부터 NA/23 은 매일 훑기(`source_sweep`)가 Bronze 로 받는다. 사장이 모든 원천 수집을 승인했다. 끝점
`vworld-dataset-parcel_cadastral_change`, 원천 `vworldkr__parcel_cadastral_change` 이다.
- 목록은 카탈로그의 `listed_from`(2000-01-01)부터 오늘까지 묻는다. 페이지 기본 창은 최근 1년이라서, 묻지 않으면 542개만
  보인다. 2026-11-21 에 전체 4,468개를 확인했다.
- 변동 파일(`CH_D002`)은 전체 칸(`AL_D002`)에 `변동순번`·`입력구분` 을 더한다. 옛 PNU→새 PNU 칸은 없다. 계보는
  필지고유번호변동연혁(MK/30527)과 토지이동연혁(NA/13)이 준다.
- Silver 는 아직 없다. 날마다의 변동을 마지막 전체 판 위에 쌓는 일은 전환 뒤에 한다.
