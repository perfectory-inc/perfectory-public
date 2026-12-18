# ADR 0635: 뿌리 전환 — 장소 식별 표와 그것을 고정해 읽는 모든 적재를 한 릴리스에 Lakekeeper 로 옮기고 Bronze 에서 다시 짓는다

- Status: Accepted
- Date: 2026-12-02
- Builds on: [ADR-0624](./0624-the-lakehouse-catalog-is-self-hosted-open-source-lakekeeper-and-it-holds-only-table-pointers-commits-credentials-grants-and-protection.md)
  A1(구성 요소 전환), [ADR-0626](./0626-every-kind-of-data-name-has-one-home-every-other-spelling-is-generated-and-a-name-outside-the-rules-is-refused.md) §4·§5(원장으로 계획, 이름 바꾸기 목록),
  [ADR-0616](./0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md) §7(인계),
  [ADR-0631](./0631-a-bronze-object-silver-load-commits-once-per-table-per-pass-and-compares-each-object-with-the-pass-head-and-the-rows-before-it.md)(판마다 표 하나의 커밋)
- 결정한 사람: 코디네이터 2026-12-02(W121 6번, 번호 예약, 조각 나눔), 사장 2026-12-02(다시 짓기 비용 승인, 감정평가서 (d), 기다리지 않는다)

## Context

- 장소 식별 표 넷(`reference.legal_dong_code_change`, `reference.legal_dong_code_snapshot`, `silver.parcel_boundaries`,
  `silver.building_register_titles`)은 장소를 잇는 모든 적재가 한 run 에 한 번 고정해 읽는다(`PlacePins::pin`): 파일 데이터, 등록공장,
  법원경매, 온비드. 그래서 소비자는 입력보다 먼저 옮길 수 없다. 생성기(`lakekeeper_declaration`)는 옮긴 표를 건드리는 호스트 작업을 거부한다.
- 닫힘을 계산했다(`job_specs.runs_on_host`, `orchestration/job-tables.v1.json`, 2026-12-02): 표 55 개(W109g 의 48 + 온비드), 같은 릴리스에서
  호스트가 꺼야 하는 작업 넷 — `court_auction_collect`, `court_auction_silver`, `legal_dong_code_changes`, `vworld_parcel_edition`.
- 온비드 Silver 는 11-27 부터 멈췄다: 수집이 AWS 에만 있고 호스트의 적재가 호스트 원장을 읽는다. 그 뒤 AWS 레인이 쌓은 Bronze 객체 약 3,000 개를
  아무 적재도 읽지 않았다(W101c 측정).
- `silver.parcel_boundaries` 는 적재 작업이 없다: 그래프는 V-World 판 수집이 쓴다고 하지만 그 작업은 Bronze 와 판의 받아들임만 하고, 표는
  런북의 손 단계(`vworld-parcel-handoff-export.sh` 뒤 `lakehouse-batch-load.sh load parcel_boundaries`, Spark, 약 3,990 만 행)가 쓴다. 다른 원천은
  모두 수집 → Bronze, 적재 레인 → Silver 다.
- 이 표들 가운데 15 개는 이름 바꾸기 목록(`config/naming.contract.json` renames)에 있다: 전환 PR 이 새 이름을 만들고 모든 읽는 곳을 옮기고 그 항목을 지운다(ADR-0626 §5).

## Decision

1. **한 PR, 한 릴리스.** 55 개 표와 계보 작업의 제 표 넷(`silver.parcel_lineage`, `gold.lineage_review_queue_versions`,
   `silver.sigungu_crosswalk`, `silver.parcel_number_change_history`, 코디네이터 2026-12-03: 한 레인은 한 카탈로그를 읽는다), 모두 59 개에
   `catalog: lakekeeper` 를 달고, 이름 바꾸기 목록의 15 개를 마지막 이름으로 바꿔 모든 읽는 곳을 옮긴다(`gold.lineage_review_queue_versions`
   는 이름을 두고 목록에 남긴다: 새 이름을 은퇴한 Spark 큐 표가 아직 쥐고 있어, 그 표를 지운 뒤의 후속). 호스트에서 이 표를 건드리는 작업은
   같은 릴리스에서 `enabled: false` 가 된다: 법원경매 수집·적재, 파일 데이터, 등록공장, 온비드 적재, 계보 관리, 지번 변경 이력 수집.
   Postgres 는 `silver.parcel_boundaries` 를 CHECK 다섯, 부분 유일 인덱스 하나, 굽기 지킴이에 글자로 갖는다(ADR-0626 F11·N3). 적용된
   마이그레이션은 고치지 않고 이 PR 의 새 마이그레이션 하나가 옮긴다: CHECK 와 지킴이는 두 이름을 다 받고, 새 이름의 부분 유일 인덱스를
   더한다. 옛 이름은 전환 전에 쓴 행에만 남고(추가만, 그 행은 Basin 의 스냅샷을 이른다) 새 코드는 쓰지 않는다
   (`tools/semgrep/rules/parcel-boundary-final-name.yml`). 공짱의 앵커 가져오기도 두 이름을 받는다(코드만, 공짱 배포 없음). 서빙 다시
   싣기는 N-serving 의 몫이다(코디네이터 2026-12-03).
   Lakekeeper 로 옮긴 표는 Spark 의 운영 모양 관문(ADR-0259·0476)과 그 이관에서 빠진다: 조정기가 계약으로 만들고 Bronze 에서 다시 지으며
   T17 이 받아들임이다. 뺄 목록은 생성된 Lakekeeper 선언(`config/lakekeeper-declaration.v1.json` 의 tables)이고 손 목록은 없다
   (`lakehouse_schema_migrate.lakekeeper_tables`). 모양 원장은 Basin 의 포착이라 옛 이름 그대로이고, 2026-10-15 의 첫 모양 회귀 시험은
   얼린 Basin 사본을 그 Basin 이름으로 읽는다(표시한 글자 하나, Basin 을 끌 때 지운다; 코디네이터 2026-12-03).
2. **적재는 레인이다.** 표를 쓰는 작업마다 AWS 레인 하나(`config/aws-platform.contract.json` collect.lanes, `started_by: inputs`): 호스트가
   쥐던 작업은 이 릴리스에서 `enabled: false` 와 `handover: handoff`(릴리스 활성화 지킴이 ADR-0132 는 켜진 작업 id 가 사라지는 후보를
   거부한다), 이 릴리스가 운영된 뒤의 후속이 `aws_jobs` 로 옮기고 호스트의 유닛·드롭인·런타임 비밀 항목·상태 디렉터리를 지운다(#1834 의 꼴,
   `handover: none`). 호스트에 없던 적재(법정동 스냅숏, 지번 변경 이력, 필지 경계, 계보 도출)는 처음부터 `aws_jobs` 다. 레인: 파일 데이터, 등록공장, 법원경매·온비드(#1902), HUB 표제부, 법정동 스냅숏·짝짓기, 지번 변경 이력, 필지 경계. 레인 명령은
   `silver_load_lane::run_passes` 꼴(원장으로 계획, 판으로 적재, 늦음 검사, 결과 줄)이다. 모든 적재는 판마다 표 하나에 커밋한다(ADR-0631);
   그 지킴이의 제외 목록은 이 전환 뒤 실거래(W101c)와 지식 문서만 남는다.
   법정동 짝짓기 레인은 `lineage_stewardship`(#1888)이다: 호스트의 약 14 단계(`lineage-stewardship-cycle.sh`, `legal_dong_pair`)를 발행기
   명령 `run-lineage-stewardship` 하나로 옮긴다. 짝짓기 규칙(`legal_dong_code_change_pairs.py`)은 역사대로 Python 이고, 코드 위치 이미지
   안에서 Spark 없이 하위 프로세스로 돈다(나중의 DuckDB SQL 이식 후보). 시군구 대조는 짝짓기마다 `silver.sigungu_crosswalk` 의 빌드 하나로
   행을 쓴다(#1883; AWS 에는 호스트 파일이 없다). 레인은 이 PR 까지 멈춰 있고(`paused`) 이 PR 이 멈춤을 푼다.
   계보 작업은 두 레인으로 나뉜다(코디네이터 2026-12-03). 계보 도출은 `silver.land_transfer_history`(HUB, §11), 검토 큐는
   `silver.real_transaction`(W101c 의 실거래 전환)을 읽는데, 레인 하나는 카탈로그 하나를 읽고(Lakekeeper 표를 건드리는 레인은 그 클라이언트만
   쥔다) 두 표는 아직 옮기지 않는다. 그래서 같은 명령이 레인 계약의 `STEPS` 로 단계를 고른다: `lineage_stewardship` 은 `pairing`(짝짓기, 대조
   빌드, 짝짓기의 스튜어드 목록)으로 이 PR 에서 돌고, `lineage_derive`(새 `aws_jobs`)는 `lineage`(도출, 스튜어드 접기, 검토 큐)로 두 전환까지
   멈춘다; 그 멈춤을 푸는 일은 두 전환의 몫이다. 접기는 `silver.parcel_lineage` 를 쓰므로 도출과 같은 레인이다: 적재 레인의 Dagster 자산은
   그 레인이 쓰는 표라 한 표에 쓰는 레인은 하나다. 지번 변경 이력의 수집기는 W101e 가 AWS 인계 레인으로 먼저 옮겼다(#1910, 이 PR 이 호스트 작업을 끄면 돈다):
   호스트 원장 내보내기는 원천마다 한 번만 옮기므로 호스트 수집기는 AWS 적재를 계속 먹일 수 없고, 짝짓기의 공식 근거를 빼고 다시 지으면
   Basin 과 달라진다.
3. **필지 경계는 수집과 적재로 나뉜다**(코디네이터 2026-12-02). V-World 판 수집은 Bronze 와 판의 받아들임만 하고, 새 적재(P5, 손 단계의
   Spark 를 옮긴 엔진 포트: 받아들인 판의 SHP 를 기존 Rust 변환기로, DuckDB 로 시도 하나씩, 판마다 표 하나의 커밋)가 `silver.parcel_boundaries`
   를 쓴다. 그래프의 변은 수집에서 새 작업으로 옮긴다. 생성기의 규칙(쓰기 권한은 Silver·Gold 작업만)은 넓히지 않는다. Bronze 에서 Silver 로의
   포트라 그림자 없이 바로 바꾸고 결과 검사(객체마다 행 수, 키 유일, 필수 값)로 지킨다; 다시 지은 표와 Basin 의 언 표의 비교(T17)가 같음의
   받아들임이다. 이 적재만 원장이 아니라 원천 계약의 받아들인 판(ADR-0148: 판의 정본)에서 객체를 읽고, 빚은 고정한 머리에 행이 없는
   (판, 시도)다: 202606 의 행은 짧은 이름으로 기록되어(ADR-0068) "기록되지 않은 객체" 규칙이면 판 하나를 통째로 다시 싣는다. 판 하나의 한
   시도가 판(pass) 하나다. 크기 등급 `xlarge`(4 vCPU, 16 GB, 임시 저장 50 GiB)를 더한다: 시군구 ZIP 넷을 함께 바꿔 판 하나에 약 1.5 시간,
   서울 Fargate ARM 값으로 판마다 약 0.32 USD(계산).
4. **원장이 함께 옮긴다.** 표를 쓰는 레인은 제가 읽는 Bronze 원천의 원장도 옮긴다(#1851; 그 수집기가 권한을 쥐지 않아도 — HUB 표제부).
   호스트의 원장 내보내기가 한 번 쓰고 AWS 의 `ledger-import` 가 들인다(ADR-0624 A4).
5. **다시 짓기.** 모든 표는 빈 표에서 Bronze 로 다시 짓는다. 판(release) 레인은 Bronze 가 가진 모든 판을 오래된 것부터 싣는다. 장소를 잇는 적재는
   고정할 장소 표에 스냅샷이 아직 없으면 준비되지 않음(`foundation-job-not-ready`)으로 끝나 경보를 내지 않고, 그 표가 처음 바뀌면 다시 선다.
   비용(Bronze 약 65 GB, 1 회 10 USD 미만)은 사장 승인 2026-12-02.
6. **법원경매 수집은 한 박자 인계다.** 브라우저처럼 묻는 수집기(세션 풀, 73 분에 약 16 만 요청)는 두 벌이 돌면 원천의 부하가 둘이 되므로
   겹치지 않는다: 레인 `court_auction_collect`(W101c) `handover: handoff`, `state: table`(남은 일은 그 Silver 표에서 읽는다; 적재의 다시
   짓기가 첫 스냅샷을 낼 때까지 준비되지 않음), 호스트 작업은 같은 릴리스에서 꺼진다. 운영자 시간창 스위치는 AWS 에 없다(창 없음 = 어느
   시각이든, 사장 2026-10-20). 첫 AWS run 이 측정이다: 원천은 쿠키를 막지 주소를 막지 않는다. 막히면 호스트 작업을 다시 켜고 사장에게
   알린다(우회하지 않는다: 프록시·지문 흉내 없음).
7. **감정평가서는 그 구성 요소가 옮겨갈 때 멈춘다(사장 결정 2026-12-02, (d)).** kapanet 은 AWS 주소를 막는다(#1801/#1802). 레인의 계약에서
   `appraisal_reports` 를 끈다. 감정평가 표 셋은 이 전환과 함께 옮기고, 앞으로의 AWS 경로가 Lakekeeper 를 직접 읽는다. 호스트 레인도, 경계 객체도
   두지 않는다.
8. **짝짓기의 운영 표.** 계보 스튜어드 표 다섯(`catalog.lineage_review_item`·`lineage_review_claim`·`lineage_steward_decision`·
   `lineage_steward_approval`·`lineage_steward_fold`)은 장부 이동의 내보내기/들이기로 RDS 에 한 번 옮긴다(코디네이터 (a), #1898). 더니어는
   호스트에 남고, 거기서 그 표는 foundation-api 에 읽기 전용이다(코디네이터 2026-12-03 결정 A: 호스트에서만 쓰기 권한을 거두고 DB 가 막는다).
   스튜어드 쓰기는 더니어가 AWS 로 옮겨 RDS 에 직접 쓸 때 돌아온다. 시군구 대조는 선언된 표가 되어 `lineage_stewardship` 의 작업 고리가 끝난다.
9. **순서(병합 뒤).** CI 의 적용이 Lakekeeper 스택(표·권한·클라이언트)을 먼저, 플랫폼(레인·`ledger-import`)을 다음에 적용한다(#1822). 레인은
   입력이 바뀌면 선다: 장소 표(짝짓기, 필지 경계, 표제부)가 먼저 첫 스냅샷을 내고, 소비자(파일 데이터, 등록공장, 법원경매, 온비드)는 그 뒤에 선다.
   비교(T17)는 표마다 Basin 의 언 쪽과 다시 지은 쪽, 그다음 조정기의 드리프트 0.
10. 결정 B(코디네이터 2026-12-02): HUB 내보내기는 수집 확인 기한(projection.max_age_days)을 묻지 않는다; 수집 자산 collect/legal_dong_code_changes 의 Dagster FreshnessPolicy.time_window(fail_window=max_age_days)가 그 몫이고 alerts.py 가 슬랙으로 알린다(#1889).
11. 표제부 밖의 HUB 레인(전유부·전유공용면적·HUB 묶음 등)은 S 안이 아니라 S 바로 뒤 그들만의 전환으로 옮긴다; 그때까지 어디서도 돌지 않는다(호스트 host_scope collection, 12-02 실측 0/33).

## 조각(먼저 병합하는 것)

| 조각 | 무엇 | 누가 | PR |
|---|---|---|---|
| P1 | 파일 데이터·등록공장 적재를 판으로 | W121 | #1848 |
| P1b | 레인 계획의 여러 표·`always_load`, 두 레인 명령 | W121 | #1853 |
| P2 | 법원경매 적재를 판으로, 레인 명령 | W122 | |
| P3 | 법정동 묶음(스냅샷·짝짓기·지번 변경 이력·필지 등록) | W122 | #1849 |
| P4 | 온비드 적재를 판으로, 레인 명령 | W122 | |
| P5 | 필지 경계 적재(손 단계의 Spark 를 옮긴 엔진 포트) | W122 | #1864 |
| — | 원장 원천 규칙 | W121 | #1851 |
| — | 크기 등급 xlarge, T17 의 옛 쪽 빈 곳 | W121 | #1857, #1858 |
| — | 수집 쪽: 법원경매 인계 레인, V-World 의 Silver 쓰기 제거, 호스트 끄기 | W101c | |
| — | 시군구 대조 계약 | W121 | #1883 |
| — | 계보 관리 레인(짝짓기 규칙, 대조 빌드, 받아들인 판, Lakekeeper 클라이언트) | W121 | #1888 |
| — | 스튜어드 표 이동, 호스트 읽기 전용 | W121 | #1898 |
| — | HUB 쪽: 대조 읽기, 표제부 레인 | W101d | #1889, #1893 |
| — | 법원경매·온비드 적재의 레인 명령 | W121 | #1902 |
| — | 지번 변경 이력 수집의 AWS 레인 | W101e | #1910 |
| — | 법원경매 AWS 레인의 감정평가서 끄기(§7) | W101e | #1911 |

## Consequences

- 이 전환 뒤 호스트는 이 표들을 읽지도 쓰지도 않는다. 파생 Gold 는 나중에 옮겨 카탈로그를 읽는다.
- 온비드 Silver 가 다시 움직인다(멈춘 동안의 Bronze 를 다시 짓기가 싣는다).
- 감정평가서의 새 수집은 멈춘다(사장 결정).

## 하지 않은 것

- 실거래 표(W101c 의 전환, 이 뒤).
- 파생 Gold 의 이동(나중, 카탈로그를 읽는다).
- 필지 등록(`parcel_registry`)의 레인: 호스트가 돌리지 않는 파생 작업이고 그 표는 55 개에 없다. 이 전환에서는 적재가 판으로 옮길 뿐이고(P3),
  레인(`run-parcel-registry`: 탐침과 진행을 Rust 의 한 run 에서, 지역 단계마다 커밋 하나, 입력으로 선다, Silver 만)은 장소 ID Gold 의 이동과 함께
  나중에 온다(W122 제안, W121 동의 2026-12-02).

## 2026-12-03 덧붙임: Basin 이사 B3 — 실거래가 Silver 와 rt.molit 수집기 끄기 (W121f, 사장·코디네이터 결정)

- `silver.real_transaction`·`silver.real_transaction_rejected` 가 `catalog: lakekeeper`. 호스트의 Spark 적재
  `rt_molit_real_transaction_silver` 는 꺼지고, 같은 id 의 AWS 레인이 그 DuckDB 판(`run-rt-molit-real-transaction-silver`,
  #1825 의 `rt_molit_silver_stage`, `silver_load_lane::run_passes`, xlarge, `handover: handoff`)을 돈다.
- 레인은 두 원천을 한 계획으로 싣는다: data.go.kr RTMS API 레인(`data_go_kr_rtms_collect`, AWS)의 `datagokr__real_transaction_*`
  열둘과 rt.molit 일괄 내보내기 `rtmolitgokr__real_transaction_*` 열둘의 이력. 객체마다 제 형식으로 읽는다(`ObjectFormat`).
- rt.molit 호스트 수집기 `rt_molit_real_transaction_collect` 는 꺼진다(사장 12-03: rt.molit 와의 대조 없이). rt.molit.go.kr 은
  AWS 주소를 거절하므로(2026-11-27 측정, 우회하지 않음) 그 AWS 레인은 계약에서 지운다: handoff 레인은 호스트 작업이 꺼지면 AWS 에서
  돌기 시작해 거절만 받는다. 그 원장 줄은 호스트 내보내기와 AWS 가져오기로 한 번 옮기고(ADR-0616 A4), 이 릴리스가 산 뒤 다음
  릴리스가 작업·유닛·명령을 지운다.
- 레인은 rt.molit 원천 열둘의 가져오기가 끝날 때까지 아무것도 싣지 않는다(`ledger_pool::awaiting_import`, `waiting`): 먼저 실은
  API 의 달을 뒤에 실은 옛 일괄 내보내기가 덮어쓰지 않게 하기 위해서다.
- 생성기의 호스트 작업 규칙은 권한과 같게 센다: Bronze 만 쓰는 수집기(`collect` 무리)의 변이 Lakekeeper 표로 들어가도 그것은
  적재의 계보이고 카탈로그를 열지 않는다. 표를 읽거나 Silver·Gold 무리로 쓰는 호스트 작업은 여전히 거절한다.
- 검토 큐(`gold.lineage_review_queue_versions`, `lineage_derive` 멈춤 풀기)는 B2(HUB)와 B3 가 모두 산 뒤 따로 한다.
- 12-04 첫 대량 적재(W121g, 코디네이터 A): 개체마다 커밋하던 적재가 커밋마다 읽기 계획에 manifest 하나를 더해 개체 시간이
  커밋 수에 따라 늘었다(처음 3.5 초, 커밋 340 번 뒤 24 초; iceberg-rust 0.11 은 fast append 뿐). 이제 RT 도 다른 레인처럼
  패스마다 표당 커밋 하나(`TablePass`, 거부된 줄의 표가 먼저)이고, 패스는 (dataset, month) 마다 내보내기 하나만 받는다(같은
  달의 다음 것은 다음 패스). `max_objects` 는 AWS 측정에서 나온다: (패스 예산 − 패스 자체 일) ÷ 개체 p90 = 282.

## 2026-12-03 덧붙임: 검토 큐는 이름을 바꿀 때 옮긴다 (코디네이터 결정 B)

S 의 릴리스부터 모든 aws-apply 가 Lakekeeper 조정기에서 멈췄다: 조정기는 이름 등록부를 따르는 이름만 만들고
(ADR-0626 규칙 7, G3), `gold.lineage_review_queue_versions` 의 `versions` 를 거절해 59 표 모두와 그 권한, 그 뒤의 플랫폼 적용(레인,
원장 들이기, 코드 위치)이 서지 못했다. 그래서 검토 큐는 Lakekeeper 묶음에서 빠지고(58 표) Basin 에 남는다. 그것을 쓰는 단 하나의
작업 `lineage_derive` 는 RT·HUB 전환까지 멈춰 있으므로 잃는 것이 없다: 그 전환이 은퇴한 Spark 큐 표(`gold.lineage_review_queue`,
`not_recreated`)의 계약을 지우고 이름을 `gold.lineage_review_queue` 로 바꾸며 표를 옮긴다. 같은 종류가 다시 적용에서 드러나지 않게,
조정기의 검사(`lakehouse_catalog_reconcile::validate`)를 생성된 선언 그대로에 돌리는 시험이 PR CI 에 있고, 정의가 바뀌면 그 시험의
크레이트가 골라진다(`tools/ci/change-scope.json` crates.reads).


## 2026-12-03 덧붙임: Basin 이사 B4a — 산업단지 Silver (W121f, 코디네이터 결정)

- `silver.industrial_complexes` 가 `catalog: lakekeeper`. 그 적재 `silver_industrial_complexes`(호스트에서 W123g 때 꺼짐: 입력을 쓰는
  쓸기·ILIS 주소 수집이 AWS 로 갔다)는 같은 id 의 AWS 레인 `run-industrial-complex-silver`(medium, handoff)이다. Spark 가 없는
  적재라 옮기기만 한다: 호스트 스크립트의 네 걸음(입력 계획 → 주소 해석 → 내보내기 → DuckDB 적재)을 한 프로세스에서 한 실행
  폴더로 돌고, 모든 입력이 기록돼 있거나 바뀐 단지가 없으면 `unchanged`.
- 카탈로그는 레인의 Lakekeeper 클라이언트로 연다(`CatalogSettings::from_env()?.rest_catalog()`, #1902 의 부류).
- 표는 최종 이름 `silver.industrial_complex` 로 옮긴다(이름 등록부 규칙 7, 조정기는 옛 이름을 만들지 않는다; 등록부의 바꿀
  목록에서 그 줄을 지운다). Basin 의 실물 모양 원장과 Basin 을 읽는 손 스모크의 기본 표는 옛 이름 그대로다.
- B4 의 나머지(행정·산단 경계 넘김, 그 제공 Gold 둘, 장소 식별 발행, 필지 제공 Gold, 지도 편집 접기)는 Spark 를 DuckDB 로 옮기는
  일이라 따로 한다.

## 2026-12-04 덧붙임: S 재구축의 첫 AWS 실행이 드러낸 다섯 부류 (W121e)

S 의 적재를 AWS 에서 처음 돌리자(12-03 13:17–14:29Z) `registered_factory` 만 통과했다. 원인 다섯은 모두 호스트에서는 가려지던
것이고, 각 부류를 공유 지점에서 닫는다.

- **지평이 재구축을 막았다**: `plan-silver-load-objects` 는 보존(30일)−2일보다 오래된 객체를 비교하지 않는다(만료된 스냅숏이
  적재 기록을 가져가므로). 새로 지은 표는 기록을 잃은 적이 없는데도 `silver.legal_dong_code` 의 284 객체를 모두 건너뛰어 표가
  비었고, 그 표를 읽는 적재가 줄줄이 실패했다. 이제 표가 첫 스냅숏을 아직 지니면(부모 없음, 또는 스냅숏 없음) 모든 객체를
  비교한다(`kept_lineage`).
- **창이 지평 밖**: 변동연혁 계약의 `window_days` 45 는 지평(28)보다 길어 실행 때 거절됐다. 7 로 두고, 모든 계약의
  `window_days` 가 지평 안인지 시험이 계약을 훑는다.
- **표 이름이 slug 에서 나왔다**: 파일 데이터 적재는 표를 `silver.<slug>` 로 지었는데 S 가 행정동 세 표의 이름을 바꿨다. 계약의
  각 파일 항목이 제 표를 이름하고, 적재는 그것이 도메인의 파일 데이터 표인지 확인한다.
- **Bronze 를 쓰기 키로 읽었다**: Silver refresh 내보내기(제목·HUB·땅)가 Bronze 입력을 쓰기 키로 열었다. 호스트의 쓰기 키는 버킷
  전체라 가려졌고, AWS 레인의 쓰기 키는 제 쓰기 접두뿐이다. Bronze 입력은 읽기 키로 연다(ADR-0152, `bronze_reader`); 호스트
  유닛도 읽기 키를 지닌다(`runtime-secrets.contract.json`).
- **카탈로그 토큰이 갱신되지 않았다**: iceberg-catalog-rest 0.11 의 OAuth2 세션은 첫 토큰을 계속 쓴다(자동 갱신 없음). 레인 토큰은
  60분이라 61분 걸린 `parcel_boundaries_silver` 가 커밋에서 401 로 실패했다. 우리 `AuthManager` 가 JWT `exp` 2분 전에 세션을 새로
  만든다.

## 2026-12-03 덧붙임: Basin 이사 B1 — V-World 땅 Silver 아홉 표 (W121d, 코디네이터 결정)

남은 Basin 표는 입력의 층 순서대로 묶어 옮긴다(코디네이터 12-03): B1 땅 Silver, B2 건축 HUB Silver, B3 RT 와 검토 큐,
B4 장소 식별·경계(Spark → DuckDB), B5 Gold(Spark → DuckDB), 인텔리전스는 마지막. AWS 는 Basin 을 읽지 못하므로 작성 작업은 그
입력이 모두 Lakekeeper 에 있을 때만 옮긴다. B1 의 입력(`silver.legal_dong_code`·`silver.legal_dong_code_change`)은 S 가 옮겼다.

- 표 아홉(`silver.land_characteristic`·`land_forest_ledger`·`land_individual_price`·`land_ownership`·
  `land_right_registration`·`land_transfer_history`·`land_use_plan`·`land_use_zone_area`·`land_use_zone_code`)이
  `catalog: lakekeeper`, 그 적재 `silver_refresh_land_*` 는 같은 id 의 AWS 레인(`run-silver-refresh`, `LANE=<호스트 유닛의 인스턴스>`,
  `handover: none`, xlarge — 호스트 가족의 16G 상한과 13.3–13.4G 측정, 제목 적재와 같은 크기)이고 호스트 작업은 꺼진다. 다음
  릴리스가 살아 있으면 `aws_jobs` 로 옮긴다(ADR-0132 두 단계).
- 땅 적재의 변환은 객체마다 변환물을 R2 의 원천 계약 `handoff_prefix`(`work/vworldkr__land_*`)에 쓰고 DuckDB 가 그 자리에서
  읽는다(ADR-0599). 레인은 그 접두 하나를 쓰고 읽는다(코디네이터 12-03 선택 a): 레인 범위 시험은 레인이 쓰는 표의 원천 계약에서
  그 접두를 끌어내며, 손 목록은 없다. B2 의 HUB 조각 접두도 같은 규칙이다.
- 공인중개사 둘(`silver.real_estate_broker_office`·`_member`)은 B1 에서 뺀다: 두 레인이 같은 handoff 접두를 함께 쓰고 표는
  아직 `contract_only`(Basin 에 데이터 없음)다.
- 입력이 바뀌면 도는 호스트 작업의 공급자 규칙은 AWS 로 옮긴 작업 전부(`job_specs.on_aws`: `aws_jobs` 와 레인의 꺼진 호스트
  작업)가 쓰는 것을 센다(`written_on_aws`). 옮기는 릴리스에서 `zoning_tile_bake` 가 공급자 없음으로 거절되던 것을 막는다.
- Silver refresh 레인 목록(test_job_specs)도 작업 목록에서 읽는다: 옮길 때마다 고치던 손 목록의 부류(#1961)다.
- 재구축은 Bronze 에서 다시 짓고 T17 로 비교한다(시도 하나: 11, `pnu`). Basin 의 마지막 커밋은 11-04(토지이동) ~ 11-24(토지특성)
  이고, 아홉 표 모두 by-PNU 묶음·제공 문서·용도지역 타일이 읽는다.

## 2026-12-03 덧붙임: Basin 이사 B2 — 건축 HUB Silver 마흔두 표 (W121e, 코디네이터 결정)

B1 과 같은 꼴이다. 입력(HUB Bronze·법정동 두 표·`silver.sigungu_crosswalk`)은 이미 AWS 와 Lakekeeper 에 있다.

- 단독 레인 스물(`silver_refresh_building_*`·`silver_refresh_housing_permit_basis_outline`, 제목 적재는 S 가 옮겼다)과 가족 한 레인
  (`silver_refresh_hub_lane_family`, 한 실행이 가족 표 스물둘을 싣는다, ADR-0551)이 같은 id 의 AWS 레인(`run-silver-refresh`,
  `LANE=<호스트 유닛의 인스턴스>`, `handover: none`, xlarge)이 되고 호스트 작업은 꺼진다. 표 마흔둘이 `catalog: lakekeeper` 다.
- 가족의 작업과 표는 가족 계약에서 생성되므로(`declared_definitions.family_definitions`) 전환도 생성기가 한다. 레인 범위
  시험은 가족 레인의 handoff 접두를 가족 계약에서 끌어낸다(`work/hubgokr__<lane>`, `hub_lane_family.rs` 와 같은 규칙).
- 조각 레인은 B1 의 규칙대로 제 원천 계약의 handoff 접두를 쓰고 읽는다. 원천 계약에 handoff 접두가 없는 레인(전유부)은
  Bronze 만 읽는다.
- 층별 적재(`building_register_floor`, `silver.building_register_floors`)는 B2 에 없다: 변환이 호스트의 제어 컨테이너에서
  호스트 DB 를 읽는 순환이라 AWS 명령이 따로 필요하다. 그 표는 옮길 표를 읽지 않으므로 호스트에 남아도 막히지 않는다.
- 옮긴 작업을 이름으로 박던 시험 둘(입력 작성자가 꺼진 경우, 다시 거는 시작)은 작업 목록에서 대상을 고른다(#1961 의 부류).
- 호 두 표는 이름 등록부의 마지막 낱말 단수 규칙(root ADR-0626 규칙 7)에 따라 최종 이름으로 옮긴다:
  `silver.building_register_units` → `silver.building_register_unit`, `_unit_areas` → `_unit_area`(등록부의 바꿀 목록에
  있던 이름, 그 두 줄을 지운다). 규칙이 옳다(한 행의 단수 명사); 조정기가 옛 이름을 만들지 않는다(G3). 규칙을 어기지 않는
  옛 이름(`_ledger`·`_history`·`_master`)은 B1 처럼 그대로 두고 바꿀 목록에 남는다. Basin 의 실물 모양 원장은 옛 이름 그대로다.
- 레인의 실행 역할 이름은 계약의 `role` 에서 짓되 IAM 의 64 자 상한을 넘으면 앞 55 자와 전체 이름 sha256 의 앞 8 자로
  줄인다(CDK 의 고유 이름 규칙). 두 스택(`infra/aws` `collect.tf`, `infra/aws-lakekeeper` `identity.tf`)과
  `collect_lane.lane_role_name` 이 같은 식이고, 시험이 모든 레인 이름이 64 자 안에 들고 겹치지 않음을 본다(사고: B2 의 계획이
  `...-silver-building-maintenance-regular-inspection-history` 74 자를 거부).

## 2026-12-04 덧붙임: Basin 이사 B5a(1) — 입력이 모두 Lakekeeper 에 있는 판 Gold 여섯 (W129, 코디네이터 결정)

B5(Gold)의 나눔(코디네이터 승인 12-03): B5a 판을 쌓는 DuckDB 빌드 열일곱을 옮기고, B5b `_versions` 후계가 서빙하는 Spark Gold
다섯을 은퇴시키고, B5c 나머지를 Spark 에서 DuckDB 로 옮긴다. Gold 는 제 입력이 Lakekeeper 에 있을 때만 옮긴다(한 레인은 한
카탈로그를 읽는다). 이 덧붙임은 입력이 이미 모두 옮겨진 여섯이고, 규칙 7(root ADR-0626)의 최종 이름으로 옮긴다:
`gold.complex_catalog_versions` → `gold.industrial_complex_profile`, `gold.parcel_building_permits_versions` →
`gold.parcel_building_permit`, `gold.parcel_demolitions_versions` → `gold.parcel_demolition`, `gold.parcel_energy_versions` →
`gold.parcel_energy_use`, `gold.parcel_register_masters_versions` → `gold.parcel_register_master`,
`gold.parcel_sub_parcels_versions` → `gold.parcel_sub_parcel`. 옛 Gold 의 계약이 짝 이름을 말하고(`twin`, 종류 줄은
`versions_twin`, root ADR-0626 덧붙임 2026-12-04), ODCS 파일과 모든 독자가 새 이름으로 옮기며 `renames` 의 여섯 항목을 지운다. 나머지 열하나는 B4 의 장소 식별·서빙 경계 표나
B5c 의 Spark Gold 를 읽으므로 그것들 뒤에 옮긴다.

- AWS 명령 하나 `run-gold-versions`: 호스트의 `gold-versions-build.sh <lane>` 이 하던 일(레인의 `build-*-versions` 를 요약 파일과
  함께 돌리고 그 요약에서 결과를 읽기)을 한다. 빌드 명령은 레인 계약의 `environment.BUILD` 가 이름 짓고, 이 명령의 자식으로 이
  run 의 환경(레인의 카탈로그 클라이언트·표 목록)에서 돈다(계보 레인의 걸음과 같은 꼴). 요약은 run 의 출력 폴더에 있고 Dagster 에는
  이 명령만 Pipes 로 보고한다(`committed` → changed, `unchanged` → unchanged). 호스트의 넘겨받기 판정은 옮기지 않는다: 옮기는
  레인은 모두 이미 제 `_versions` 표를 서빙한다(by-PNU 레인의 `gold_table`).
- 레인은 같은 id, `handover: none`, `state: table`, xlarge(호스트 측정 정점이 MemoryMax 8G 를 따라 2.9–7.4 GB, 단계 디스크 시도
  하나 ~2.9 GB), Bronze·work 접두 없음(표만 카탈로그 자격으로 읽는다). 호스트 작업은 꺼지고 자산 조정기의 `reconciles` 에서 빠진다
  (AWS 레인은 Dagster 가 입력으로 시작한다).
- 다시 짓기: Lakekeeper 의 빈 표에서 첫 run 이 모든 키를 짓는다(기준 커밋 없음). 비교는 T17(시도 하나, 해석한 값)이다.
- 이 표들을 읽는 by-PNU 굽기·산단 적재는 호스트의 `host_scope collection` 밖이라 지금 어디서도 돌지 않는다; 이 덧붙임은 그것들을
  옮기지 않는다.

## 2026-12-04 덧붙임: 산업단지 정본 표도 한 번 옮기고 호스트에서는 읽기 전용 (W130, 코디네이터 결정)

- **왜:** 호스트 범위가 11-27 부터 `collection` 이라(ADR-0625) 파생 작업 `industrial_complex_canonical_load` 는 호스트에서 돌지 않는다.
  그 적재가 쓰는 `catalog.industrial_complex` 는 그날부터 멈춰 있다. 입력 Gold(`gold.industrial_complex_profile`)는 Lakekeeper 로
  옮겨 AWS 레인만 읽으므로(W129), 적재도 AWS 레인이 되고 RDS 의 `foundation` 에 쓴다.
- **행 옮기기:** 관리자 표와 같은 길이다. `steward_ledger_move` 를 `table_move` 로 넓혀, 옮기는 표 묶음을 `MOVES` 한 목록에 둔다.
  묶음 `industrial-complex` 는 `industrial_complex` 와 `industrial_complex_retired_id`(ADR-0250 의 옛 id 원장)이다. 호스트 실측(12-04,
  읽기 전용): 단지 1,442 행(보관 0, 마지막 고침 11-08), 옛 id 1,442 행. 단지 id 를 참조하는 다른 catalog 표 아홉은 모두 0 행이라
  함께 옮길 것이 없다(참조하는 PostGIS 거울은 옮기지 않고 은퇴한다, 사장 12-04).
  호스트 작업 `bronze_ledger_export` 가 묶음마다 한 번 `control/evidence/ledger_move/<날짜>-<묶음>.jsonl.gz` 를 만들고, AWS 배포의
  원장 들이기가 한 트랜잭션으로 넣는다(이미 있는 행은 그대로, 두 번째는 아무것도 넣지 않음). 내보내기 머리의 행 수와 들이기가
  넣은 행 수를 함께 찍는다(옮기기 전후 수).
- **왜 다시 짓지 않고 옮기나:** id 는 공식 코드에서 나오므로(ADR-0250) Gold 에서 다시 지어도 같다. 하지만 빈 표에 적재하면
  1,442 개의 '생성' outbox 사건을 다시 낸다. 호스트가 이미 알린 사건이다. 그리고 각 행의 `created_at`·`version` 과 옛 id 원장은
  Gold 에 없다. 그래서 호스트의 표를 옮기고, AWS 적재는 그 위에서 이어서 바뀐 행만 고친다.
- **호스트 읽기 전용:** `infra/compose/stewardship-read-only-here.sql` 을 `moved-tables-read-only-here.sql` 로 넓혀 두 표의 쓰기를
  `foundation_api` 에서 거둔다. 더니어는 단지를 읽기만 중계한다(`consoles/dawneer/server/src/relay.rs`). foundation-api 의 단지 고치기·보관
  경로는 호스트에서 거절된다. 직원 평면이 AWS 로 가면 쓰기가 돌아온다.
- **막는 부류:** 연결되지 않은 두 원장에 같은 표가 쓰이는 것. `orchestration/tests/test_table_move.py` 가 `MOVES`·호스트 거둠·
  마이그레이션의 표 이름을 맞추고, 내보내기는 쓰기 권한이 남아 있으면 실패한다.
- **다음:** AWS 레인 `industrial_complex_canonical_load` 는 W129 의 Gold 이사(#2021·#2023) 위에 따로 선다. 그 레인은 RDS 의 표가
  비어 있으면 아무것도 쓰지 않고 기다린다(ADR-0616 §7: 빈 상태에서 시작하지 않음).

## 2026-12-04 덧붙임: Basin 이사 B5 — 판 표를 굽는 by-PNU 묶음 레인의 굽기를 AWS 레인으로 (W129, 코디네이터 결정)

B5a(1)의 다섯 종류 표를 굽는 작업(`by_pnu_parcel_{building_permits,demolitions,energy,register_masters,sub_parcels}_bake`)은
호스트의 `host_scope collection` 밖이라 어디서도 돌지 않았다. 굽기와 서빙 내보내기도 B5 이다(코디네이터 12-04).

- AWS 명령 하나 `run-by-pnu-bake`: `by-pnu-serving-bake.sh <lane>` 의 묶음 레인 길(상태 → 변경 집합 → PNU 앞자리 조각 내보내기의
  재시도·쪼개기 → 발행 → 대체된 세대 정리)을 같은 발행기 명령을 자식으로 잇는다. 레인의 표가 판 표가 아니거나(필지·건물 패널의
  Spark 변경 집합) 다른 레인의 문서를 따르는 레인은 호스트의 것으로 남는다.
- 레인은 같은 id, `LANE=<묶음 레인>`, large, 쓰기는 종류의 서빙 폴더(`serving/parcels/<kind>/`)뿐, 원장 DB 없음. 끊긴 run 이 이어
  갈 것(목표 세대, 조각 계획, 조각 요약)은 레인의 상태 객체다.
- 운영자의 전량 굽기는 사람이 띄운 run 의 태그 `perfectory-platform/full-bake-reason` 이다(호스트 콘솔의 요청 파일 대신). 옮긴 표는
  Lakekeeper 에서 다시 지어 서빙 묶음이 가리키던 Basin 스냅숏이 없으므로, 첫 굽기는 이 태그로 띄우는 전량 세대다.
- 판 맞춤 관문(ADR-0291 §3): 필지 원천 계약의 승격이 하나뿐이면 모든 Gold 와 타일이 그 판에 있으므로 열린다. 둘 이상이면 Basin 의
  Gold 와 호스트 타일 굽기 상태를 읽어야 해 AWS 레인은 닫힌 채 실패한다(아무것도 발행하지 않는다) — 필지판과 타일이 옮겨질 때까지.

## 2026-12-05 덧붙임: 옮기는 표 묶음은 계약 하나, 들이기는 그 계약을 따른다 (W130)

12-04 의 산업단지 묶음은 들이기가 제때 돌아 넣어졌다(RDS 실측 1,442 + 1,442). 그러나 들이기는 `ledger_sources` 나 가져오는 코드가
바뀔 때만 돌아서, 그것을 더한 적용보다 늦게 내보낸 묶음은 다시 들일 길이 없었다. 그래서 묶음을 `config/table-moves.contract.json`
하나에 두고(`table_move.rs` 가 컴파일 때 읽음), 들이기는 그 파일이 바뀌면 돌며 내보내기가 아직 없는 묶음이 있으면 실패해 다음
적용에서 다시 돈다(출처와 같은 규칙). 호스트 읽기 전용 SQL 과 마이그레이션 표 이름은 `test_table_move.py` 가 그 계약과 맞춘다.

## 2026-12-04 덧붙임: Basin 이사 B4b — 필지 등록부 (W121g, 코디네이터 결정 A)

`silver.parcel_registry` 가 Lakekeeper 로 간다: place_id 쌍둥이(`place_id_release_stage`)가 읽는 두 표 중 하나다.

- **식별은 상태다(코디네이터 12-04, A).** 등록부와 행정 경계는 제공되는 id 를 지닌다(번호가 바뀐 필지·동은 앞의 id 를 계보로
  물려받는다). Basin 의 이력이 어디서 시작했는지 아무 데도 적혀 있지 않으니 Bronze 에서 다시 지으면 제공되는 id 가 나오지 않는다.
  그래서 두 표는 Basin 에서 이력째 스냅샷마다 옮기고(append-only), 옮긴 뒤 비교한다(T17: 스냅샷마다 행 수, id 집합, 현재
  스냅샷의 키마다 id). 계약 `config/lakekeeper-prod.contract.json` `migrated_state` 가 그것을 적고, `rebuild-table.py` 는 두 표를
  거부한다(시험). 옮기는 도구는 인수 단계 `lake-migrate-history <표>`(`probe.sh operator`, 오래 걸리면
  `PROBE_WAIT_MINUTES`)다: Basin 스냅샷을 순서 번호대로 하나씩 커밋으로 되풀이하고(append 는 그 스냅샷이 더한 파일의 행,
  내용을 바꾸지 않는 replace 는 해시만 확인, 앞 상태가 만료된 태그 상태는 행 차집합), 상태마다 행 수와 해시(행 해시의 합)를
  맞춘 뒤, 두 머리에서 T17 을 한다. 중간에 멈추면 사본이 같은 상태에서 이어 간다. 로컬에서 Basin 만 읽어 행정 경계 세
  상태(10,134 → 15,201 → 20,268)와 등록부 첫 append(파일 206개, 361행 = 요약)를 맞춰 보았다.
- 레인 `parcel_registry` 는 그 복사와 T17 이 끝날 때까지 멈춰 둔다(`paused`): 채워지는 중인 등록부에서 걸음을 하면 아직
  닿지 않은 시도를 bootstrap 한다. T17 다음 PR 이 멈춤을 푼다.
- 12-05 복사(W121g): Basin 의 18 상태를 하나씩 커밋, 상태마다 행·해시가 맞았고, 두 머리의 T17 — 5,288만 1,152 행, 행 해시,
  열마다 수·해시, id 집합, 키마다 id — 이 같았다(인수 작업 8d4d6a8d). 레인의 멈춤을 푼다.
- 적재는 같은 id 의 AWS 레인 `parcel_registry`(`run-parcel-registry`, `handover: none`, large)다. 앞으로만 간다: 표가 비어
  있으면(옮기기 전) 기다리고(`waiting`), 아니면 호스트 순환(`parcel-registry-cycle.sh`)이 제공 판에 대해 하던 것, 곧 비어 있는
  시도의 bootstrap 과 제공 판에 이르지 않은 지역의 advance(계보 짝 `silver.parcel_lineage` 위)를 한 프로세스에서 한다.
  카탈로그는 환경이 이름한 것(`CatalogSettings`, #1902 의 부류)이다. 크기는 호스트 유닛의 3G 상한에서(측정 없음) large, 첫 run
  을 재서 고친다.
- 후보 판 앞당기기는 호스트 작업 `parcel_edition_readiness` 의 `readiness.json` 을 읽어 이번에 빠진다: 그동안 등록부는 계약이
  판을 제공한 뒤 따라간다(판은 대략 한 달에 한 번 바뀐다). 그 작업은 필지 판 승격 제어기(승격 원장, by-PNU 굽기 기록, 타일 굽기
  일지, 콘솔의 승격 요청)라 그 입력이 AWS 로 간 뒤(W129 의 굽기 레인, W130 의 직원 평면) 통째로 옮기고, 그때 앞당기기를 되살린다.
  다리는 놓지 않는다(코디네이터 12-04, 정리 장부).

### B4c — 읍면동 경계 (`silver.administrative_boundary`, W121g)

- 이름: `silver.administrative_boundaries` 를 규칙 7 의 단수 `silver.administrative_boundary` 로 바꾼다(이름 작업 목록에서
  지운다). Basin 의 원본은 옛 이름 그대로이고 `migrated_state` 의 `basin` 이 그것을 이름한다.
- 옮긴 상태다(코디네이터 12-04, A): 표는 Basin 에서 이력째 옮기고(`lake-migrate-history`, 세 상태), 레인은 앞으로만 간다.
- 적재는 같은 id 의 AWS 레인 `admin_boundary_release`(`run-administrative-boundary`, medium)다. 호스트 `admin-boundary-release.sh`
  의 1-6 단계(`rounds.py`, `convert.sh`, `merge.py`, Spark 인계)를 출판기 하나로 옮겼다: 원장에서 원천의 ZIP 을 읽어 구성원 이름의
  가장 새 회차를 고르고, 표가 가진 회차면 끝, 시도 ZIP 은 공유 shapefile 읽개(EPSG:4326, `.cst` 인코딩을 읽게 고침)로 읽어 가장 새
  코드 목록에 맞춰 합치고(빠진 시도가 있으면 기다림), id 는 표의 가장 새 회차·변경표의 짝과 정정·제공 판의 지번 수로 잇는다.
  기하는 DuckDB 공간(GEOS `MakeValid` 뒤 다각형만 다중 다각형으로)이 만든다: `ogr2ogr -makevalid -nlt PROMOTE_TO_MULTI` 와
  서울 202611 의 467 동에서 꼭짓점 수가 모두 같고 면적 차는 5e-12 다(2026-12-04, 로컬에서 Basin 만 읽어).
- 레인은 복사의 T17 까지 멈춰 둔다. 호스트 작업 셋은 꺼진다(`enabled: false`): `admin_boundary_release`(새 회차는 이 레인),
  `map_edit_fold_admin`(행정 경계 편집 접기, B4 의 남은 이식), `gold_place_id_versions_build`(W129 의 AWS 레인). 그사이의 틈은
  정리 장부의 행이다(다리 없음, 사장 12-04). 호스트 코드는 AWS 레인의 첫 회차가 맞은 뒤 지운다.

- 호스트 작업이 꺼지면서 그 끝의 Spark `place_id_release_to_gold.py`(옛 `gold.place_id_*`)도 멈춘다: `*_versions` 쌍둥이가
  이어받는다(W129, B5).
- 작업의 간선에 `silver.parcel_lineage` 읽기를 넣었다(적재가 그 머리를 읽는데 빠져 있었다): 생성기가 그 select 권한을 준다.
- `lineage_derive` 의 멈춤을 푼다: 그 사유(`silver.real_transaction`·`silver.land_transfer_history` 가 Lakekeeper 로 감)를 B1·B3 가
  풀었다. Lakekeeper 의 `silver.parcel_lineage` 는 아직 비어 있어 등록부의 advance 는 그것이 채워진 뒤에 일어난다.
- 레인은 원장 DB 를 열지 않는다(`ledgerless_lanes`).

## 2026-12-04 덧붙임: Basin 이사 B5b — 토지소유 레인의 넘겨받기, 판 표가 옛 Gold 의 이름을 갖는다 (W129, 코디네이터 결정)

`by_pnu_parcel_ownership_bake` 는 Spark Gold `gold.parcel_ownership` 을 굽고 있었다(레인 줄에 `gold_table` 없음). 은퇴는 곧 넘겨받기다
(ADR-0564 §6-4, 코디네이터 12-04): 레인 줄이 `gold_table` 과 `versions_twin` 을 판 표로, Spark 작업 `gold_parcel_ownership_rebuild`
은 영구히 끄며(간선 없음, 릴리스가 산 뒤 지움), 판정은 호스트 스크립트 대신 T17(옛 Spark Gold 대 판 표의 현재 행, 시도 하나와 결과 검사)이다.

- 등록부의 최종 이름이 옛 이름과 같다(`gold.parcel_ownership_versions` → `gold.parcel_ownership`; place_id·경매·공매·실거래·필지판도
  그렇다). 그런 옛 Gold 는 판 표의 모양을 내는 계약일 뿐 제 표가 아니다(`not_recreated`): 계약 목록에서 빠지고, 그래프에서 옛 노드와
  그 간선이 빠진다. 짝 질문은 그 이름 자신을 답한다.
- 계약 산출물의 판 표는 `row_versions.replaces` 로 제가 판을 쌓는 Gold 를 말하고(`lakehouse_domain::replaced_of` 에서 렌더링),
  `platform_contracts.versions_pairs` 는 그것만 읽는다 — 옛 Gold 가 산출물에 없어도 짝이 남는다.
- 빌드와 굽기는 B5a 의 두 레인 명령(`run-gold-versions`, `run-by-pnu-bake`)이다. 옮긴 표는 Lakekeeper 에서 다시 지어 첫 굽기는
  전량 굽기 태그를 단 사람의 run 이다. 경매·공매·실거래는 B4 의 place_id 뒤에 같은 꼴로 간다.

## 2026-12-04 덧붙임: Basin 이사 B5 — 산단 프로필 edge 내보내기를 AWS 레인으로, 정본 적재는 서비스 이전과 (W129, 코디네이터 결정)

- `industrial_complex_edge_export`(`export-industrial-complex-gold-profiles`)는 같은 id 의 AWS 레인이다: 카탈로그는
  `lakehouse_catalog::catalog_from_env`, 표 파일은 `TableReader`(Lakekeeper 모드의 vended 자격)로 읽고, 결과(새 색인 세대면
  changed)를 Pipes 로 보고하며, 쓰기는 프로필 관문의 객체 뿌리(`serving/industrial_complex/profile/`)뿐이다.
- `industrial_complex_canonical_load` 는 서빙 Postgres 에 쓰므로 서비스 이전(W130)과 함께 간다(코디네이터 12-04 (a)).
- 막는 것: opengrep 규칙 `a-run-opens-its-catalog-from-its-settings` 가 `IcebergRestCatalog::new` 의 새 호출을 거부한다(지금
  호스트 호출처는 줄기만 하는 목록).

## 2026-12-08 덧붙임: 검토 큐가 계보 레인과 함께 Lakekeeper 로, 판 표가 옛 큐의 이름을 갖는다 (W121g)

2026-12-03 덧붙임(결정 B)이 남겨 둔 일이다. `lineage_derive` 의 멈춤을 푼 뒤(B4b) 그 run 은 12번 모두 검토 큐를 만들다 멈췄다:
`gold.lineage_review_queue_versions` 가 Lakekeeper 에 선언되지 않아 레인의 권한 밖이었다(`NamespaceNotFound`).

- 판 표는 은퇴한 Spark 큐의 이름 `gold.lineage_review_queue` 를 갖는다(ADR-0626 규칙 7: 도메인의 `twin`, B5b 와 같은 모양). 옛
  Spark 큐의 계약(`not_recreated`)과 자산은 지우고, 이름 바꾸기 목록에서 뺀다. 정의의 자산은 `catalog: lakekeeper` 이고 쓰는 레인은
  `lineage_derive` 하나다.
- 큐의 칸은 도메인 상수(`GOLD_LINEAGE_REVIEW_QUEUE`)에서 읽는다: 그 이름으로 찾으면 이제 판 표의 계약이 나온다.
- 상태는 옮기지 않는다: 큐는 계보와 스튜어드 결정에서 다시 셈하는 파생 표다(식별 표가 아니다, 코디네이터 결정 A 의 범위 밖). 첫
  AWS 빌드가 빈 표에 지금의 항목을 한 판으로 붙인다. Basin 의 옛 판 이력은 동결된 Basin 에 그대로 있다.

## 2026-12-08 덧붙임: 읍면동 경계를 이력째 옮겼다 — 경계 레인 멈춤 해제 (W121g, 코디네이터 결정 A)

읍면동 경계를 Basin 에서 이력째 옮겼다(`lake-migrate-history silver.administrative_boundary`, acceptance 태스크
fc559a46): 세 상태(10,134·5,067·5,067 행)를 차례로 붙여 각 상태가 Basin 의 그 상태와 같고, 머리의 T17 이 같다(20,268 행, 모든 행의 해시,
id 집합, 키마다 그 id, 열마다 개수·해시). 그래서 `admin_boundary_release` 의 멈춤을 푼다: 레인은 이 표에서 앞으로만 간다.

## 2026-12-09 덧붙임: Basin 이사 B5 — place_id 판 빌드를 AWS 레인으로, 판 표가 옛 Gold 의 이름을 갖는다 (W129)

입력 셋(`silver.parcel_registry`, `silver.administrative_boundary`, `silver.legal_dong_code_change`)이 모두 Lakekeeper 에 있다
(B4b, B4c). `gold_place_id_versions_build` 는 B5b 의 꼴로 넘겨받는다.

- 판 표 둘이 옛 Gold 의 이름을 갖는다(`gold.place_id_registry`, `gold.place_id_bridge`). 그래프에서는 옛 노드 id 가 판 표의 것이 되고
  (소비자 간선 그대로), `_versions` 노드와 Spark 릴리스의 간선은 빠진다.
- 빌드는 그림자가 아니다: 입력을 그 머리에서 읽는다(`planned_inputs`). 입력에 판이 아직 없으면 run 은 기다린다고 요약에 적는다.
  Spark 릴리스는 B4 에서 이미 꺼졌다 — Basin 의 옛 place_id 표는 그때의 판에 머물고, 호스트에 남은 Spark Gold 셋(경매·공매·실거래)은
  저마다 옮겨질 때까지 그것을 읽는다.
- 변경 기록(`gold.place_id_changelog`)은 옮기지 않는다: 읽는 것은 그 Spark Gold 의 `place_id_join.py` 뿐이고, 그들과 함께 은퇴한다.
- 크기는 xlarge(16 GB): 호스트 유닛의 8 GiB 한도가 잰 값이 아니어서(호스트 run 없음) ADR-0574 의 1.5 배로 잡았다. 첫 run 이
  최대 메모리를 잰다.

## 2026-12-10 덧붙임: Basin 이사 B5 — 법원경매 레인 넘겨받기, 판 표가 옛 Gold 의 이름을 갖는다 (W136, 코디네이터 배정)

`gold_court_auction_rebuild`·`gold_court_auction_versions_build`·`by_pnu_court_auction_bake` 는 호스트에서 11-25 이후 얼어 있었다.
입력(법원경매 Silver 스물둘, `silver.parcel_boundary`·`silver.parcel_lineage`·`silver.parcel_lineage_run`, `silver.legal_dong_code_change`,
`gold.place_id_bridge`)이 모두 Lakekeeper 에만 있어 호스트가 닿지 못하기 때문이다. B5b 토지 소유와 같은 꼴로 옮긴다.

- 레인 줄 `parcel-court-auction`: `versions_twin`·`gold_table` = `gold.parcel_court_auction`. 옛 Spark Gold 는 계약 목록과 그래프에서 빠지고
  (`not_recreated`·`renames` 항목도 지움), `takeover_equal` 검사와 옛 표에서 판 표로 가는 그림자 간선도 빠진다.
- 빌드와 굽기는 B5a 의 두 레인 명령이다: `gold_court_auction_versions_build` → `run-gold-versions`(xlarge),
  `by_pnu_court_auction_bake` → `run-by-pnu-bake`(large, 쓰기 `serving/parcels/court-auction/`). 둘 다 원장 DB 를 열지 않는다.
  생성된 선언에서 빌드 레인은 제 표 write·입력 select, 굽기 레인은 select·pin(#2229)이다.
- 시간에 따라 바뀌는 종류라 판 표는 run 의 시각으로 짓는다(그림자일 때처럼 옛 빌드의 시각이 아니다). 그래서 T17(`lake-compare
  gold.parcel_court_auction gold.parcel_court_auction 41`)은 11-25 에 언 Basin 쪽과 행이 다를 수 있다: 그 사이 매각기일이 지난 물건이 빠지고
  새 물건이 든다. 판정은 결과 검사(현재 행 수, 키 유일, 시도의 행이 문서 규칙을 지킴)와, 다른 키가 날짜로 설명되는지다.
- `silver.court_auction_sale_notice` 는 이제 읽는 곳이 없다. 옛 Spark Gold 로 가던 간선은 실제로 읽지 않는 선언이었다(Spark 도 공고 줄만 읽었다).
  판 표로 가는 간선은 `planned` 로 남기고, 회차 상세에 공고 머리를 실을지 적재를 멈출지는 정리 원장의 한 줄로 둔다.
- `gold.parcel_court_auction` 는 Lakekeeper 에 없던 표다. 그래서 조정기는 판 계약으로 새로 만든다.
  #2224 의 검사(`scripts/ci/lakekeeper-migration-check.py`)는 같은 이름의 옛 Basin 계약과 열을 견주어 거부했다.
  이제 그 검사는 base 에서 카탈로그가 가졌던 표만 판정한다(`held_at`: 정의의 `catalog: lakekeeper` 표와 HUB 계열 표). 시험은 이 읽기가 생성된 선언과 같은지 본다.
- Spark `gold_court_auction_rebuild` 는 영구히 끈다(간선 없음, 릴리스가 산 뒤 지움). Spark 생산 파일·시험의 삭제는 T17 뒤 별도 PR 이다.
- 순서: 병합·적용 → 빌드 레인 사람의 run(전량) → T17 시도 하나 → 굽기 레인 전량 굽기 태그 run → 서빙 날짜 확인.

## 2026-12-10 덧붙임: Basin 이사 B5 — 실거래 판 빌드와 굽기를 AWS 레인으로, 판 표가 옛 Gold 의 이름을 갖는다 (W129, 코디네이터 결정)

- **측정(W121g):** 화면의 실거래가 11-23 거래에서 멈췄다.
  - 호스트 `gold_parcel_real_transaction_rebuild`(Spark)는 Basin 의 `silver.real_transaction` 을 읽는다. 이 Silver 는 호스트 실거래 Silver 가 꺼진 11-27 에 멈췄다.
  - AWS 의 `silver.real_transaction` 은 최신이다(거래일 12-08). 그러나 이것을 Gold 로 만드는 것이 없었다.
- **판 빌드:** `gold_parcel_real_transaction_versions_build` 를 AWS 레인으로 옮긴다(`run-gold-versions`, 공유 판 빌드와 `real_transaction_versions_stage`).
  - 토지소유(B5b)와 같은 이름 규칙을 따른다. 판 표가 `gold.parcel_real_transaction` 이라는 이름을 갖고, 옛 Spark Gold 는 그 표의 모양으로만 남는다.
  - Spark 재빌드는 영구히 끈다. 그 재빌드가 함께 짓던 `gold.real_transaction_region_stats` 는 읽는 곳이 옛 Gold 뿐이었으므로 같이 멈춘다. 판 빌드가 문서 안에서 지역 통계를 스스로 계산한다.
- **그림자:** 레인 계약의 `PARTITIONS` 가 시도 하나(대전)만 짓게 한다. 판정 뒤 그 줄을 지워 전국으로 넓힌다.
- **굽기:** `by_pnu_parcel_real_transaction_bake` 를 AWS 레인(`run-by-pnu-bake`)으로 두되 `paused` 로 둔다.
  - 서빙 상태가 가리키는 판은 Basin 표의 스냅샷이고, 새 표에는 그 스냅샷이 없다. 그래서 무인 실행은 `no_comparison_snapshot` 에서 멈춘다.
  - 넘겨받기는 전국 판정 뒤의 일이다. full-bake 사유 태그를 단 실행 하나가 전부를 굽고, 그 PR 이 `paused` 를 푼다.
  - 그때까지 묶음은 호스트가 마지막으로 구운 것(11-23 거래까지)이다.
- **권한:** #2229 의 `pin` 권한과 리비전 고침이 이 굽기에도 그대로 적용된다.
- **재구성 id 는 없다:** Lakekeeper 에는 이 이름의 표가 아직 없다(main 의 선언에 없고, 조정기 drift 도 []). 조정기가 계약에서 처음 만든다. #2238 뒤의 `lakekeeper-migration-check` 는 기준에 Lakekeeper 가 가진 표만 판정하므로, 0 refused 다.

## 2026-12-10 덧붙임: Basin 이사 B5 — 공장·주변시설 판 빌드와 굽기를 AWS 레인으로 (W129, 코디네이터 결정)

- 두 판 빌드의 입력이 이제 모두 Lakekeeper 에 있다.
  - 공장: `silver.registered_factory`, 필지 경계, 법정동 변환, `gold.place_id_bridge`.
  - 주변시설: 공항·역·지하철·학교·대학·상권·IC Silver 일곱, 필지 경계, 법정동 변환, `gold.place_id_bridge`.
- 그래서 B5a(1)(#2021)과 같은 모양으로 옮긴다.
  - 판 표는 규칙 7(root ADR-0626)의 최종 이름을 갖는다: `gold.parcel_factories_versions` → `gold.parcel_factory`, `gold.parcel_nearby_versions` → `gold.parcel_nearby_facility`. `renames` 의 두 항목을 지우고, 레인 줄에 `versions_twin` 을 둔다.
  - 판 빌드 둘(`gold_parcel_factories_versions_build`, `gold_parcel_nearby_rebuild`)은 `run-gold-versions` AWS 레인으로 간다.
  - 굽기 둘은 `run-by-pnu-bake` AWS 레인으로 가되, 새 표의 첫 빌드를 Basin 표와 비교(T17, 시도 하나)할 때까지 `paused` 로 둔다. 서빙된 Gold 가 옛 이름을 가리키므로, 푸는 PR 뒤의 첫 실행은 넘겨받기로서 묶음 전부를 한 번 굽는다.
  - 호스트 작업 넷은 끄고, 자산 조정기 `reconciles` 에서 뺀다.
- 새 이름은 Lakekeeper 에 처음 생기는 표라서 재구성 id 가 필요 없다. `lakekeeper-migration-check` 의 결과는 0 refused 다.

## 2026-12-10 덧붙임: Basin 이사 B5 — 공매 레인 넘겨받기 (W136, 코디네이터 배정)

법원경매와 같은 꼴이다. `gold_public_auction_rebuild`(Spark)·`gold_public_auction_versions_build`·`by_pnu_public_auction_bake` 는
호스트에서 얼어 있었다. 입력(온비드 Silver 여덟, `silver.parcel_boundary`·`silver.parcel_lineage`·`silver.parcel_lineage_run`,
`silver.legal_dong_code_change`, `gold.place_id_bridge`)이 모두 Lakekeeper 에만 있기 때문이다.

- 레인 줄 `parcel-public-auction`: `versions_twin`·`gold_table` = `gold.parcel_public_auction`. 옛 Spark Gold 는 계약 목록, 그래프,
  `platform.definition.json` 의 순서 목록, `not_recreated`·`renames` 에서 빠진다.
- 빌드 `gold_public_auction_versions_build` → `run-gold-versions`(xlarge, 단계 `onbid_kind_stage.rs`). 굽기 `by_pnu_public_auction_bake` →
  `run-by-pnu-bake`(large, 쓰기 `serving/parcels/public-auction/`). 원장 DB 를 열지 않는다. 생성된 선언에서 빌드는 입력 열셋 select 와
  제 표 write, 굽기는 select·pin 이다.
- ADR-0432 의 Trino 공개 검사 `rounds_carry_their_media` 는 옛 Spark 표에 붙어 있었다. 표와 함께 지운다. 같은 규칙은 이미 생산자의
  결과 검사다(`onbid_kind_stage.rs`, #1692, ADR-0564 2026-11-24 개정 §3). `publish_checks.py` 에는 `current_key_unique` 하나가 남는다.
- 호스트 자산 조정기와 작업 목록의 시험은 공매 굽기를 본보기로 썼다. 판 표를 굽는 호스트 굽기는 이제 없다(실거래·공장·주변시설도 AWS, W129).
  조정기 시험은 공매 굽기를 작업 목록에 옛 모습대로 되살려 쓰고(W129 의 주변시설 재생과 같은 방식), DAG 시험은 호스트에 남은 세대 가격 굽기를 쓴다.
  조정기는 S5 에서 지운다.
- 공매도 시간에 따라 바뀐다(빌드 시각에 열린 회차). T17(`lake-compare gold.parcel_public_auction gold.parcel_public_auction 41`)의
  판정은 법원경매와 같다.
- 순서: 법원경매 PR 뒤 병합·적용 → 빌드 레인 사람의 run → T17 시도 하나 → 굽기 레인 전량 굽기 태그 run → 서빙 날짜 확인.

## 2026-12-10 덧붙임: Basin 이사 B5 — 필지 패널 판 빌드를 AWS 로, 판 표 이름은 `gold.parcel_profile` (W136, 코디네이터 배정)

필지 패널은 레인 줄의 종류가 아니다(`VERSIONED_OUTSIDE_THE_LANES`). 그래서 판 표 이름은 Rust 계약이 정한다.
`GOLD_PARCEL_PANEL` 의 `Replaced { twin: Some("gold.parcel_profile") }` 이다. 이름은 화면 부품(패널)이 아니라 산업단지 프로필과 같은
말, 필지 프로필이다(사장 12-10, ADR-0626 같은 날 덧붙임). 필지 경계(`gold.parcel_boundary_served` → `gold.parcel_boundary`)처럼 짝의 이름이
다르다. 그래서 옛 Spark 표 `gold.parcel_panel` 은 Basin 의 표로 계약 목록과 그래프에 남는다(`not_recreated`).

- 빌드 `gold_parcel_panel_versions_build` → `run-gold-versions`(xlarge, 단계 `parcel_panel_stage.rs`, 명령
  `build-parcel-panel-versions`). 원장 DB 를 열지 않는다. 생성된 선언은 입력 열 select 와 제 표 write 다.
- 빌드는 `Serves::Table("gold.parcel_profile")` 이다. 읽는 쪽이 이 표를 읽으므로 그림자가 아니고 입력의 머리로 짓는다.
  그림자 간선(옛 표 → 판 표)과 `takeover_equal`(시도 41)은 지운다. 판정은 T17
  `lake-compare gold.parcel_panel gold.parcel_profile 41` 이다.
- 여섯 종류(`gold_kind_rebuild`)와 필지 레인의 굽기(`by_pnu_serving_bake`)는 그대로 옛 표를 읽는다. 그들의 코드가 그 이름을 읽고,
  호스트 범위 `collection` 밖이라 어디서도 돌지 않는다. 그들이 옮겨질 때(W129) 이 표를 읽고, 굽기의
  `by_pnu_serving_manifest_publish::gold_table` 도 그때 바뀐다. 판 표 → 섹션 묶음의 계획 간선이 그것을 적는다.
- `gold_panel_rebuild`(Spark)는 바뀌지 않는다. 건물 패널이 제 판 빌드로 옮겨질 때 지운다(정리 원장).
- 순서: 공매 PR 뒤 병합·적용 → 빌드 레인의 첫 run(스스로 선다) → T17 시도 하나.

## 2026-12-10 덧붙임: Basin 이사 — 층별개요 Silver 를 최종 이름과 비교 적재로 (W121g, 코디네이터 결정)

B2 가 남긴 층별 적재(`building_register_floor`)다. 호스트 작업은 2026-12-03 부터 돌지 않는다(호스트 범위가 수집뿐이다), 그래서
`silver.building_register_floors` 는 Basin 에서 멈춰 있었다. 원천 둘(층별개요 `hubgokr__building_register_floor_overview`, 표제부
`hubgokr__building_register_main`)은 이미 AWS 가 쓴다.

- 표는 이름 등록부의 최종 이름 `silver.building_register_floor` 로 옮긴다(규칙 7, 호 두 표와 같다). 이름 바꾸기 목록의 줄을 지운다.
  Basin 의 실물 모양 원장은 옛 이름 그대로다.
- 새 표이므로 행 판의 모양도 함께 바꾼다: 판 통째(`editions`, 판마다 전국 2,100만 행을 붙였다, ADR-0286)에서 호와 같은
  `latest_per_key`(키 `mgm_bldrgst_pk`, 같은 판의 층 행 모두가 그 대장의 판, 지움 열 `row_state`)로. 적재는 판을 현재 행과 대장마다
  비교해 바뀐 대장의 층 행과 사라진 대장의 지움 표시만 붙인다(ADR-0275, ADR-0318). 비교 내용은 층 하나의 뜻 열이다
  (`hub-building-register-floor-source-objects.json` 의 `compare`).
- 적재는 silver-refresh 의 레인 `building-register-floor` 다(`ExportKind::Floor`, 역할 `floor`·`title`). 내보내기는 호스트 주기가
  제어 컨테이너에서 돌리던 같은 명령이고, 장부가 고른 두 ZIP 을 이름으로 받는다: 호스트 DB 의 장부 읽기와 이력 증인(검증 방식)은
  쓰지 않는다 — 장부 선택과 레인의 판 기록이 그 일을 한다. AWS 레인은 같은 id(`building_register_floor`, `run-silver-refresh`,
  xlarge, handover none)이고 호스트 작업은 꺼진다. 표는 `catalog: lakekeeper` 다.
- 장부의 완전한 판을 모두 오래된 것부터 싣는다(ADR-0169 2026-12-10 덧붙임): 첫 판은 전부가 바뀐 대장이고, 다음 판부터는 바뀐 것만이다.
- 유지보수: 합치기 건너뛰기를 빼고, 호스트 증인 태그(`foundation-floor-history-witness`)는 어느 표에도 필수가 아니다(만료가
  거슬러 걷지 않는다). 필수로 남겨 두면 AWS 유지보수가 그 태그 없는 Lakekeeper 표의 만료를 영영 건너뛴다(`reader_pin_missing`).
- 호스트 주기의 코드(제어 컨테이너 주기·이력 관문과 증인·판 통째 적재 `floor_load`·내보내기의 검증 방식·유닛과 스크립트)는 꺼진 채
  남고, 지우는 일은 정리 원장에 있다. `floor_load` 는 표의 지움 열을 NULL 로 채워 새 계약에서도 성립한다.
- 이 표를 읽는 것은 Spark 패널(`gold_panel_rebuild`)뿐이고, 그 이전은 W136 의 몫이다.

## 2026-12-11 덧붙임: 카탈로그를 여는 길은 하나, clippy 가 지킨다 (W136, 코디네이터 결정)

#2256 의 세대 가격 빌드(`build-unit-official-price-versions`)가 `IcebergRestCatalog::new(LakehouseCatalogConfig::from_env())` 로
카탈로그를 열어, AWS 의 첫 run 에서 레인 정체성 없이 물었고 Lakekeeper 가 401 로 거절했다(고침 #2308). 2026-12-04 덧붙임의 opengrep
규칙은 정규식에 "줄기만 하는" 호출처 목록을 예외로 두었는데, 그 파일은 목록에 있는 채로 AWS 레인으로 옮겨졌다. 목록이 파일을 면제하니,
옮기는 PR 이 줄을 지우지 않으면 아무것도 막지 못한다.

- 막는 것: 워크스페이스 `clippy.toml` 의 `disallowed-methods` 가 `lakehouse_infrastructure::IcebergRestCatalog::new` 를 거부한다
  (표준 도구, CI 의 clippy `-D warnings`). 명령의 허용은 생성자 `CatalogSettings::rest_catalog` 의 `#[allow]` 하나다. 그 밖의 허용은 API 의 메타데이터 읽기 함수 하나(아래 표)와
  어댑터 자신의 테스트 두 파일(wiremock 카탈로그·live smoke, 레인이 아니다)이다. 어댑터 안의 `with_table_source` 는 `new` 대신 같은 몸체를 쓴다.
  opengrep 규칙은 지운다.
- 여는 길: `catalog_from_env`(쓰기 설정), `CatalogSettings::reader_from_env`(읽기 설정), 명령이 고른 설정이면
  `CatalogSettings::for_config`, 그다음 `rest_catalog`. 클라이언트가 env 에 없으면 전과 같은 현재 카탈로그의 토큰이고, 있으면 레인의
  클라이언트다. 그래서 호스트 호출처는 지금 동작이 그대로이고, AWS 로 옮겨도 고칠 줄이 없다.

| 호출처 | 도는 곳 | 여는 길 |
|---|---|---|
| `build-unit-official-price-versions` | AWS 레인 | `catalog_from_env` (#2308 과 같은 한 줄) |
| by-PNU 내보내기 둘·재기준 검증 (`export-{building,parcel}-by-pnu-serving`, `verify-parcel-by-pnu-serving-rebase`) | 호스트 | `catalog_from_env` |
| 넘겨받기 판정 쪽·전환 (`export-gold-takeover-sides`, `show-gold-takeover-switch`) | 호스트 by-PNU 넘겨받기 | `catalog_from_env` |
| 인텔리전스 문서 적재 (`intelligence-documents`) | 호스트 | `catalog_from_env` |
| 산단 공고 첨부·공장 분양 공고 수집기의 호스트 갈래 | 호스트 (AWS 갈래는 이미 클라이언트) | `reader_from_env` |
| 미디어 색인 델타 (`media-index-delta`) | 호스트 | `reader_from_env` |
| 층별 판 통째 적재·이력 관문 (`floor_load`, `history_gate_run`) | 호스트 주기 (꺼짐, 2026-12-10 덧붙임) | `for_config(read_catalog_config())` |
| 레이크하우스 재고 (`inventory-lakehouse`) | 운영자 도구, 이름 댄 env 파일 | `CatalogSettings { client: None }`: 그 파일의 토큰이 정체성이고 레인의 클라이언트가 아니다 |
| API 데이터 카탈로그 (`entities.rs`, `facts.rs`) | AWS 서비스 foundation-api | `data_catalog::metadata_catalog` 한 함수, `#[allow]` 와 이유: 레인이 아니라 자기 읽기 전용 토큰(ADR-0247)이 정체성인 서비스다. publisher-core 는 계약 파일을 컴파일해 넣어 API 의 빌드 단계가 담지 못한다(build-coupling 가드). Lakekeeper 를 읽게 될 때는 서비스의 주체가 먼저다(정리 원장) |

## 2026-12-11 덧붙임: Basin 이사 B5 — 단가 판 빌드를 AWS 로, 판 표 이름은 `gold.unit_official_price` (W136, 코디네이터 배정)

필지 패널(`gold.parcel_profile`)과 같은 꼴로 단가 판 빌드 `gold_unit_price_versions_build` 를 AWS 로 옮긴다. #2272(W138, 건물 프로필)
병합 뒤의 차례다.

- **이름**: `GOLD_UNIT_PRICE_PANEL` 의 `Replaced { twin: Some("gold.unit_official_price") }` 다. ADR-0626 의 이름 바꾸기 표가 이미
  정한 새 이름이므로 그 줄(`gold.unit_price_versions` → `gold.unit_official_price`)을 지운다. Basin 의 Spark 표 `gold.unit_price`
  는 `not_recreated` 에 남는다.
- **빌드**: `run-gold-versions`(xlarge, 단계 `unit_price_stage.rs`, 명령 `build-unit-price-versions`), 원장 DB 를 열지 않는다.
  `KindBuild` 는 `Serves::Table("gold.unit_official_price")` 라 그림자가 아니고, 가격과 필지는 입력의 머리로 짓는다. 그래서 그림자 간선과
  `takeover_equal` 을 지운다. 이것이 마지막 그림자였다. 판정은 T17 시도 하나 비교(`lake-compare gold.unit_price gold.unit_official_price 41`)다.
- **핀(ADR-0190)**: 표제부·전유부는 건물 Gold 가 지은 판에 맞춘다(재빌드 계약 `pins_from` 의 `gold.building_panel`). 지금까지 공용
  드라이버는 그 판을 Spark 표의 빌드 태그 커밋에서 읽었는데, AWS 의 Lakekeeper 에는 Basin 의 Spark 표가 없다. 그래서 따라가는 Gold 의
  판 표가 스스로 읽는 쪽에 서면(`Serves::Table`, ADR-0646 PR 4a 의 건물 프로필) 그 표의 기준 커밋이 적은 핀을 읽는다. 그 표가 그림자인
  동안에는 전처럼 Spark 표의 빌드 태그 커밋을 읽는다. ADR-0564 §6 의 "넘겨받기 PR 이 pins_from 을 바꾼다"를 대신한다. 계약을 손대지
  않아도 판 표가 서는 순간 따라간다. 그래서 Lakekeeper select 에 `gold.building_profile` 이 들어가고(간선), 드라이버가 실제로 읽는
  `silver.parcel_boundary`·`silver.legal_dong_code_change` 간선도 더한다(호스트 토큰에서는 드러나지 않던 누락).
- **읽는 쪽**: 호 공시가격 레인의 굽기(`by_pnu_unit_price_bake`)는 옛 표에 그대로 둔다. 그 레인은 건물 레인을 따라간다
  (`documents_follow_lane`, 같은 대장 판). 건물 레인이 Basin 의 `gold.building_panel` 을 굽는 동안 새 표로 구우면 한 호가 두 문서에서
  다른 PNU 아래에 놓인다. 그래서 굽기는 건물 레인과 함께 옮긴다(W129, 정리 원장).
- Spark `gold_unit_price_rebuild` 는 `retired:` 로 영구히 끈다. 지우는 일은 `gold_panel_rebuild` 와 함께다(정리 원장).

## 2026-12-10 덧붙임: Basin 이사 — 공인중개사 Silver 두 표 (W121g, 코디네이터 결정)

B1 에서 뺀 공인중개사 둘(`silver.real_estate_broker_office`·`_member`)을 B1 의 꼴로 옮긴다. 입력(법정동 두 표)은 이미
Lakekeeper 에 있고, Bronze 원천 `vworldkr__real_estate_broker` 는 AWS 의 V-World 쓸기 레인이 모은다.

- 표 둘이 `catalog: lakekeeper`, 적재 `silver_refresh_real_estate_broker_*` 는 같은 id 의 AWS 레인(`run-silver-refresh`,
  `LANE=real-estate-broker-*`, `handover: none`, xlarge)이고 호스트 작업은 꺼진다. 호스트는 `host_scope` 가 `collection` 이 된 뒤로
  이 둘을 돌리지 않았다(derived).
- B1 에서 막혔던 것: 두 표가 같은 Bronze 원천의 다른 안 이름을 읽어 handoff 접두 하나(`work/vworldkr__real_estate_broker`)를
  함께 썼다. 이제 표마다 제 접두(`work/vworldkr__real_estate_broker_office`·`_member`)를 쓴다. 한 접두에 쓰는 레인은 하나다.
  옛 접두의 변환물은 읽지 않는다. 레인이 Bronze 에서 다시 변환한다.
- 재구축은 Bronze 에서 한다. Basin 에는 판 7개(20261111~20261124)가 있다(사무소 110,718 행, 소속원 188,079 행, 12-10 읽음).
  레인은 장부의 판을 오래된 것부터 싣는다(ADR-0169 2026-12-10 덧붙임).
- 아래 단계 `real_estate_broker_lookup_load`(Silver → Postgres 가입 확인 명단, ADR-0550)는 옮기지 않는다. 이 적재도 derived 라
  11-27 부터 돌지 않았다. 옮기려면 AWS 레인과 함께 명단 표의 장부 이사(`config/table-moves.contract.json`)가 필요하고, 그 꼴은
  foundation-api 가 어느 장부를 읽는지(서비스 이전, W130)에 달렸다. 정리 장부에 적는다.

## 2026-12-17 덧붙임: 코드만 바뀐 것으로는 전국 실행을 띄우지 않는다 (스레드 2, 사장 결정)

사장 12-17: AWS 월 500달러 이하, 코드 변경 하나가 전국 실행을 띄우면 안 된다. 전국 실행은 비용 추정과 승인 뒤.
12-09~16 자동 실행 1,692회·212 run-h 가운데 레인 코드 버전(위의 `lane_version`, 바이트 digest)이 바뀐 것만으로
도는 재파생·재빌드가 있었고, 리팩터·clippy 고침도 그 버전을 바꾼다.

- 적재 레인(`started_by: inputs`)의 실행은 선택한 표가 지금과 다른 코드 버전으로 정착했으면(`alerts.settled` 의
  provenance) 명령을 띄우지 않고 보류한다(`definitions.held`): 물질화 없음, 확인은 판정 안 함(경보 없음), 실행 성공.
  입력이 바뀐 실행도 보류한다 — 아니면 새 코드의 전국 재파생(`derivation_environment`)이 그 실행에서 돈다.
- 사람이 띄우는 실행에 `perfectory-platform/approved-national`(사유)이 있으면 돈다. 선언된 rebuild 도 코드 버전을
  바꾸므로 같은 승인으로 채운다.
- 시도 하나 실행(`perfectory-platform/sido`)의 물질화는 정착이 아니다(`alerts.settled` 가 건너뜀): 시도 하나가 새
  코드로 돌아도 표 전체가 새 코드로 정착한 것처럼 보이지 않는다.
- `CODE_CHANGED` 는 그대로 요청한다: 그 실행이 보류로 끝나 짧고, 다음 단계에서 보류 자리가 시도 하나 탐침(결과가
  같으면 새 버전만 기록)으로 바뀐다. 타일·에디션 레인의 코드 변경 재실행은 이 길을 안 거쳐 아직 남는다.
- 탐침(같은 날 둘째 단계): 시도 하나씩 커밋하는 gold 판 레인(job 의 `commits: as_it_goes`)은 보류 대신 계약
  `collect.probe.sido`(경기 41) 하나를 새 코드로 빌드한다. 빌드가 head 와 diff 해 아무것도 붙이지 않으면 같은 결과:
  표는 새 코드로 정착하고, 표가 지어진 코드 버전(요약의 `base_code_version`)을 유효 버전(`perfectory-platform/effective-code-version`)
  으로 남겨 이후 실행이 그 버전을 빌드에 준다 — 빌드는 코드가 안 바뀐 것으로 보고 증분으로 돈다. 붙였으면 다른 결과:
  그 실행은 시도 하나의 것(정착 아님)이고 레인은 1월 목록에 남는다. 다른 레인(Silver·bake·통째 커밋 gold)은 보류.
- 에디션 레인은 선언된 rebuild 로 모든 에디션을 다시 내보내지 않는다(같은 승인). 타일 레인은 코드 버전이 곁 파일
  모양뿐이고 archive 가 R2 에 캐시돼 재굽기가 아니라 그대로.
- 1월 목록: prod-check `code-changed-lanes`(SSO 없이) — Dagster 의 자기 CODE stale 또는 탐침 "differs" 인 레인마다 최근
  성공 실행 시간 × 크기 등급 × 계약 `checks.code_changed` 단가(Fargate ARM 온디맨드, 상한).

## 2026-12-18 덧붙임: 코드 변경 판단은 한 곳, 새 판에 "변화 없음"은 정착이 아니다 (스레드 3, 코디네이터 결정)

12-18 조사: 입력으로 시작하는 레인 114개 중 새 코드 판을 실제로 읽는 것은 44개였다(gold 30·관리 2·공유 Silver 계획
적재 8·단지 2). 나머지 70개(silver refresh 34·by-PNU 굽기 21·타일 4·지도 편집 2·현재 표·검색·매물·단지 내보내기 등)는
승인된 실행이 새 판으로 돌아도 같은 입력이면 "unchanged" 로 끝났고, Dagster 는 그 물질화를 새 판의 정착으로 쳤다.

- 계약(받는 신호): 입력으로 시작하는 모든 레인의 실행은, 선택한 표가 지금과 다른 코드 판으로 정착했으면 그 판을
  `FOUNDATION_PLATFORM_REBUILD_CODE_VERSION`(64자 소문자 hex)으로 받는다(`code_change.environment`, 역할 구분 없음).
  옛 이름 `FOUNDATION_PLATFORM_SILVER_LOAD_DERIVATION` 은 지운다. 뜻: "이 판이 빚진 것을 다시 만들고 커밋하라".
- 공용 부품: `foundation_publisher_core::code_change` 하나가 판단한다 — `rebuild()`(신호 읽기), `owed(recorded, keys,
  rebuild)`(그 판으로 기록 안 된 원천은 빚짐), `moved(built_under, code)`(지어진 판과 다르면 다시 빌드), `whole(rebuild)`
  (통째 다시), `recorded_as(key, rebuild)`(커밋 기록 `{key}@{version}`), 커밋 요약 이름 `COMMIT_SUMMARY`. 각 명령은 자기
  비교를 따로 쓰지 않고 이것을 부른다.
- 불변식(A): 신호를 받은 실행이 아무것도 안 쓰고("unchanged"·"skipped") 끝나면 Dagster 가 결과를 `not_rebuilt` 로
  기록한다(`code_change.outcome`). 그 물질화는 정착이 아니고(`alerts.settled` 가 건너뜀), 확인은 경고·판정 안 함(경보 없음),
  레인은 다시 보류되고 prod-check `code-changed-lanes` 1월 목록에 남는다. 예외 목록 없음. 탐침과 유효 판을 받은 빌드
  (`CODE_VERSION`)는 이미 판을 정한 것이라 제외한다.
- 쓸 것이 없는 새 판(같은 날, 스레드 1 물음): 신호를 읽고 그 판이 빚진 것을 끝냈는데 쓸 것이 없으면(접을 편집 없음·빈 입력·
  운영자 관문인 첫 발행) 명령이 실행 요약에 `rebuilt_under: <판>`(`code_change::REBUILT_UNDER`)을 적는다. Dagster 는 그
  실행을 정착으로 친다. 판을 적지 않고 안 쓴 실행은 여전히 `not_rebuilt` 다 — 레인 목록 없이 명령이 읽었다는 증거 하나.
- 끝 조건: `test_aws_code_change` 가 114개를 레인마다 반영/미반영으로 가르고, 미반영은 명령별 정확한 표(`PENDING`,
  담당 스레드)여야 한다. 표는 줄기만 한다 — 비면 끝. 담당: silver refresh·단지 내보내기=스레드 2, by-PNU 굽기·타일·지도
  편집·현재 표=스레드 1, 검색·매물=스레드 4, gold 판 빌드 2개(단가: 새 판에도 안 지은 판만 짓는다; 장소 연결: 바뀐 행이
  없으면 커밋하지 않아 새 판이 기록되지 않는다)·단지 정본·중개사·매물 가져오기=스레드 3. 이 날 반영 44개(gold 28, 나머지는
  공유 Silver 계획·관리·단지). 12-24 전, 늦어도
  1월 전국 실행 전.
