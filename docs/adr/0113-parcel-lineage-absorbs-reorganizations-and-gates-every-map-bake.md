# ADR 0113: 필지 계보와 고정 필지 ID 가 지역 개편·합병·분할을 코드로 흡수하고, 모든 지도 굽기 앞에서 폴리곤 매칭을 검문한다

- Status: Accepted — §4(등급)·§7(굽기 관문)·§10(사람 검토)은 [ADR-0645](./0645-parcel-lineage-carries-only-official-pairs-and-inference-grades-review-queues-and-the-bake-gate-are-shelved.md)가 대체(Superseded in part by ADR-0645)
- Date: 2026-09-29
- Builds on: [ADR-0103](./0103-place-identity-outlives-administrative-code-changes.md)(안정 ID·시간 사전·해석기·스튜어드),
  [ADR-0104](./0104-the-authority-api-is-current-only-so-the-crosswalk-comes-from-snapshot-diffs.md)(스냅숏 차이),
  [ADR-0105](./0105-the-canonical-transition-table-is-produced-from-the-derived-crosswalk.md)(전이표),
  [ADR-0112](./0112-map-polygon-edits-overlay-from-a-small-store-and-fold-into-bakes.md)(레이크하우스 굽기)
- Amends: ADR-0112 의 행정경계 id 규칙(아래 6항)

## Context

2026-07-01 에 두 개편이 동시에 시행됐다. 광주(29)+전남(46) → 전남광주통합특별시(12), 인천 중구·동구·서구 →
제물포구(28125)·영종구(28155)·서해구(28275)·검단구(28290). 2026-09 원천은 이미 새 코드로 온다.
2026-09-29 에 **코드만으로**(폴리곤은 근거에서 제외) 실측한 사실:

| 대상 | 7월 필지 | 같은 지번·새 코드로 이어짐 | 사라짐 / 생김 | 9월 필지 |
|---|---:|---:|---:|---:|
| 광주+전남 → 12 | 6,315,425 | 6,303,927 (99.82%) | 11,498 / 6,773 | 6,310,700 |
| 인천 전체 | 667,468 | 665,283 (99.67%) | 2,185 / 2,504 | 667,787 |

- 두 경우 모두 `7월 − 사라짐 + 생김 = 9월` 이 정확히 성립한다. 사라짐·생김의 대부분은 토지이동이력에 사유가
  적힌 평소 변동(합병·분할·지적재조사·등록전환)이다. 광주+전남은 사유 미확인 916(0.015%), 인천은 1,058
  (지적재조사 지구·지도 반영 지연으로 보이나 인천은 미검증).
- 법정동 수준: 공식 법정동코드 전체자료(존재/폐지)에서 (시군구명, 동명)으로 광주+전남 2,947개 동 전부 1:1,
  인천 80개 동 중 78개 1:1. 동명이 겹치는 금곡동 2개는 지번 겹침률(100%)로 갈린다.
- **인천 997필지**(옛 서구 시천동·오류동 일부 → 서해구 검암동 875·경서동 122)는 지번까지 새로 매겨졌다.
  토지이동이력은 7/1 "행정관할구역변경"으로 이 997개 **새 번호**를 정확히 싣지만 옛 번호는 없다.
  필지고유번호변동연혁(VWorld 30527, 인천 2026-09-15판)의 7/1 기록은 중구→제물포구 동 단위 44건뿐이다.
  건축물대장 고유번호 연속성으로 78개가 옛 번호와 이어지고, 면적(0.1㎡)·지목·소유구분·공유인수가 모두
  맞는 유일한 짝이 그 78개 중 77개와 일치했다(불일치 1은 대장의 "산 0-0" 오기).
- **위험:** 9월 지도 폴리곤은 새 번호인데 공시지가·토지특성·소유 파일은 2026-05-26 이 최신이라 옛 번호다.
  그대로 붙이면 인천 폴리곤 132,613개(19.9%)의 공시지가가 빈다. 옛·새 연결을 거치면 전부 붙고, 남는
  빈칸은 정부 공시지가가 원래 없는 땅(4.0%)과 기준일 이후 생긴 필지(0.25%)뿐이다.
- 설계 문서(`docs/reference/geography-identity-wave1-technical-design.md` §4)의 필지 계보 DAG 는 표 모양까지
  있으나 구현이 없다. ADR-0103 은 동 수준 해석기를 정했지만 필지 수준 연결과 지도 매칭 검문은 정하지 않았다.

원천별로 무엇을 주고 무엇을 주지 않는가(실물 확인):

| 원천 | 주는 것 | 주지 않는 것 |
|---|---|---|
| 법정동코드 전체자료(code.go.kr, 키 불필요) | 코드·전체 이름·존재/폐지 | 날짜·후속 코드 |
| 연속지적 필지(VWorld 30563) | 스냅숏의 PNU 전수 | 변동 사유 |
| 토지이동이력(VWorld 13, 시도 월별 AL + 전국 일별 CH) | 필지별 사유코드·일자·말소일자, 합병·분할 상대 지번 문구 | 관할이동·재지번의 옛 번호 |
| 필지고유번호변동연혁(VWorld 30527) | 옛 PNU → 새 PNU 공식 짝 | 반영이 수개월 늦음 |
| 건축물대장(HUB) | 건물 고유번호 연속성(건물 있는 필지) | 건물 없는 필지 |
| 토지대장 조회(NED `ladfrlList`) | 현행 면적·지목·소유구분·공유인수 | 폐쇄된 옛 번호(0건) |

## Decision

1. **필지 계보 표를 레이크하우스 정본으로 둔다.** `silver.parcel_lineage` — 한 행이 "옛 PNU → 새 PNU" 하나다.
   칸: `predecessor_pnu, successor_pnu, relation, cardinality, effective_date, grade, evidence_kind, evidence_ref,
   derived_at_utc, derivation_run_id`. `relation ∈ {code_change, jurisdiction_transfer, registration_conversion,
   merge, split, resurvey, other}`, `cardinality ∈ {1:1, 1:N, N:1, N:M}`. 덮어쓰지 않고 쌓는다(append-only).
   시험: 같은 입력으로 두 번 돌리면 새 행이 0개이고, 근거가 바뀌면 새 행이 붙을 뿐 옛 행은 남는다.

2. **필지는 PNU 가 아니라 바뀌지 않는 필지 ID 로 식별한다(ADR-0103 1항의 필지판).** `parcel_id` 는 불투명한
   UUID 이고 PNU 는 속성이다(CoreLogic CLIP·Overture GERS·Regrid `ll_uuid` 와 같은 자리).
   - **ID 가 이어지는 변화:** 1:1 이고 `relation ∈ {code_change, jurisdiction_transfer, registration_conversion}`
     이며 등급이 `evidence_strong` 이상인 계보 — 땅은 그대로이고 번호만 바뀐 경우.
   - **새 ID 가 나오는 변화:** 합병·분할·지적재조사, 그리고 등급이 `evidence_weak` 이하인 계보. 옛 ID 는
     지우지 않고 과거 상태가 되며, 계보가 옛 ID 와 새 ID 를 잇는다(LINZ·Esri Parcel Fabric 의 historic 규칙).
   - **나중에 등급이 올라 "같은 땅"으로 확정되면** 새로 낸 ID 를 폐기하지 않고 옛 ID 로 **리다이렉트**한다
     (FIGI·GERS 의 폐기 ID 처리). ID 는 재사용하지 않는다.
   - ID 값은 다시 돌려도 같게 나와야 하므로 `uuid5("parcel:" + 계보 사슬에서 처음 본 PNU + ":" + 그 PNU 를
     처음 본 스냅숏 날짜)` 로 정한다. 시험: 광주 필지 하나를 7월(29…)과 9월(12…) 스냅숏에서 각각 조회하면
     같은 `parcel_id` 가 나오고, 합병된 두 필지는 합병 뒤 새 `parcel_id` 하나가 되며 옛 둘은 과거 상태로 남는다.

3. **필지 상태 표를 양시간으로 둔다.** `silver.parcel_registry` — `parcel_id, pnu, status ∈ {current, historic,
   redirected}, redirect_to, valid_from, valid_to, recorded_at_utc, source_snapshot_id`. `valid_*` 는 실세계
   유효기간(개편 발효일·합병일), `recorded_at_utc` 는 우리가 안 시각이다(ISO 19152 LADM `VersionedObject`,
   Kimball SCD2). 시험: "2026-03-01 기준 이 PNU 의 땅"과 "2026-09-01 기준 같은 땅의 PNU"가 모두 답해진다.

4. **등급은 근거로만 정하고, 높은 등급이 효력을 가진다.** 도출 규칙과 등급(높은 순):
   - `official` — 필지고유번호변동연혁의 짝, 토지이동이력의 합병·분할 문구가 가리키는 같은 동 안의 지번.
   - `code_derived` — (a) 같은 지번 + 공식 코드목록으로 1:1 대응된 법정동, (b) 건축물대장 고유번호가
     개편 전후 스냅숏에서 같은 건물.
   - `evidence_strong` — 면적(0.1㎡)·지목·소유구분·공유인수가 모두 같고 양쪽에서 유일한 짝.
   - `evidence_weak` — 면적·지목이 유일하게 같되 소유 자료가 없거나, 소유로 동률을 가른 짝.
   - `needs_review` — 면적·지목은 유일하게 같은데 소유가 다른 짝.
   - `pending` — 짝 없음.
   효력 연결 = 한 옛 PNU 에 대해 가장 높은 등급의 행. 높은 등급이 낮은 등급과 다른 짝을 가리키면 경보를 낸다
   (병원 EMPI 의 definite/probable/possible 등급과 같은 구조). **폴리곤 겹침·포함은 어떤 등급의 근거도
   아니다** — 표시와 품질 점검에만 쓴다. 시험: 폴리곤만 일치하는 짝을 심으면 `pending` 에 머문다.

5. **법정동 대응은 공식 코드목록의 연속 스냅숏에서 나온다(ADR-0104 확장).** 코드목록은 (코드, 전체 이름,
   존재/폐지)만 주므로 대응 규칙은: 같은 날 폐지된 코드와 새로 존재하게 된 코드 사이에서 (시군구명, 동명)
   일치 → 없으면 동명 유일 일치 → 그래도 동률이면 지번 겹침률이 더 높은 쪽. 동 대응은 계보의 `code_change`
   를 만드는 입력이며, 지번 겹침률이 95% 미만인 동 대응은 분할 신호로 보고 해당 동의 사라진 지번만 4항의
   증거 규칙으로 넘긴다(시천동: 겹침 37.8% → 871 지번이 증거 규칙으로).

6. **속성 붙이기는 필지 ID 를 거친다.** 모든 속성(공시지가·토지특성·소유·건물)은 그 속성의 기준 시점 PNU 로
   들어오므로, 상태 표로 그 시점의 PNU 를 `parcel_id` 로 바꾸고 현재 지도 폴리곤의 `parcel_id` 에 붙인다.
   분할·합병을 건넌 값은 "원래 필지의 값"으로만 붙인다. 붙은 경로(`same_pnu | lineage:<grade>`)를 서빙 행에
   남기고, `evidence_*` 로 붙은 값은 화면에서 구분할 수 있어야 한다.

7. **모든 필지·행정경계 굽기 앞에 매칭 검문을 둔다.** 굽기(ADR-0112)는 다음을 통과해야 한다:
   (a) 모든 폴리곤의 법정동이 공식 코드목록에서 "존재"이고 그 읍면동에 경계가 있다 — 위반 0;
   (b) 모든 폴리곤이 `current` 상태의 `parcel_id` 를 하나씩 갖고, 스냅숏 간 `전 − 사라짐 + 생김 = 후` 가
   성립한다(LINZ 의 "폐기 필지는 새 필지로 빈틈없이 대체" 규칙);
   (c) 속성 빈칸은 허용 사유(원천에 값이 없음, 기준일 이후 생김, 계보 `pending`)로만 설명되고, 허용 사유
   밖의 빈칸이 0 이다. 위반이 있으면 굽지 않고 슬랙에 사유별 개수를 보낸다. 매일 같은 대사를 돌려 사유
   미확인 목록을 남기고 다음 원천이 오면 다시 확인한다. 시험: 속성 PNU 하나를 옛 코드로 바꿔 심으면 계보가
   없을 때 검문이 거부하고, 계보를 넣으면 통과한다.

8. **스냅숏마다 세 파일을 발행한다(Overture GERS 의 registry·bridge·changelog).** 지도 스냅숏이 승격될 때
   레이크하우스 Gold 에 함께 쓴다:
   - **ID 목록** — 지금까지 발급한 모든 `parcel_id`·행정경계 id 와 상태(`current / historic / redirected`).
   - **연결 파일** — `parcel_id ↔ PNU ↔ 법정동코드` 와 유효기간.
   - **변경 내역** — 이번 스냅숏에서 생김·과거화·번호변경·리다이렉트된 ID 와 그 계보 근거.
   API·웹은 저장해 둔 옛 참조(관심 필지, 공유 링크, 매물의 필지)를 이 파일로 현재 ID 에 다시 잇는다.
   시험: 옛 PNU 로 저장된 관심 필지가 다음 스냅숏 뒤에도 같은 땅을 가리킨다.

9. **행정경계 id 도 같은 규칙을 따른다(ADR-0112 개정).** ADR-0112 이행에서 쓴
   `uuid5("scope:legal-dong:" + 현재 코드)` 는 코드가 바뀌면 id 가 바뀌어 ADR-0103 1항을 어긴다. 새 규칙은
   `uuid5("scope:legal-dong:" + 5항 승계 사슬의 가장 이른 코드)` 다. 분할된 동(시천동)은 지번 대부분이 남은
   쪽이 id 를 잇고, 떨어져 나간 부분은 받는 동(검암동)의 id 에 흡수된다. 표시(이름·코드)는 항상 현행이다.
   시험: 광주 동구 학동(2911012200)과 전남광주 동구 학동(1221012200)이 같은 id 를 갖는다.

10. **사람은 `needs_review`·`pending` 만 본다.** 스튜어드 결정은 코드가 아니라 계보 행(`evidence_kind =
    steward`, 결정자·근거·시각)으로 쌓인다(ADR-0103 4항). 매일 슬랙 요약: 새 개편 감지, 등급별 건수 변화,
    리다이렉트, 검문 결과.

11. **수집은 이 ADR 의 범위 밖이다.** 위 표의 원천(특히 법정동코드 전체자료, 30527, 토지이동이력 CH/AL,
    건축물대장 월별)을 매일 받는 일은 수집 레인이 한다. 이 ADR 의 도출은 Bronze 에 있는 것만 읽고, 원천이
    늦으면 등급이 늦게 오를 뿐 잘못된 연결을 만들지 않는다.

## Consequences

- 지역 개편·합병·분할·지적재조사가 같은 경로로 흡수된다. 개편 때 엔지니어가 할 일은 없고, 사람은
  `needs_review`·`pending` 만 본다. 이번 개편 기준 인천 997필지 중 `code_derived` 78, 증거 등급 약 770,
  `needs_review` 65, `pending` 89 로 시작한다(2026-09-29 측정).
- 굽기가 매칭 검문을 통과해야 하므로, 옛 코드 속성이 새 코드 지도에 안 붙어 "가격이 빈 지역"이 생기는
  사고(인천 기준 19.9%)가 운영에 나가지 않는다.
- 서비스의 모든 필지 참조가 `parcel_id` 로 옮겨 간다. 코드가 바뀌어도 관심 필지·가격 이력·링크가 끊기지
  않고, 분할·합병은 "원래 필지"로 따라간다. 이미 PNU 로 저장된 참조는 8항의 연결 파일로 일회 전환한다.
- 비용: 계보 도출 Spark 작업(스냅숏 쌍마다), 상태 표 갱신, 스냅숏마다 세 파일 발행, 속성 붙이기의 ID 조인,
  검문 단계, 스튜어드 목록. 속성 파일마다 기준 시점 PNU 를 유지해야 한다(현재 Silver 는 이미 원천 PNU 를
  보존한다). 전국 약 4천만 필지의 첫 ID 발급은 한 번의 대량 작업이다.
- ADR-0112 로 올라간 행정경계 서빙본(`gold.administrative_boundary_served`)은 9항 규칙으로 id 를 다시 계산해야
  한다. 7월 스냅숏은 개편 전 코드가 곧 사슬의 첫 코드이므로 id 가 그대로이고, 9월 스냅숏을 들일 때부터
  차이가 난다.
- 우리는 Regrid 보다 엄격하다. Regrid 는 폴리곤 겹침으로 ID 를 옮기고 계보 파일을 두지 않지만, 우리는 코드와
  공식 기록만 근거로 삼고(LINZ·Esri 방식) 계보를 남긴다.
- 후속 PR 순서: ① 계보 표·도출(1·4·5항) ② 필지 ID·상태 표(2·3항) ③ 행정경계 9월 스냅숏과 id 개정(9항)
  ④ 검문(7항) ⑤ 세 파일 발행(8항) ⑥ 속성 붙이기(6항) ⑦ 스튜어드 목록(10항).
- 근거 사례: `docs/reference/geography-identity-enterprise-survey.md`(ONS·WOF·LADM·LINZ·Esri·CLIP·EMPI·Kimball),
  Overture GERS registry/bridge files/changelog, Regrid `ll_uuid`·`ll_stable_id`.

## 개정 기록

- 2026-10-04: §5 의 입력은 [ADR-0143](./0143-legal-dong-code-changes-come-from-code-go-kr.md)이 바꿨다. 짝은 code.go.kr
  코드변경안내 첨부가 1순위이고, 이 절의 이름 규칙은 생성일·폐지일을 더해 2순위로 쓴다. 위 결정 본문은 고치지 않았다.

- 2026-10-04: §5·§9(계보 안의 동 짝 계산, 선행 코드 지도 CLI 파일)는 코드 변경 정본에서 읽는 것으로 바뀌었다: [ADR-0145](./0145-one-source-of-truth-for-region-code-changes.md) 위 결정 본문은 고치지 않았다.

- 2026-10-14: 근거 사례를 보탠다(결정 본문은 고치지 않았다).
  - **한국 토지이동 종목.** 「공간정보의 구축 및 관리 등에 관한 법률」 제77~86조가 토지이동을 신규등록·등록전환·분할·
    합병·지목변경·바다로 된 토지의 등록말소·축척변경·등록사항 정정·행정구역 명칭변경·도시개발사업 등으로 나누고,
    토지이동이력의 `토지이동사유코드`·`토지이동사유` 칸이 그 종목을 싣는다. §1 의 `relation` 은 그중 PNU 가 바뀌는
    것만이다: 분할→`split`, 합병→`merge`, 등록전환(임야대장→토지대장)→`registration_conversion`, 관할구역변경(사유코드
    52)→`jurisdiction_transfer`. 지목변경처럼 번호가 그대로인 이동은 계보 행이 아니다. 상대 지번은 사유 문구
    ("…번에서 분할", "…번과 합병되어 말소", "산 …번에서 등록전환")에서 읽는다(`parcel_lineage.py`).
  - **미국 카운티 APN 계보(parent/child).** 카운티 assessor 는 split 을 부모 1 → 자식 N, combination 을 부모 N → 자식 1
    로 기록하고 부모를 지우지 않고 비활성으로 남긴다(Accela "parcel genealogy": <https://help.accela.com/Content/User/parcelGenealogyEstablish.htm>,
    카운티 연례 split/combine 보고서 예: <https://eldoradocounty.ca.gov/files/assets/county/v/1/documents/government/assessor/2023_mb_split-combine-report.pdf>).
    Esri ArcGIS Parcel Fabric 은 새 레코드가 옛 필지를 historic 으로 돌리고 `Created By Record`·`Retired By Record` 로
    이어, 계보를 그 레코드를 따라 거슬러 오른다(<https://pro.arcgis.com/en/pro-app/latest/help/data/parcel-editing/viewparcellineage.htm>).
    §1 의 append-only 간선·`effective_date`·`evidence_ref` 가 같은 자리다. 다른 점: 미국은 모든 간선에 사건 레코드(문서
    번호)가 있지만, 여기서는 공식 짝이 없는 이동(관할이동·재지번)도 싣고 그 차이를 `grade` 로 드러낸다.

- 2026-11-14: §4 의 속성 증거가 읽는 "기간 전 마지막 사실"의 순서를 고정한다(결정 본문은 고치지 않았다).
  [ADR-0559](./0559-duckdb-in-the-publisher-runs-every-transform-and-query-spark-keeps-only-table-maintenance-and-a-transform-moves-only-on-an-engine-equality-verdict.md) §3 의 예외 ⓑ 기록이다.
  - **무엇이 달랐나.** 사라진 필지의 면적·지목은 토지이동이력에서 기간 시작 전 가장 늦은 날의 것을 쓴다. 같은 날 이력이 여럿이면
    Spark 작업(`parcel_lineage_to_silver.py`)은 순서 없는 읽기(`SELECT DISTINCT … collect()`)가 마지막에 건넨 것을 썼다. 같은
    입력에서도 실행마다 달라질 수 있는 선택이었다.
  - **지금의 규칙.** 그날의 이력 가운데 `transfer_history_seq` 가 가장 큰 것(그날의 마지막 기록)을 쓴다. 기간 안의 새 필지 쪽도 같다.
    예약 도출이 발행기 안의 DuckDB 로 옮겨 오면서(`parcel_lineage_stage/derive.sql`) 정했다.
  - **다른 행의 분류.** 운영 표의 계보 행 전부(판 쌍 202606 → 202609, 16 묶음, 6,530,065 행)를 그 run 이 고정했던 입력으로 다시 내어
    대조했다. 2026-10-16·17 의 run 이 낸 13 묶음에서 마지막 날에 사실이 둘 이상인 필지는 82 필지였고, 순번 규칙으로 낸 행은 그 필지들을
    포함해 운영 행과 전부 같았다(다른 행 0). 순번이 아닌 다른 고정 순서(면적이 큰 것)로 냈을 때는 2 행이 달랐다: 한 시도의 두 필지에서
    그날의 마지막 순번 기록이 분할 뒤의 면적이었고, 그 면적이 옮겨 간 새 필지의 면적과 같았다. 즉 순번상 마지막 기록이 옳은 사실이다.
  - **승인.** 사장, 2026-11-14(조정자 전달). 옮긴 PR: #1380.

- 2026-11-25 (W95c, 코디네이터 결정): §4 의 `official` 근거 가운데 필지고유번호변동연혁(VWorld 30527, `silver.parcel_number_change_history`)의
  옛 PNU → 새 PNU 기록이 처음으로 계보 행이 된다. 그 전에는 `derive.sql` 이 변경표·토지이동이력 문구·면적과 지목만 읽어, 코드
  변경 없이 번지만 새로 매겨진 필지는 링크가 없었다.
  - **받는 기록.** 동 단위 이동이 아니고(`is_dong_level` 은 변경표의 짝이 맡는다), 격리 사유가 없고, 날짜가 창(`from_date` 이상
    `to_date` 미만) 안이며, 옛 PNU 가 앞 판에, 새 PNU 가 뒤 판에 있는 기록. 나머지는 아무것도 잇지 않는다.
  - **행.** `relation` 은 `other`, `grade` 는 `official`, `evidence_kind` 는 `number_change_history`, `evidence_ref` 는 원천의
    `LAND_MOV_RSN_CD` 그대로다. 그 코드를 관계로 옮기는 표는 공식 코드표를 수집한 뒤에 정하고, 손으로 쓰지 않는다(로드맵에 적었다).
  - 그 기록이 잇는 사라진 필지는 면적·지목 증거 풀에서, 새 필지는 `pending` 목록에서 빠진다(공식 링크가 이미 설명한다).
  - 규칙 판이 `parcel-lineage.v2` 가 되어 모든 판 쌍이 한 번 다시 도출된다. 늦게 온 기록은 [ADR-0329](./0329-official-evidence-supersedes-a-recorded-inference-automatically.md)
    의 2026-11-25 개정대로 그 묶음만 다시 도출한다. 시험: `parcel_lineage_stage/tests.rs` 의 코드 변경 없는 재번호(합성 99999).

- 2026-12-09 (W134, 코디네이터 결정 D3): §2·§3 의 전진(`advance`)에서 사라진 PNU 는 근거가 있을 때만 닫는다. 결정 본문은 고치지 않았다.
  - **사고.** 경남(48)의 92,336필지가 202610 판에서만 빠졌다(202609·202611 판에는 있다, 운영 `silver.parcel_boundary` 실측). 옛 규칙은
    잇지 못한 사라진 PNU 를 모두 닫았다. 레지스트리가 202610 으로 전진하면 그 ID 들이 닫히고 202611 에서 새 ID 가 발급된다. 서빙 ID 가
    바뀌는 것이다. 이 사고 때문에 레지스트리 전진을 202609 에 멈춰 두었다.
  - **규칙.** 판 쌍의 계보에서 `evidence_weak` 이상 링크가 옛 쪽으로 이름을 댄 PNU 만 닫는다(`retired`). 그런 링크가 없으면(링크가 없거나
    스튜어드가 아직 정하지 않은 `needs_review`·`pending` 뿐이면) 판에서 빠진(`missing`) 것이다. 아무 행도 쓰지 않으므로 지금의 ID 가
    그대로 현재다. 뒤 판이 그 PNU 를 다시 가지면 두 판이 함께 가진 PNU 이므로 같은 ID 가 이어진다. 장소 ID 판은 최신 행이 `current` 인
    ID 를 서빙하므로 그 ID 는 판 사이에도 서빙된다.
  - **보고.** 전진의 변경 수에 `missing` 을 더한다(`kept`·`carried`·`issued`·`retired`·`missing`·`redirected`).
  - **두 ID 잇기(W121g 검토).** 짝 없는 동 코드의 필지는 `needs_review` 링크로 격리되므로(ADR-0145 2026-12-08 덧붙임) 전진에서 `missing` 이
    되고, 후보 쪽 새 PNU 는 새 ID 를 받는다. 스튜어드가 그 링크를 정해 링크가 강해지면 `upgrade` 가 판에 없는 현재 PNU 를 닫힌 것처럼 읽는다.
    후보는 옛 ID 를 되찾고(임시 ID 는 redirect), 옛 PNU 는 그 날짜로 닫힌다. 한 필지에 두 ID 가 현재로 남지 않는다.
  - **등록된 판의 ID 는 스튜어드만 옮긴다(코디네이터 D2).** 판을 등록하면 그 ID 들은 발행된 것이다. 그 뒤에 파생이 더 강한 근거를 찾아도
    (계보 규칙 v3 로 다시 파생, 늦게 온 공식 기록) 계보 행만 늘고 `upgrade` 는 ID 를 옮기지 않는다. `upgrade` 의 짝은 스튜어드가 정한
    후계(`evidence_kind = steward`)뿐이다. 이전 규칙(Python `parcel_identity.upgrade`)은 더 강한 파생 링크로도 임시 ID 를 redirect 했다.
  - **남는 것.** `missing` 인 ID 를 닫는 것은 공식 사건뿐이다(root ADR-0645 §6: 코드 변경, NA/13 말소 줄, 30527 기록, 대장의 종료).
    이미 등록한 판 쌍의 ID 는 다시 정하지 않는다(D2).
  - 시험: `parcel_registry_stage/tests.rs` 의 `a_parcel_an_edition_lacks_without_evidence_keeps_its_id_and_returns_with_it`,
    `a_steward_decision_from_a_missing_parcel_joins_the_two_ids`, `stronger_derived_evidence_on_a_registered_edition_moves_no_published_id`,
    `the_fold_is_parcel_identitys_and_stronger_derived_links_redirect_nothing`, 그리고
    Python 답의 전진(`an_advance_appends_the_rows_parcel_identity_appends`; 아래 대장 개정 뒤로는 대장이 빈 픽스처에서 Python 과 같다).
  - 설계·실측: `w134-lineage-design.md` (202610→202611 사라진 필지 10,765, 공식 54.0%, 도형 40.2%).

- 2026-12-09 (W134, 코디네이터 결정 — 위 D3 의 근거 하나 더): 토지·임야대장에 없는 것도 공식 종료 근거다.
  - **실측.** 202610→202611 에서 사라진 필지와 `silver.land_forest_ledger`(토지·임야대장 전국, 3,992만 행, 기준일 2026-11-04)를
    맞대어 봤다. 공식 링크가 닫은 필지는 5,813 중 6 만 대장에 남아 있다. 그 대상 필지는 99.8%, 새로 생긴 필지는 94,946 중 99.96% 가
    대장에 있다. 공식 링크가 없는 4,953 가운데 4,510 은 대장에 없다(사업 완료·재조사 종료가 이력보다 먼저 대장에 반영된 것이다).
    대장에 있는 것은 443 이다(판 결함 또는 이력 지연).
  - **규칙.** 전진에서 사라진 PNU 는 계보 링크(`evidence_weak` 이상)가 이름을 대거나 **판 날짜 이후 기준일의 대장이 그 PNU 를 갖지 않으면**
    닫는다(`retired`). 대장이 아직 갖고 있고 링크도 없으면 `missing` 이다. 대장은 계약의 `current_row_latest` 로 읽는다. 대장의 가장 늦은
    기준일이 판 날짜보다 이르면 전진은 기다린다(옛 대장으로는 가릴 수 없다).
  - 계보는 "어디로 갔나"만 맡는다. `successor_pnu` 계약은 바꾸지 않는다(후속 없는 종료 행을 만들지 않는다).
  - 시험: `a_vanished_parcel_closes_on_a_link_or_the_ledger_and_is_missing_otherwise`(링크로 닫힘·대장 부재로 닫힘·missing 세 결과).
    대장이 빈 픽스처의 전진은 Python 답과 같아진다(`an_advance_appends_the_rows_parcel_identity_appends`).

- 2026-12-09 (W134, 코디네이터 승인 — 장소 ID 다시 세우기): 등록부에 두 번째 ID 사슬 `parcel-identity.v2` 를 둔다. 결정 본문은 고치지 않았다.
  - **왜.** v1 사슬의 202609 행(16 시도, 현재 6,517,338)은 옛 계보 규칙(`parcel-lineage.v2`, 추정 링크 포함)으로 옮긴 ID 다.
    root ADR-0645 는 공식 자료로만 잇는다. 쓴 행은 지우지 않으므로 새 규칙의 ID 는 같은 표에 새 사슬로 쌓는다.
  - **사슬.** 모든 행이 `id_rules_version` 을 갖는다. 등록부 단계는 자기 사슬(`ID_RULES_VERSION`)의 행만 읽고 쓴다. v2 는 서빙 판(202606)에서
    시도마다 bootstrap 하고, 현재 계보(`parcel_lineage_stage::current_lineage`)의 행과 스튜어드 행으로 전진한다. missing·대장 규칙은 위
    두 덧붙임 그대로다.
  - **같은 ID.** ID 는 PNU 와 처음 본 날의 uuid5 다. 202606 의 v1 ID 39,861,511 개가 모두 `parcel_id_for(pnu, '2026-06-01')` 이므로(운영
    실측) v2 의 bootstrap 은 같은 ID 를 낸다. 같은 PNU·날짜로 새로 발급하는 ID 도 같다.
  - **잇는 관계.** ID 를 옮기는 관계는 root ADR-0645 의 공식 네 관계다: `code_change`, `registration_conversion`, `jibun_change`,
    `parcel_number_change`. `jurisdiction_transfer`(면적·지목 추정)는 새 계보에 없다.
  - **옛 사슬의 ID 는 모두 v2 의 ID 하나에 닿는다.** v2 가 한 판을 등록할 때, v1 이 현재로 둔 ID 가운데 v2 도 현재로 둔 것은 그대로 둔다
    (같은 uuid5). 나머지는 v2 가 같은 PNU 에 준 ID 로 redirect 한다(`step.sql` 의 `earlier`, 변경 수 `earlier_kept`·`earlier_redirected`).
    v1 만 발급한 ID, 그리고 v1 이 공식 계보에 없는 연결(추정)로 옮겼고 v2 가 닫은 ID 가 그렇다. ID 는 바꾸지도 다시 쓰지도 않는다(root
    ADR-0645 §6 덧붙임). 이미 redirect 한 ID 는 다시 쓰지 않는다. 판의 PNU 위 v1 현재 ID 가 v2 의 어느 ID 에도 닿지 않으면 등록을 거절한다
    (`check`). 202609 는 서빙된 적이 없지만(승격 기록은 202606 뿐), v2 사슬만 읽어도 v1 의 모든 ID 가 풀린다.
  - **읽는 쪽.** 장소 ID 판(`place_id_release_stage`)과 필지 매칭 게이트는 한 사슬만 읽는다(`read_rules_version`). v1 이 가진 모든 시도에서
    v2 가 같은 판이나 더 뒤 판을 등록했으면 읽는 사슬(`READ_ID_RULES_VERSION`), 그 전에는 v1 이다. 두 사슬을 섞어 최신 행을 고르면 v1 이 닫은 ID 와 v2 가 이은 ID 가 함께
    현재가 될 수 있다.
    전환은 상수 하나다(`READ_ID_RULES_VERSION`, 처음은 v1). v2 첫 실행의 시도별 `earlier_kept`·`earlier_redirected` 와 종류별 예(공식/추정
    출처)를 본 뒤 그 한 줄을 v2 로 바꾼다(root ADR-0645 §6 덧붙임). 등록부 단계는 v1 을 더 전진시키지 않으므로, 다음 판을 서빙하기 전에 바꾼다.
  - 시험: `every_id_the_earlier_chain_holds_current_ends_at_one_id_of_this_chain`, `a_reader_takes_this_chain_once_it_has_caught_up_and_readers_take_it`.
    Python 답 픽스처는 `jurisdiction_transfer` 를 `parcel_number_change` 로 읽고(옛 규칙에서 그것이 잇는 관계였듯 새 규칙에서 잇는 관계),
    run id 는 같은 방법으로 새 규칙 이름에서 다시 냈다.
- 2026-12-12 (W134c, 사장 12-12 "v1,v2가 존재하는게 아니라 제일 잘만든게 v1이고 그거부터 시작해야한다"): 출시 전 ID 규칙은 하나다.
  바로 위 덧붙임의 두 사슬을 접는다. 결정 본문은 고치지 않았다.
  - **규칙.** 지금 규칙(공식 네 관계로만 잇기, 현재 계보·스튜어드 행)이 유일한 규칙이다. 이름에 판 번호가 없다(`parcel_registry_stage::ID_RULES`,
    run id 의 `rules` 값). 옛 규칙 코드와 `EARLIER_ID_RULES_VERSION`·`READ_ID_RULES_VERSION`·`read_rules_version`, 두 사슬을 견주고 잇는
    `step.sql` 의 `earlier` 단계, 그 수(`earlier_kept`·`earlier_redirected`)와 `check` 의 셋째 문제는 지웠다.
  - **칸.** `silver.parcel_registry` 의 `id_rules_version` 칸을 지웠다. 읽는 쪽(등록부 단계, 장소 ID 판 `place_id_release_stage`)은 사슬을
    고르지 않고 표 전체를 읽는다.
  - **데이터.** 표는 Bronze 에서 다시 짓는다: `config/lakekeeper-prod.contract.json` 의 `reconciler.rebuild` 에
    `silver.parcel_registry: 2026-12-12-one-id-rule-set`. 조정기가 퍼지 없이 내리고(7일 복원) 빈 표로 다시 만들며, 레인이 판 202606 을 시도마다
    bootstrap 한다. ID 는 PNU 와 첫날의 uuid5 이므로 지금 서빙하는 ID 와 같다(v2 첫 실행 2026-12-10·11: 시도 전체 `earlier_kept` 39,861,511,
    `earlier_redirected` 0). v1 사슬의 Basin 이력(202609 승계 행 포함)은 서빙된 적이 없고 출시 전이라 지킬 호환이 없다.
  - **이전 상태에서 뺀다.** 이 표는 `migrated_state`(코디네이터 2026-12-04, A: 재생이 서빙 ID 를 내지 못한다)에서 빠진다. 한 규칙의 bootstrap 이
    서빙 ID 를 그대로 내는 것을 쟀기 때문이다. 레인(`run-parcel-registry`)은 서빙 판이 첫 판일 때만 빈 표를 짓는다. 뒤 판이 서빙되면 bootstrap 이
    그 판의 날로 새 ID 를 내므로 기다린다(`parcel_registry_load::run_lane`).
  - **남기는 것.** run id 의 `rules` 값은 규칙 이름으로 남는다(같은 입력이면 같은 run id). 규칙이 바뀌면 이 값과 함께 재구성 id 를 바꾼다. 두
    규칙을 나란히 두지 않는다.
  - 시험: 사슬 시험 둘(`every_id_the_earlier_chain_holds_current_ends_at_one_id_of_this_chain`,
    `a_reader_takes_this_chain_once_it_has_caught_up_and_readers_take_it`)을 지웠고, run id 답 두 개를 규칙 이름으로 다시 냈다.

## 남은 부채

1. **필지고유번호변동연혁의 사유 코드를 관계로 옮기지 않았다.** 그 기록의 계보 행은 `relation` 이 `other` 이고 원천의
   `LAND_MOV_RSN_CD` 를 `evidence_ref` 에 그대로 둔다(2026-11-25 개정). 코드를 `merge`·`split`·`resurvey` 등으로 옮기는 대응은
   공식 토지이동사유 코드표를 수집한 뒤 그 표에서 만든다. 손으로 쓴 표는 두지 않는다.
