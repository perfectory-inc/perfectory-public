---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-11-22
---

# data.go.kr 파일 데이터 — 등록공장 수집·주소로 PNU 찾기·적재, 기타 공공 일괄 파일 수집 런북

루트 ADR-0280 §4(원천이 PNU 를 주지 않으면 주소로 찾되, 어느 단계가 찾았는지 남긴다)의 운영 절차다. 받는 곳·멤버 형식·행 수
한계는 `infra/lakehouse/contracts/data-go-kr-file-data.contract.json` 의 `files.registered_factory` 하나에 있다. 주소 첫 낱말의
시도 코드는 적재마다 법정동 표와 기록된 코드 쌍에서 계산한다(`address_pnu.sido_prefixes`, 루트 ADR-0403).
루트 ADR-0401 이 같은 계약에 기타 공공 일괄 파일 8개를 더했다(아래 「기타 공공 일괄 파일」).

## 흐름

작업 둘이 한 스크립트 `scripts/ops/registered-factory-cycle.sh` 를 단계 인자로 돌린다(W109g, 뿌리 전환 PR-A): 수집 작업
`registered_factory_collect`(하루 한 번, AWS 전용 작업(`aws_jobs`, 호스트 유닛 없음, W101c 2026-12-02), `collect`: 아래 1)과 그 AWS 레인
(같은 id, 곁에서 겹쳐 Bronze 만, 호스트 수집이 실행마다 R2 에 게시한 상태에서 시작), 그리고 적재 작업 `registered_factory`
(`foundation-registered-factory.service`, `load`: 아래 2-3, 수집의 Bronze 로 시작):

1. `collect-data-go-kr-file-data`(`..._DATASETS=registered_factory`): 포털 메타데이터를 한 번 묻는다. 파일 id(`atchFileId`)가
   `collector/registered_factory/accepted.json` 의 것과 같으면 받지 않는다. 다르면 zip 을 받아 Bronze 에 남긴다.
   ADR-0401 전의 `collector/accepted.json` 은 스크립트가 처음 한 번 그 자리로 옮긴다.
2. `plan-silver-load-objects`: R2 만 보고 쌓을 판을 정한다. 이 원천의 Bronze zip 가운데 `silver.registered_factory`
   의 커밋 요약(`foundation.ingest-batch-objects`)이 아직 기록하지 않은 것, 계약의 `silver_load` 범위(최근 7일,
   한 번에 하나) 안에서 오래된 것부터. 없으면 `unchanged` 로 끝난다(적재를 부르지 않는다).
3. 발행기의 `load-data-go-kr-file-data-silver`(AWS 는 `run-data-go-kr-file-data-silver`)가 환경 `JOB=registered_factory` 로
   이 파일만 맡는다(data.go.kr 파일 공용 부품, 루트 ADR-0654; 발행기 안의 DuckDB, 루트 ADR-0559; Spark 없음): 멤버를
   검사하고(행 수 한계는 표가 가진 최신 판과 비교), 계약의 `silver_columns` 로 열을 만들고, 주소로 PNU 를 찾고(지번 →
   도로명), `silver.registered_factory` 에 판 전체를 한 번 쌓는다.

대기열은 없다. 적재가 실패하면 그 zip 은 표에 기록이 없으니 다음 실행이 다시 받는다. 7일 넘게 실패가 이어지면
계획이 그 zip 을 쌓지 않고 `unrecorded_outside_window` 로 알린다(스냅숏 보존 30일보다 짧게 둔 범위).

상태: `/var/lib/foundation-platform/registered-factory/`(`collector/registered_factory/accepted.json`, `journal.log`, 실행마다
`runs/<실행>/run.log`).

## PNU 찾기 (`pnu_basis`, `pnu_unresolved_reason`)

| 결과 | 뜻 |
|---|---|
| `jibun_address` | 지번 주소: 법정동 이름 → 코드(+산·본번·부번), 그 PNU 가 `silver.parcel_boundary` 현재 행에 있다 |
| `road_address` | 도로명 주소: `silver.building_register_title` 의 같은 (시도, 시군구, 도로명, 건물번호) 표제부가 모두 같은 PNU |
| `no_address` / `unparsed` | 주소가 없다 / 어느 읽기로도 읽히지 않는다 |
| `no_legal_dong` | 지번 주소의 동 이름이 현재 법정동 코드표에 없다(개칭·폐지 전 이름 등) |
| `parcel_absent` | 만든 PNU 가 현재 필지에 없다 |
| `road_not_found` / `road_ambiguous` | 같은 도로명 주소의 표제부가 없다 / 여러 PNU 에 걸친다 |

도형 포함관계(좌표가 필지 안)로는 정하지 않는다. 일치율은 실행 요약 줄 `data-go-kr-file-data-summary-json` 의 판마다
`link_rate` 와 `by_basis`·`unresolved_reasons` 다.

## 법정동 코드 변경 따라가기

적재가 끝나면 같은 실행이 `silver.legal_dong_code_change` 를 본다(루트 ADR-0329 §3, ADR-0416). 표의 커밋 기록
`follow:silver.legal_dong_code_change@<스냅숏>@<UTC>` 이후 변경 표가 움직였으면, `views.changed_codes` 가 이름 대는 코드
아래의 현재 행과 PNU 가 없는 행만 다시 잇는다. 이 표는 판을 통째로 읽으므로, 연결이 바뀐 줄이 있으면 그 판을
이번 시각으로 한 번 더 싣는다(바뀐 줄은 새 링크, 나머지는 그대로). 따라가기 기록이 아직 없는 표는 처음 한 번 현재
행 전부를 다시 잇는다. 요약 줄의 `follow`/`follows` 가 `checked`·`appended` 를 센다.

## 처음 켜기

1. 감독 아래 단위를 직접 한 번 시작한다(꺼진 작업은 `start-scheduled-job.sh` 가 거부한다):
   `sudo systemctl start foundation-registered-factory.service`, 그다음 `journalctl -u foundation-registered-factory.service`.
2. 요약 줄의 `match_rate`·`by_basis` 를 perfectory-ops 의 비용·실행 기록에 남긴다.
3. 작업의 `enabled` 를 켜는 PR(ADR-0122 §4).

## 거부

- 데이터 멤버가 하나가 아니거나, 머리글이 계약과 다르거나, CP949 로 읽히지 않는 바이트가 있다: 공급자가 형식을 바꿨다. 계약을 고치는 PR.
- 행이 바닥보다 적거나, 직전에 쌓은 판보다 한계 넘게 줄었다: 잘린 파일일 수 있다. 포털에서 내려받아 확인한다.

## 기타 공공 일괄 파일 (루트 ADR-0401)

작업 둘이 한 스크립트 `scripts/ops/data-go-kr-file-data-cycle.sh` 를 단계 인자로 돌린다(W109g): 수집 작업
`data_go_kr_file_data_collect`(하루 한 번 11:40 UTC, AWS 전용 작업(`aws_jobs`, 호스트 유닛 없음, W101c 2026-12-02), `collect`: 아래 1)과
그 AWS 겹침 레인(같은 id), 적재 작업 `data_go_kr_file_data`(`foundation-data-go-kr-file-data.service`, `load`: 아래 2-3).
적재 둘은 호스트 범위 collection 에서 derived 라 뿌리 전환(PR-B)이 AWS 로 옮길 때까지 호스트에서 돌지 않는다:

1. `collect-data-go-kr-file-data`: 계약의 파일 가운데 등록공장을 뺀 전부. 파일마다 메타데이터를 한 번 묻고 새 파일 id 일
   때만 받아 그 원천의 Bronze(`bronze/source=datagokr__<dataset_slug>/`)에 남긴다.
2. `plan-silver-load-objects`: 표(`silver.<dataset_slug>`)마다, 그 표의 커밋 요약이 기록하지 않은 Bronze 파일을 하나.
3. 발행기의 `load-data-go-kr-file-data-silver`(발행기 안의 DuckDB, 루트 ADR-0559; Spark 없음. 매일, 쌓을 판이 없어도):
   판마다 인코딩·머리줄·칸 수·행 수 한계를 검사하고, 행 키(제공자 키 또는 행 SHA-256)로 현재 행과 비교해 새 키·바뀐 키와 사라진 키의 삭제 표지만 쌓는다.
   원문 칸은 `provider_fields_json` 에 머리줄 이름 그대로 있다. 그다음 코드 변경 따라가기: 표가 마지막으로 이은
   `silver.legal_dong_code_change` 스냅숏(커밋 기록 `follow:silver.legal_dong_code_change@<스냅숏>@<시각>`)과 지금이
   다르면, `views.changed_codes` 가 말하는 코드 아래 행과 잇지 못한 행만 다시 잇고, 연결이 바뀐 행만 쌓는다. 옛 스냅숏이
   만료됐으면 모든 현재 행을 다시 잇는다(쌓는 것은 여전히 바뀐 행만). 요약 줄은 `data-go-kr-file-data-summary-json`.

| `place_link` | 표 | 잇는 법 | 2026-11-04 실측(표본·전수) |
|---|---|---|---|
| `legal_dong_by_names` | highway_access_point | 도·시군구·읍면동 → 현재 법정동 코드 | 844 중 634(75.1%) |
| `adm_dong_via_linkage` | household_count, dong_population | 행정동 코드를 두고, 읽을 때 `silver.administrative_dong_to_legal_dong` 현재 행으로 | 3,620 중 3,547(98.0%)이 2026-10-01 연계에 있음 |
| `address_pnu` | railway_station, airport, port, elevator_installation, knowledge_industry_center | 지번 → 도로명 | 역 215 중 116(54.0%), 공항 14 중 6, 항만 72 중 0(위치가 시도·시군구뿐); 승강기 표본 3,000 중 2,910 이 도로명으로 읽히고 그 (시도, 시군구, 도로명, 건물번호) 2,829 가운데 2,551(90.2%)이 PNU 하나(2026-11-11) |
| `place_identity` | commercial_district, standard_land_price | 지번코드·토지대장번호(PNU) → place-identity 해석기 → 현재 필지 | 상가 표본 2,000 중 1,980(99.0%); 표준지 19자리 표본 2,994 중 2,990(2026-11-11), 19자리가 아닌 사업지구 블록 1,902행(0.32%)은 못 찾음 |
| `is_the_bridge` | adm_dong_code_linkage | 행정동코드·법정동코드 그대로 | — |

| 계약 `files` | data.go.kr | 형식 | 2026-11-04 실측 |
|---|---|---|---|
| `highway_access_point` | 15116370 한국도로공사_출입시설 준공년도 | CSV CP949 | 49 KB, 844행 |
| `household_count` | 15097974 행정안전부_행정동 세대원수별 세대수 | CSV CP949, 매월 | 316 KB, 3,620행 |
| `dong_population` | 15097972 행정안전부_행정동 성별 연령별 인구수 | CSV CP949, 매월 | 2.6 MB, 3,620행, 230칸 |
| `railway_station` | 15067652 국가철도공단_철도역 정보 | CSV CP949 | 293 KB, 215행 |
| `port` | 15088273 해양수산부_항만정보 | CSV CP949 | 40 KB, 72행 |
| `airport` | 15002851 한국공항공사_공항 위치정보 | CSV CP949 | 1 KB, 14행 |
| `commercial_district` | 15083033 소상공인시장진흥공단_상가(상권)정보 | ZIP(시도별 CSV 16개, UTF-8), 분기 | 349 MB, 2,753,778행, 59초 |
| `adm_dong_code_linkage` | 15136368 국가데이터처_법정동 연계정보 | CSV UTF-8 | 12 MB, 130,193행 |
| `standard_land_price` | 15004246 국토교통부_표준지공시지가 | CSV CP949, 해마다(가격기준일 1월 1일) | 139.5 MB, 600,000행, 43칸(2026-11-11) |
| `elevator_installation` | 15112638 한국승강기안전공단_승강기 설치 현황 | ZIP(CSV 2개, UTF-8), 수시 | 33 MB, 893,715행, 29칸(2026-11-11) |
| `knowledge_industry_center` | 15117154 한국산업단지공단_전국지식산업센터현황 | ZIP(CSV 1개 CP949 + 데이터 사전), 수시 | 0.1 MB, 1,549행, 22칸(2026-11-11) |

카탈로그의 `public-bulk-railway_station_line`(역↔노선) 은 따로 받는 파일이 아니라 철도역 파일의 `관련노선` 칸이다. 그래서
두 endpoint 가 같은 Bronze 원천(`datagokr__railway_station`)을 가리킨다.

- run 당 상한은 파일 자체다: 8개가 모두 새 판이면 약 365 MB, 요청 간격(5초)을 넣어 3분 안팎. 2026-11-11 에 더한 중개 설명
  자료 3개(표준지·승강기·지식산업센터)가 모두 새 판이면 약 173 MB 가 더해진다(표준지는 해마다, 나머지는 수시라 보통 run 은 하나도
  받지 않는다). 상가(상권) zip(900)·표준지 CSV(900)·승강기 zip(600)이 계약에 자기 시간 한도(`request_timeout_seconds`)를 둔다. 상가 판의 UTF-8 사본(약 1.5 GB)은 실행 폴더에 잠시 놓였다가 지워진다.
- 한 파일이 실패해도(HTTP 오류, 로그인 화면) 다른 파일은 받는다. run 은 끝에 실패한 파일을 모두 적고 실패한다. 상태:
  `/var/lib/foundation-platform/data-go-kr-file-data/`(`collector/<dataset_slug>/accepted.json`, `journal.log`).
- 받지 않을 파일이 생기면(제공 중단) 계약에서 지우는 PR. 같은 파일을 다시 받게 하려면 그 파일의 `accepted.json` 을 지운다
  (Bronze 는 쓰기 한 번이라 같은 바이트면 그대로다).
- 거부: 머리줄·칸 수가 계약과 다르거나 인코딩으로 읽히지 않는 바이트(제공자가 형식을 바꿈 → 계약을 고치는 PR), 제공자 키가
  비었거나 겹침, 행이 바닥보다 적거나 현재 행보다 한계 넘게 줄어듦(잘린 파일일 수 있음 → 포털에서 받아 확인).

### 표준데이터 3개 — 데이터셋 페이지의 키 없는 내려받기 (루트 ADR-0453)

학교 위치·대학·도시철도역은 포털의 표준데이터라 파일 두 단계로 받을 수 없다(메타데이터가 파일 id 를 주지 않는다). 대신
데이터셋 페이지(`data.go.kr/data/<번호>/standard.do`)의 CSV·JSON 내려받기 단추가 쓰는 것과 같은 두 요청을 같은 수집기가
보낸다(`format: standard_pages`, 계약 `standard_download`). 서비스 키도, 사람 손(활용신청)도 필요 없다.

1. `columns_path`(`/download/columList.json?pk=<번호>&ext=CSV`)가 지금의 표(`svcTableNm`), 칸 목록(`colNmList`), 행 수
   (`totalCount`)를 말한다. run 마다 묻는다: 제공자가 표나 칸을 바꾸면 다음 run 이 그대로 본다(상태 파일에 표 이름을 적지 않는다).
2. `rows_path`(`/download/standard.json`)를 쪽마다(`perPage` 10,000) 묻는다. 답은 칸 코드를 키로 한 행의 JSON 배열이다.

| 계약 `files` | data.go.kr · 작업 | 행 키 | 2026-11-09 실측 | 필지 연결(2026-11-04 표본) |
|---|---|---|---|---|
| `school_location` | 15021148 `stdData15021148` | `SCHOOL_ID` | 12,004행, 2쪽, JSON 7.5 MB(gzip 0.84 MB) | 표본 2,000 중 1,939(97.0%) |
| `university` | 15107736 `stdData15107736` | (`SCHL_NM`, `MAINBRANCH_NM`) | 1,995행, 1쪽, 1.2 MB | 1,995 중 1,356(68.0%), 599 는 road_ambiguous |
| `subway_station` | 15013205 `stdData15013205` | 행 SHA-256 | 898행, 1쪽, 0.45 MB | 898 중 205(22.8%), 511 은 `지하` 건물번호라 unparsed |

- 판: 행(정렬한 행의 SHA-256)이 마지막으로 받은 판과 같으면 아무것도 남기지 않는다. 다르면 칸 목록 답과 모든 쪽 답의 원문 줄
  (`kind: columns|rows`)을 gzip JSON lines 객체 하나로 그 원천의 Bronze 에 남긴다. 행 수가 칸 목록의 `totalCount` 와 다르면 거부.
- run 당 상한은 계약의 `max_pages`(3·1·1쪽)다. `totalCount` 가 그보다 많은 쪽을 요구하면 행을 묻기 전에 거부한다. 세 개 합쳐
  요청 7개, 답 2초 안팎, 간격(5초)을 넣어 약 35초.
- 머리줄은 내려받기의 칸 코드(`SCHOOL_ID`…, 마지막 두 칸 `INSTT_CODE`·`INSTT_NM`)다. 계약에 없는 칸이 오면 Silver 적재가 그 판을
  거부하고 오류가 칸 이름을 말한다 → 계약을 고치는 PR.
- OpenAPI(`api.data.go.kr/openapi/tn_pubr_*`)는 교차 확인일 뿐이다: `DATA_GO_KR_SERVICE_KEY` 가 있으면 새 판을 남긴 run 이 한 행만
  물어 그 `totalCount` 가 판의 행 수와 같은지 manifest 의 `openapi_check`(`matches`·`differs`·`skipped`)에 적는다. 키가 없거나
  게이트웨이가 거부해도(2026-11-04 세 작업 모두 `SERVICE_KEY_IS_NOT_REGISTERED_ERROR`, HTTP 403) 파일은 실패하지 않는다.
- 다른 data.go.kr 원천(2026-11-09 저장소 전수 36개): 파일 데이터는 이미 키 없이 받고, OpenAPI 만 있는 것(온비드 13개·건축HUB 2개·
  국세청 15081808·한전 15101404·산단공 15152884)은 공개 파일이 없다. 활용신청에 막혀 있으면서 공개 파일이 있는 것은 이 셋뿐이었다.
  표준데이터가 더 생기면 계약 `files` 에 `standard_pages` 항목 하나를 더한다.

## 사업장 명부 둘 — 자기 작업이 지난 판까지 (루트 ADR-0604)

국민연금 가입 사업장 내역(`files.pension_workplace`, 15083277, 매월)과 고용·산재보험 가입 현황
(`files.employment_insurance_workplace`, 15002150, 매년)은 계약에 `own_job` 을 적어 위 cycle 이 받지 않는다. 작업
`pension_workplace_collect`·`employment_insurance_workplace_collect` 가 하루 한 번
AWS 레인(`aws_jobs`, 호스트 유닛 없음)으로 같은 수집기를 그 파일 하나로 돌린다. Silver 는 아직 없다: Bronze 만 쌓인다.
이 수집기의 Bronze 키는 모든 파일이 루트 ADR-0152 의 내용 주소다(루트 ADR-0604 부터): `<dataset-slug>--sha256-<hex>.<ext>`,
포털 파일 id 는 원장의 `provider_file_id` 에. 그 전에 받은 판은 `<dataset-slug>-<atchFileId>.<ext>` 그대로 있다.

- 실행마다: 지금 판의 메타데이터 한 번(새 `atchFileId` 면 받는다), 데이터셋 쪽의 주기성 과거 데이터 목록 한 번
  (`POST /tcs/dss/selectHistAndCsvData.do`), 아직 묻지 않은 지난 판을 등록일이 오래된 것부터 `past_editions.max_per_run`
  (20·4) 개까지 그 판의 `publicDataDetailPk` 로 묻고 받는다. 이미 받은 파일 id 를 이름 짓는 판은 내려받지 않는다.
- 진행: 레인의 상태 객체(`collector-state/<작업>/aws/`) 안의 `collector/<dataset_slug>/past.json`(물은 판 키 → 파일 id)과
  `accepted.json`(지금 판), 그리고 Dagster run 로그. 첫 채우기는 국민연금 일곱 실행,
  고용·산재 네 실행(2026-11-22 잼: 130 판 12,984 MB·16 판 2,756 MB).
- 한 판을 다시 받게 하려면 그 상태의 `past.json` 에서 그 키 줄을 지운 새 상태 객체를 쓴다(Bronze 는 덮지 않는다: 키가 바이트의 SHA-256 이라 같은 바이트면 같은 객체이고 원장만 맞춘다).
- 실패: 목록 쪽이 판을 하나도 이름 짓지 않거나(점검 쪽), 판의 키·등록일이 이상하거나, 내려받은 것이 zip 도 CSV 도 아니면(로그인·
  안내 쪽) 그 파일은 실패하고 run 이 실패로 끝난다. 그때까지 받은 판은 커밋되고 `past.json` 에 적혀 있다.
