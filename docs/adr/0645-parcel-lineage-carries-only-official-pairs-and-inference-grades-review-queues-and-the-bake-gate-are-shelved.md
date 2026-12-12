# ADR 0645: 필지 계보는 공식 원천의 짝만 싣는다 — 추정·등급·검토 큐·굽기 관문은 선반에 올린다

- Status: Accepted — 원칙은 끝의 2026-12-09(오후) 덧붙임이 고쳤다: 공식 우선, 없으면 "추정" 표시, 공식이 오면 자동 교체
- Date: 2026-12-09
- Supersedes: [ADR-0115](./0115-stewards-decide-lineage-items-through-one-api-and-decisions-fold-into-the-lakehouse.md), [ADR-0150](./0150-the-official-parcel-number-history-decides-before-the-jibun-sets.md), [ADR-0156](./0156-only-decisive-official-evidence-of-the-same-change-contradicts-a-derived-pair.md), [ADR-0263](./0263-legal-dong-pairs-are-decided-on-the-one-steward-path.md), [ADR-0265](./0265-the-matching-gate-waits-for-the-parcel-registry-it-reads.md), [ADR-0268](./0268-a-steward-decisions-reason-and-note-are-optional.md), [ADR-0329](./0329-official-evidence-supersedes-a-recorded-inference-automatically.md)
- Supersedes in part: [ADR-0103](./0103-place-identity-outlives-administrative-code-changes.md) §4, [ADR-0113](./0113-parcel-lineage-absorbs-reorganizations-and-gates-every-map-bake.md) §4·§7·§10, [ADR-0143](./0143-legal-dong-code-changes-come-from-code-go-kr.md) §4 의 사람 확인 목록,
  [ADR-0144](./0144-region-code-changes-are-derived-from-downloaded-data-only.md) §2·§3 의 2~4단계, [ADR-0145](./0145-one-source-of-truth-for-region-code-changes.md) 2026-12-08 덧붙임, [ADR-0148](./0148-cadastral-parcel-editions-are-held-side-by-side.md) §4 의 지번 단계, [ADR-0288](./0288-every-parcel-source-converges-on-one-place-identity.md) §4, [ADR-0483](./0483-every-parcel-source-gold-row-carries-its-parcels-place-id-and-unresolved-rows-share-one-steward-queue.md) §5
- Builds on: [ADR-0103](./0103-place-identity-outlives-administrative-code-changes.md)(안정 ID), [ADR-0113](./0113-parcel-lineage-absorbs-reorganizations-and-gates-every-map-bake.md) §1~3·§5·§6·§8(계보 표·필지 ID·원장), [ADR-0143](./0143-legal-dong-code-changes-come-from-code-go-kr.md)(code.go.kr 전체 표가 정본),
  [ADR-0145](./0145-one-source-of-truth-for-region-code-changes.md) §1~3(코드 변경표와 필지 계보가 정본 둘), [ADR-0481](./0481-the-parcel-place-id-release-runs-region-by-region-inside-the-parcel-registry-cycle-for-the-regions-whose-inputs-moved.md)(place_id 발행)

## Context

사장 결정(2026-12-09, W134): 필지 이력은 **공식 자료로만** 잇는다. 원천에서 받은 것만 근거로 삼는다는 ISO 19152 LADM 의
원칙이다. 추정은 지우지 않고 짱박아 둔다. 합병·분할은 잇지 않고 그래프에 변동으로 표시한다.
사람이 막고 정하는 관문도 두지 않는다. 같은 날 덧붙인 결정: 라이선스는 적어 두기만 하고, 모든 원천을 쓴다.

2026-12-09 에 운영 Silver·Bronze 를 읽기 전용으로 쟀다. 표본은 고아 PNU 980,674개다. 원천 행(건축물대장·실거래가·공매·경매)이
가리키지만 202611 판에 없는 PNU 이고, 전국·전 기간이다.

1. **원천의 라이선스(제공자 페이지 표기).**
   - V-World MK/30527(필지고유번호변동연혁), MK/30588(토지이동정리전/후), MK/30563(연속지적도_전국)은 CC BY-NC-ND 다.
     지번 겹침 추정은 MK/30563 판을 읽는다.
   - V-World NA/13(토지이동이력)은 CC BY 다.
   - code.go.kr 법정동 표(data.go.kr 15077871)는 "이용허락범위 제한 없음"이다.

   라이선스는 원천을 쓸지 말지를 정하지 않는다(사장 2026-12-09). §1 처럼 카탈로그에 적기만 한다.
2. **NA/13 의 사유 문장은 정해진 꼴이다.**

   | 사유 | 꼴 | 지번을 읽는 줄 |
   |---|---|---:|
   | 10 등록전환 | `산 N-N번에서 등록전환` | 99.98% |
   | 11 등록전환 말소 | `N-N번으로 등록전환되어 말소` | 99.99% |
   | 43 지번변경 | `N-N에서 지번변경`(29,087줄은 지번 없이 `에서 지번변경`) | 84.2% |
   | 21 분할, 30·31 합병 | `N번에서 분할`, `N번과 합병되어 말소` | 99.98~99.99% |
   | 55·56 지적재조사 | 지번을 말하지 않는다(약 405만 줄 중 0) | 0 |

3. **지금 계보가 기대는 곳.** 기록된 법정동 짝 7,029개 가운데 code.go.kr 규칙에서 나온 것은 6,488개다. 나머지 출처는 이렇다.
   - 30527 동 단위 행: 507개.
   - 지번 겹침 추정(`derived:parcel-jibun`, 인천 2026-07 개편): 34개.

   필지 단위로는 30527 짝, 위치 추정(앵커 사이 순서), 넓이·지목·소유 일치, 스튜어드 결정이 더 있다.

## Decision

1. **공식 원천은 셋이고, Bronze 에 받은 그대로 둔다.**
   - code.go.kr 법정동코드 전체자료: 코드·이름·생성일·폐지일([ADR-0143](./0143-legal-dong-code-changes-come-from-code-go-kr.md)).
   - V-World NA/13 토지이동이력: PNU·사유 코드·이동일·사유 문장.
   - V-World MK/30527 필지고유번호변동연혁: 옛 PNU → 새 PNU 기록과 동 단위 행.

   다음 두 원천은 조건이 있다.
   - **MK/30588 토지이동정리전/후**(#2125)는 측정이 먼저다. 세종 파일이 지적재조사(55·56) 전후 필지를 짝짓는다고 보이면 네 번째 공식 원천이 된다.
   - **연속지적도 판**은 지도에 쓰고, 계보의 근거로는 쓰지 않는다. 판끼리 겹쳐 보는 일은 추정이다(§8).

   원천마다 제공자 페이지의 라이선스 표기를 공공 소스 엔드포인트 카탈로그
   (`platforms/foundation-platform/docs/catalog/public-source-endpoint-catalog.v1.json`)의 그 원천 항목에 그대로 적는다.
   라이선스는 거기에만 있고, 어떤 단계도 그것을 보고 원천을 거르지 않는다.
2. **링크를 만드는 사유 문장(10·11·43)은 파생 Silver 표 `silver.land_transfer_relation` 이 푼다.** 관계 줄 하나에 한 행이다. `silver.land_transfer_history` 는 받은 그대로 두고 열을 더하지 않는다.
   - `relation_kind`: `registration_conversion_from`(10), `registration_conversion_to`(11), `jibun_change_from`(43).
   - `related_jibun`: 산 여부·본번·부번(`산12-3` 꼴).
   - `related_pnu`: 같은 법정동 + 그 지번. 산이면 토지구분 2, 아니면 1.
   - `parse_status`: `parsed` 또는 `unparsed`.

   표는 `land_transfer_history` 의 현재 행에서 만든다. 계보 레인이 도출 앞에서 짓는다. 빌드 id 는 연혁 스냅숏과 규칙 SQL 의 해시다. 그래서 연혁이나 규칙이 바뀌었을 때만 다시 짓는다. 공용 비교 부품(`silver_changes`)으로 바뀐 줄과 사라진 줄의 삭제 표시만 덧붙인다. 첫 빌드가 모든 관계 줄을 채우고, 원천 표(1억 3,218만 행)는 바꾸지도 다시 싣지도 않는다. 원천 표에 열을 더하면 다음 판의 비교가 돌 때까지 비어 있다(판은 한 달에 하나).

   빌드마다 정해진 꼴에 맞지 않는 줄을 사유 코드별로 센다. 그 수는 빌드 요약에 남는다. 손으로 쓴 예외 표는 두지 않는다.
   분할·합병 문장은 받은 그대로 둔다. 그 지번으로 잇는 일은 선반에 있다(§8).
3. **계보 행은 네 가지 공식 짝에서만 나온다.** 규칙 버전은 `parcel-lineage.v3` 이다. 필지 단위 정본은 그대로
   `silver.parcel_lineage` 하나다([ADR-0145](./0145-one-source-of-truth-for-region-code-changes.md) §2). 한 행은 `old_pnu, new_pnu, reason, event_date, source, source_object` 다.

   | reason | 규칙 | 전국 짝 |
   |---|---|---:|
   | `code_change` | 옛 법정동 코드의 필지 → 같은 지번·새 코드. 동 짝은 §4 | 동 짝 11,725 |
   | `registration_conversion` | 새 필지 줄(10)이 X 를, X 의 줄(11)이 그 새 필지를 서로 가리키고, 양쪽 모두 1:1 | 662,265 |
   | `jibun_change` | 새 필지 줄(43)이 같은 동의 옛 지번을 가리키고, 양쪽 모두 1:1 | 148,923 |
   | `parcel_number_change` | 30527 의 필지 기록(동 단위 행이 아닌 것) 옛 PNU → 새 PNU, 양쪽 모두 1:1 | 도출 v3 PR 이 잰다 |

   - 한쪽만 가리키는 등록전환과 1:1 이 아닌 지번변경은 행을 만들지 않고 센다.
   - 짝은 이어진다. 코드 변경 뒤 등록전환처럼 두 단계로 잇는 PNU 가 1,094개다.
   - 한 PNU 가 살아 있는 PNU 둘에 닿으면(전국 2개) 잇지 않고 센다.
   - 30527 기록과 NA/13 짝이 같은 PNU 를 서로 다른 곳으로 이으면, 공식 원천끼리 다른 것이다. 잇지 않고 센다.
4. **법정동 짝은 code.go.kr 표를 읽는 규칙과 30527 동 단위 행으로 정한다.**
   - (a) [ADR-0143](./0143-legal-dong-code-changes-come-from-code-go-kr.md) §4 의 날짜·이름 규칙을 바닥 날짜 없이 모든 해에 쓴다.
   - (b) **규칙 4.** (a) 가 짝을 못 정한 폐지 코드에 같은 표를 한 번 더 읽는다.
     - 이름 열쇠는 끝의 읍·면·동을 뗀 이름이다. 리는 (읍면 이름 줄기, 리 이름)이다.
     - 생성일이 폐지일과 같거나 그다음 날인 같은 단계 코드가 후보다.
     - 후보가 양쪽 모두 하나뿐이면 짝이다.
     - 여럿이면, 하나뿐인 짝들에서 옛 시군구 → 새 시군구로 이미 나타난 쪽의 후보만 남긴다. 그래서 양쪽 모두 하나뿐이면 짝이다.
     - 이 규칙은 세 경우를 잡는다: 면→읍 승격(달성군 구지면→구지읍), 하루 차이(화성시 일반구 설치),
       이름이 바뀐 상위 단위(인천 서구→서해구·검단구, 금곡동 둘).
   - (c) (a)·(b) 가 못 정한 폐지 코드는 30527 의 동 단위 행이 정한다.
   - (d) (a)·(b) 의 짝과 30527 동 행이 다르면 공식 원천끼리 다른 것이다. 짝을 두지 않고 센다.
   - (e) 그래도 못 정하면 짝이 없다. 그 코드와 필지 수를 실행 요약과 목록으로 남기고, 누구의 결정도 기다리지 않는다.
   - **실측(2026-12-09):** 동 짝 11,725개.
     - 옛 코드 하나가 새 코드 여럿으로 가는 일은 0이다.
     - (a) 의 짝과 다른 답을 낸 일도 0이다.
     - 30527 동 짝 507개와 다른 답은 0이다. 그래서 (d) 로 빠지는 짝은 지금 없다.
     - 지금 운영 레지스트리가 잇는 688,363 PNU 가운데 잃는 것은 0이다.
   - **규칙 (a) 가 만들지 않는 30527 동 짝 439개.**
     - 규칙 4 가 그중 428개를 만든다. 달성군 구지면→구지읍 16, 화성시 일반구 192(폐지 다음 날 생성), 군위군 편입 100, 전주시 83 등이다.
     - 남는 11개는 이름 자체가 바뀐 동·리다. 금수면→금수강산면 7, 대리→대동리, 삼덕리→당포리, 오산동→여울동, 화성 송산동 1이다.
       (c) 로 30527 이 이 11개를 정한다. 이 11개가 싣는 고아 PNU 는 0이다.
     - 규칙 4 가 없으면 이 439개만 잇던 고아가 2,625 PNU 다(달성 2,432, 화성 169, 음성 9, 용인 8, 전주 7). 규칙 4 로 전부 이어진다.
5. **분할·합병·지적재조사와 그 밖의 사유는 계보를 만들지 않는다.** 단, §1 의 조건대로 30588 이 지적재조사 전후를 짝지으면 그 짝은 공식 링크가 된다. 사유 코드와 날짜는 필지 시간선의 표시로 남는다.
   계보 그래프와 화면은 그 표시를 그 날짜의 변동으로 그린다. 시험: 분할 문장만 있는 필지를 심으면 행이 없고 표시만 있다.
6. **place_id 는 §3 의 행을 따라서만 넘어간다.**
   - 공식 짝이 없는 새 PNU 는 새 place_id 를 받는다.
   - 옛 place_id 는 공식 사건이 있을 때만 닫힌다. 공식 사건은 코드 변경, NA/13 의 말소 줄, 30527 기록, 대장의 종료다(#2083).
     근거 없이 판에서 빠진 필지는 닫지 않는다(#2079).
   - place_id 표는 v3 규칙으로 Bronze 에서 다시 짓고, 새 판으로 쌓는다(append-only).
   - 다시 짓기 PR 전에 운영 표에서 잰다: 지금 추정으로 이어진 place_id 가 몇 개 끊기는지, 종류별 예와 함께.
7. **사람 검토 관문은 없다.** 계보·법정동 짝·못 놓인 원천 행의 스튜어드 큐가 다 빠진다.
   - 못 놓인 원천 행은 원천별 개수와 목록으로만 보인다. 결정도 큐도 없다.
   - 해석률 감시([ADR-0288](./0288-every-parcel-source-converges-on-one-place-identity.md) §6)는 그대로다.
8. **선반(짱박아두기).** 아래 항목은 꺼 두는 스위치가 아니다. 돌아가는 코드에서 빼고, main 밖에서 되살릴 수 있게 둔다.
   - 항목마다 제거 PR 하나가 있다. 그 병합 커밋을 `git revert` 하고, 이 ADR 의 해당 항을 대체하는 ADR 을 쓰면 되살아난다.
   - 제거 PR 번호는 병합 때 이 ADR 끝에 덧붙인다.

   | 항목 | 목적 | 지금 자리 | 들어온 곳 |
   |---|---|---|---|
   | 위치 추정 | 번지가 새로 매겨진 동에서 앵커 사이 순서로 짝 | `parcel_lineage.py`(앵커 쌍) | #252·#254, [ADR-0113](./0113-parcel-lineage-absorbs-reorganizations-and-gates-every-map-bake.md) §4 |
   | 지번 겹침 동 짝 | 이름 규칙이 못 정한 동을 연속지적 두 판의 번지 집합으로 | 법정동 짝의 `derived:parcel-jibun`, 지번 단계 | #339, [ADR-0144](./0144-region-code-changes-are-derived-from-downloaded-data-only.md) §3, [ADR-0148](./0148-cadastral-parcel-editions-are-held-side-by-side.md) §4 |
   | 증거 등급과 자동 대체 | official·code_derived·evidence_strong/weak·needs_review·pending, 넓이·지목·소유 일치, 건축물대장 고유번호 연속성 | 계보 도출, `reference.legal_dong_code_change` 의 등급 | #933, [ADR-0113](./0113-parcel-lineage-absorbs-reorganizations-and-gates-every-map-bake.md) §4, [ADR-0156](./0156-only-decisive-official-evidence-of-the-same-change-contradicts-a-derived-pair.md), [ADR-0329](./0329-official-evidence-supersedes-a-recorded-inference-automatically.md) |
   | 스튜어드 검토 큐·API·결정 접기·더니어 화면 | 사람이 계보·법정동 짝·못 놓인 행을 정함 | `lineage_review_queue_stage`, `lineage_steward_fold_stage`, `lineage_steward_read`, `crates/stewardship`, 더니어 | #266·#633·#661·#1367·#1607·#1743·#1898·#2089, [ADR-0115](./0115-stewards-decide-lineage-items-through-one-api-and-decisions-fold-into-the-lakehouse.md)·[ADR-0263](./0263-legal-dong-pairs-are-decided-on-the-one-steward-path.md)·[ADR-0268](./0268-a-steward-decisions-reason-and-note-are-optional.md)·[ADR-0483](./0483-every-parcel-source-gold-row-carries-its-parcels-place-id-and-unresolved-rows-share-one-steward-queue.md) §5 |
   | 격리 후보 검토 | 짝 없는 동의 필지를 같은 지번 후보로 검토 항목에 | `derive.sql`(`quarantine_links`) | #2068, [ADR-0145](./0145-one-source-of-truth-for-region-code-changes.md) 2026-12-08 덧붙임 |
   | 굽기 대조 관문 | 지도 굽기 전에 폴리곤 대조 판정 | `parcel_matching_gate_stage`, `lakehouse_bake_verdict` | #256·#1574, [ADR-0113](./0113-parcel-lineage-absorbs-reorganizations-and-gates-every-map-bake.md) §7, [ADR-0265](./0265-the-matching-gate-waits-for-the-parcel-registry-it-reads.md) |
   | 분할·합병 문장 링크 | 분할·합병 사유 문장의 지번으로 잇기 | `parcel_lineage_stage/derive.sql` | #252→#1380, [ADR-0113](./0113-parcel-lineage-absorbs-reorganizations-and-gates-every-map-bake.md) §4 |
   | 커밋 안 된 v3 초안 | 위치·형상 보정(geometry, calibration cut) | 작업 브랜치 `w134-lineage-v3` | 제거 단계에서 닫힌 초안 PR 로 보존 |

## Consequences

- **잇는 양(고아 PNU 980,674, 전국 전 기간 실측).**

  | 원천 | 잇는 PNU |
  |---|---:|
  | code.go.kr 법정동 코드 변경 | 691,514 |
  | 등록전환 1:1 | 6,959 |
  | 지번변경 1:1 | 360 |
  | 두 단계 | 1,094 |
  | 30527 필지 기록(다른 원천이 잇지 않는 것) | 1,233 |
  | **합계** | **701,160 (71.5%)** |

  - 30527·추정을 모두 넣은 지금 방식은 699,783 이다. v3 는 잃는 PNU 가 없고, 지금 짝 표에 없던 1,377 을 더 얻는다.
    얻는 1,377 은 인천 서구 가정동·시천동이고, 규칙 4 가 잇는다.
  - 30527 의 1,233 은 지금 규칙(30527 기록 가운데 두 판에 끝이 있는 것)으로 잰 값이다. 도출 v3 PR 이 §3 의 1:1 규칙으로 다시 잰다.
  - 원천 행으로 보면 다음과 같다(30527 없이 잰 값이고, 30527 의 1,233 PNU 만큼 조금 더 늘어난다).
    - 건축물대장 1,849,619/2,303,243
    - 아파트 전월세 318,831/324,309, 아파트 매매 152,220/152,627
    - 공매 27,704/27,772, 경매 1,705/1,948
    - 분양권 5,426/14,351
- **남는 것(종류별 PNU / 원천 행).** 출처 이력 없음 176,560 / 279,636, 동 코드는 살아 있는데 번지만 사라짐 60,715 / 120,285,
  분할·합병 41,470 / 54,230, 개발(환지 등) 634 / 10,861, 지적재조사 355 / 505, 기타 1,013.
- **열린 진단.** "출처 이력 없음"(176,560 PNU, 원천 행 279,636 가운데 건축물대장 279,604)은 v3 뒤에 따로 진단한다. v3 의 일이 아니다.
- **범위 밖.** 가린 실거래를 본번 묶음에 붙이는 규칙([ADR-0405](./0405-a-masked-deal-links-to-its-main-lot-group-when-one-parcel-is-not-measured-enough.md), [ADR-0483](./0483-every-parcel-source-gold-row-carries-its-parcels-place-id-and-unresolved-rows-share-one-steward-queue.md) §6)은 계보가 아니라 행 배치라, 이 ADR 이 바꾸지 않는다.
- **이행 순서.** 의존 PR 은 초안으로 연다.
  1. 이 ADR.
  2. NA/13 관계 줄 파생 표(`silver.land_transfer_relation`)와 못 읽은 줄 수.
  3. 법정동 짝을 §4 로: #2092 에 규칙 4 를 더하고, 30527 동 행이 남은 코드를 정한다.
  4. 계보 도출 v3: 표 하나, 링크 네 종류, 표시.
  5. place_id 를 공식 짝으로만 넘기고 Bronze 에서 다시 짓는다. 그 전에 끊김을 잰다.
  6. 선반 항목마다 제거 PR.
  7. 원천별 라이선스를 엔드포인트 카탈로그에 적는다(§1).
  8. 30588 측정(#2125 배포 뒤). 지적재조사 전후를 짝지으면 그 링크를 더한다.

  규칙 버전이 바뀌므로 모든 묶음이 다시 도출된다.
- **얻는 것.** 계보의 모든 행이 원천 객체 하나와 그 문장·코드로 설명된다. 사람이 막고 있는 관문이 없다.
- **잃는 것.** 분할·합병 뒤의 필지는 place_id 가 새로 시작한다.
  그 대신 변동 표시가 두 필지를 시간선으로 보여 준다.


## 덧붙임 2026-12-09(오후): 공식 우선, 없으면 "추정", 공식이 오면 자동 교체 (W134, 사장 승인)

같은 날 EGM 검토(4명, 문서와 코드)가 "공식만"이라는 이름이 맞지 않는다고 했다. v3 링크의 98.6% 가 법정동 이름 규칙(아래
추정 A)에 기댄다. 사장이 원칙을 고쳐 승인했다. 이 덧붙임이 위 결정의 해당 항을 고친다. 제목과 위 본문은 고치지 않는다.

- 공식 근거가 먼저다.
- 공식 근거가 없으면 규칙 추정을 싣고, "추정"으로 표시한다.
- 공식 근거가 오면 추정을 자동으로 바꾼다([ADR-0329](./0329-official-evidence-supersedes-a-recorded-inference-automatically.md) §1·§3 을 다시 쓴다). 사람 관문도 검토 큐도 없다.
- 표시는 공식과 추정 둘뿐이다. 여러 단계 등급은 두지 않는다.

LADM 의 출처 원칙은 그대로다. 공식 링크는 원천 객체를, 추정 링크는 규칙 이름과 판을 말한다.

| 추정 | 방법 | 결정 |
|---|---|---|
| A | 법정동 이름 짝: 같은 날 폐지·생성, 같은 이름, 가장 좁은 범위에서 유일 | 싣는다. 정해진 두 단계의 규칙 하나로 쓴다(아래 §4) |
| B | 같은 땅 짝: 번지를 새로 매긴 필지를 넓이·지목·소유 구분·공유자 수가 유일하게 같은 짝으로 | 선반. 서구 30527 짝으로 95% 선에 맞춰 잰 뒤 정한다 |
| C | 경계선 겹침률 | 지운다 |

### §3 을 고친다: 링크는 방법이 만들고, 방법은 계약의 목록 하나다

계보 행은 자기를 만든 방법을 있는 열로 말한다. 새 열은 없다.
- `evidence_kind`: 방법 이름.
- `grade`: 종류. `official`(공식) 또는 `inferred`(추정)이고, 여러 단계 등급은 이 둘로 줄어든다.
- `rules_version`: `parcel-lineage.v3+<방법.판,…>`. 그 도출에 켜져 있던 방법과 판이다.

기록 시각과 도출 실행 열([ADR-0113](./0113-parcel-lineage-absorbs-reorganizations-and-gates-every-map-bake.md))은 그대로 둔다. 그래서 어느 날 무엇을 보였는지 다시 지을 수 있다.

   | 순서 | 방법 | 종류 | reason | 규칙 | 전국 짝 |
   |---:|---|---|---|---|---:|
   | 1 | `code_change_official` | 공식 | `code_change` | 30527 이 정한 동 짝(§4(b)) + 같은 지번 | 30527 동 단위 행 507 |
   | 2 | `registration_conversion` | 공식 | `registration_conversion` | 새 필지 줄(10)이 X 를, X 의 줄(11)이 그 새 필지를 서로 가리키고, 양쪽 모두 1:1 | 662,265 |
   | 3 | `jibun_change` | 공식 | `jibun_change` | 새 필지 줄(43)이 같은 동의 옛 지번을 가리키고, 양쪽 모두 1:1 | 148,923 |
   | 4 | `parcel_number_change` | 공식 | `parcel_number_change` | 30527 의 필지 기록(동 단위 행이 아닌 것) 옛 PNU → 새 PNU, 양쪽 모두 1:1 | 도출 v3 PR 이 잰다 |
   | 5 | `code_change_by_name` | 추정 | `code_change` | 추정 A 가 정한 동 짝(§4(a)) + 같은 지번 | 추정 A 8,132 가운데 30527 동 행이 없는 7,981 |

   - 목록은 계약 하나(`parcel-lineage.contract.json` 의 `link_methods`, 한 줄에 방법 하나: 이름, 종류, 판; 순서는 줄 순서)에 있다. 방법의 종류는 그 방법의 성질이라, 계약이 이름 규칙을 공식으로 적으면 도출이 거절한다. 선택기도 하나다. 공식 링크가 닿는 PNU(옛 쪽이든 새 쪽이든)에는 추정 링크를 싣지
     않는다. 그래서 공식은 늘 추정보다 먼저다. 진 추정은 요약의 `official_overruled_<방법>` 으로 센다. 두 방법이 같은 짝을 말하면
     순서가 앞선 방법의 이름을 적는다.
   - 같은 종류의 두 방법이 서로 다른 곳을 가리키면(공식끼리 다름) 고르지 않고 센다.
   - 방법 하나를 끄는 일은 목록의 한 줄이다. 묶음(판 쌍 × 시도)의 행은 그 묶음에 닿는 방법과 판을 `rules_version` 에 적는다(닿는다 = 그 방법의 원천이 묶음의 시도·창에 기록을 가진다). 방법을 끄거나 판을 올리면 그 방법이 닿는 묶음만 다시 도출되고, 그 방법의 링크가 빠진다(언제나 부분, 전체 재도출 없음). 앞 도출의 행은 지우지 않는다(append-only). 읽는 쪽은 아래 실행 표지로 읽는다.
   - 실행 표지. 도출은 한 번마다 묶음(판 쌍 × 나중 판의 시도)마다 표지 한 줄을 `silver.parcel_lineage_run` 에 쓴다: 규칙 판, 실행 ID, 시각, 행 수(0 포함). 행을 쌓은 뒤에 쓴다.
     - 읽는 쪽(`current_lineage`)은 묶음마다 표지 하나를 고른다: 계보가 그 실행의 행을 다 가진 표지 가운데 가장 새 것. 그리고 그 실행의 행만 읽는다.
     - 그래서 묶음의 유일한 방법을 끄면 0 행 표지가 서고, 그 묶음은 링크가 없다.
     - 행보다 늦게 고정된 표지는 그 행과 함께 읽힐 때까지 건너뛴다.
     - 표지가 아직 없는 묶음은 가장 새 규칙의 가장 새 도출로 읽는다.
     - 표지 전에 도출된 묶음은 다시 도출하지 않고 표지를 채운다(`seed_markers`). 지금 규칙으로 그 묶음을 도출한 가장 새 실행이 표지가 된다. 한 번의 도출은 행을 Iceberg 커밋 하나로 쌓으므로([ADR-0560](./0560-the-publisher-commits-duckdb-staged-parquet-with-iceberg-rust-fast-append-and-only-tables-whose-commit-is-an-append-move-off-spark.md)) 그 실행의 행은 빠짐이 없고, 행이 없는 시도는 0 행이다. 그래서 표지를 들일 때 전국을 다시 도출하지 않는다.
     - 다시 도출할 묶음도 표지로 정한다. 가장 새 표지의 규칙 판이 지금 닿는 방법의 판과 다르면 다시 도출한다.
   - 화면과 API 는 `grade` 가 `inferred` 인 링크를 "추정"으로 보인다. 토지 실거래의 가린 번지를 "추정"으로 보이는 것과 같은
     표시다(사장 2026-11-11).
   - 짝이 두 단계로 이어지면(1,094 PNU), 둘 가운데 하나라도 추정인 사슬은 추정이다.

### §4 를 고친다: 법정동 짝은 추정 A 와 30527 동 단위 행으로 정하고, 둘이 다르면 공식이 이긴다

위 §4 의 (a)·(b)(규칙 4)·(c)·(d) 를 아래로 바꾼다. 위 §4 의 실측과 "규칙 (a) 가 만들지 않는 30527 동 짝 439개"는 아침의
이름 열쇠 규칙으로 잰 값이고, 아래 실측이 대신한다.

   - (a) **추정 A.** 규칙 하나를 정해진 두 단계로 돌린다(`code_go_kr_legal_dong.date_name_answers`). 바닥 날짜 없이 모든
     해에 쓴다. 후보는 폐지일에 생성된 같은 단계·같은 제 이름(전체 이름의 끝, 시도는 빈 이름)의 코드다.
     - **1단계, 유일한 짝.** 상위 단위 안(옛 상위 단위, 또는 짝들이 이어 준 새 상위 단위)에서 후보가 하나면 짝이다. 옛 코드
       둘이 같은 후보를 가리켜도 짝이다. 합병(광주·전남 → 전남광주)이 그 꼴이다. 아니면 시군구·읍면동은 시도 안에서 후보가
       양쪽으로 하나면 짝이다.
     - **2단계, 시군구 대응 안.** 기록된 짝과 1단계 짝이 옛 시군구 → 새 시군구 대응을 준다. 1단계가 남긴 시군구·읍면동은 그
       대응 안의 후보만 보고, 양쪽으로 하나면 짝이다. 2단계 짝은 전국 166개다(1988-04-23 150 등). 오늘의 고아 PNU 로는
       인천 2026-07-01 동구 금곡동과 서구 금곡동만 2단계가 필요하다. 그날 제물포구와 검단구에 금곡동이 하나씩 생겼다.
       2단계를 빼면 고아 1,220 을 잃는다.
     - 범위는 시도에서 멈춘다. 표는 같은 날 다른 시도에 같은 동 이름을 만든다(1988-04-23 서울 동대문구 용두1동 폐지, 대전
       중구 용두1동 생성). 전국으로 넓히면 이런 짝 285 가 생기고, 그 짝이 잇는 PNU 는 0 이다.
     - 리는 상위 단위 안에서만 맞춘다.
     - 짝마다 `source` 가 규칙(`derived:code-go-kr:date+name:<날>`)을, `detail` 이 어느 단계에서 정했는지 말한다.
   - (b) **30527 동 단위 행(공식).** (a) 가 정하지 못한 코드를 정한다. 둘 다 있으면 공식 짝이 선다.
   - (c) **둘이 다르면 공식이 이긴다.** 추정 짝은 지우지 않는다. [ADR-0329](./0329-official-evidence-supersedes-a-recorded-inference-automatically.md) §1 의 대체 기록(`kind = supersession`)으로 남고,
     공식 짝이 선다. 계보는 그 묶음만 다시 도출한다([ADR-0329](./0329-official-evidence-supersedes-a-recorded-inference-automatically.md) §3). 사람을 기다리지 않는다.
   - (d) 그래도 못 정하면 짝이 없다. 그 코드와 필지 수를 실행 요약과 목록으로 남기고, 누구의 결정도 기다리지 않는다.
   - **실측(2026-12-09, 운영 스냅숏).**
     - code.go.kr 표만으로 짝 8,134(추정 A 8,132, 시도·시군구 묶기 2).
     - 30527 동 단위 행 507 개 가운데 추정 A 가 같은 답을 낸 것 151, 다른 답 0, 30527 만 정하는 것 356 이다. 356 은 화성시
       일반구(폐지 다음 날 생성) 192, 군위군 편입 100, 예천 16, 달성군 구지면→구지읍 16, 음성 12, 용인 10, 성주 7, 기타 3 이다.
     - 30527 과 NA/13 링크를 함께 넣으면 고아 PNU 701,128 이 이어지고 202609 승계는 6,446,434 다. 아침의 이름 열쇠 규칙과
       PNU 결과가 양쪽으로 같다.
     - 나뉜 동의 위험. v3 가 새로 잇는 1,377 PNU 는 서구 가정동→서해구 가정동 1,353 과 서구 시천동→검단구 시천동 24 다.
       NA/13 에서 옛 PNU 의 마지막 행과 새 PNU 의 첫 행(2026-07-01 행정구역명칭변경)을 견주면 넓이(±0.1㎡)와 지목이 모두
       같은 것이 1,376 이다. 하나는 지목이 같고 넓이가 503.9 → 706.2㎡ 이며, 그 사이 합병 줄이 없다. 다른 땅에 붙은 것은 0 이다.

### §6 에 더한다: place_id 는 바꾸지도 다시 쓰지도 않는다

- 공식 근거가 추정을 바꾸면 바뀌는 것은 `superseded_by` 와 변경 기록뿐이다([ADR-0103](./0103-place-identity-outlives-administrative-code-changes.md)). place_id 를 바꾸거나 다시 쓰지 않는다.
- Bronze 에서 다시 짓기도 같다. 옛 사슬의 현재 id 는 모두 새 사슬의 id 하나에 닿는다. 새 사슬도 현재로 둔 id 는 그대로 두고, 나머지는 같은 PNU 의 새 id 로 redirect 한다. 닿지 않는 id 가 있으면 등록을 거절한다(`step.sql` 의 `earlier`·`check`).
- **측정은 다시 짓기의 첫 실행에서 한다.** 위 §6 의 "다시 짓기 PR 전에 운영 표에서 잰다"를 이렇게 고친다.
  - 측정은 첫 실행이 시도마다 내는 `earlier_kept`(그대로 둔 id)와 `earlier_redirected`(redirect 한 id)다. 끊김은 구조상 0 이다.
  - 읽는 쪽이 새 사슬로 바뀌기 전에 이 수와 종류별 예(옛 사슬이 이은 연결이 공식인지 추정인지)를 본다.
  - 그 전까지는 옛 사슬을 읽는다. 바꾸는 일은 상수 한 줄이다(`READ_ID_RULES_VERSION`, [ADR-0113](./0113-parcel-lineage-absorbs-reorganizations-and-gates-every-map-bake.md) 2026-12-09 덧붙임).

### §7 에 더한다

공식 근거가 추정을 바꾸는 것도 사람을 기다리지 않는다. 바뀐 수는 실행 요약에 남는다.

### §8 을 고친다

- "증거 등급과 자동 대체" 줄은 "여러 단계 등급과 같은 땅 짝(추정 B)"으로 읽는다. 공식/추정 표시와 자동 대체(§4(c))는 선반에
  올리지 않는다. 지우는 것은 여러 단계 등급과 그 소비자뿐이다.
- **추정 B 는 잰 뒤에 정한다.** 30527 에 인천 서구의 필지 기록이 들어오면 추정 B 가 그 짝을 몇 % 맞히는지 잰다. 표시의 선은 95% 다.
  10월 설계 측정은 건축물대장으로 확인할 수 있던 78건 가운데 77건이 맞았고, 그 하한은 약 93% 다.
- **추정 C(경계선 겹침률)는 지운다.** "커밋 안 된 v3 초안" 줄은 선반이 아니다. 되살릴 제거 PR 이 없고, 닫힌 초안 #2149 는 기록으로만 남는다.
- 제거 PR 은 다시 배치가 기대는 공용 부품(`changed_codes`, `number_changes_since` 같은 것)을 지우지 않는다. 먼저 떼어 낸 뒤 지운다.

### 대체 관계를 고친다

[ADR-0156](./0156-only-decisive-official-evidence-of-the-same-change-contradicts-a-derived-pair.md) §1·§3 과 [ADR-0329](./0329-official-evidence-supersedes-a-recorded-inference-automatically.md) §1·§3 은 대체되지 않고 이 ADR 이 그 위에 선다. 대체되는 것은 [ADR-0156](./0156-only-decisive-official-evidence-of-the-same-change-contradicts-a-derived-pair.md) §2 의 사람에게
보이기와 [ADR-0329](./0329-official-evidence-supersedes-a-recorded-inference-automatically.md) §2·§4(사람의 몫)뿐이다. 두 ADR 의 Status 줄을 그렇게 고친다.

### 이행 순서를 고친다

3. 법정동 짝을 §4 로: 추정 A 두 단계(#2135), 30527 동 행, 다르면 공식이 이김.
4. 계보 도출 v3(#2137): 방법 목록 계약과 선택기 하나, 링크마다 방법·종류·판, 표시.
5. place_id 다시 짓기(#2146): id 는 바꾸지 않고, 옛 id 마다 새 id 하나인지 센다.
6. 선반 항목마다 제거 PR(굽기 대조 관문 #2151). 공용 부품은 먼저 떼어 낸다.
9. (새) 30527 에 서구가 들어오면 추정 B 를 잰다.

## 덧붙임 2026-12-11: 30588 은 지적재조사 전후를 짝짓지 않는다 — 공식 원천이 되지 않는다 (W134)

§1 의 조건(세종 파일이 지적재조사 55·56 전후 필지를 짝지으면 네 번째 공식 원천)을 쟀다. 짝짓지 않는다.

- **잰 것.** Bronze 의 세종 파일(`ABPD_LAND_MOV_ADJ_BEF_AFT_36_202611`, 2026-12-10 수집, 326,219 행, 접수 2012~2026). 행은 접수 한 건
  (접수년도·토지이동종목·행정구역·출장소·접수번호)의 필지마다 이동 전(1)·후(2) 한 줄이다.
- **분할·합병·등록전환은 짝이 있다.** 종목 10·20·21·30·31·77·78 은 접수마다 전과 후가 함께 있다(예: 분할 12,005 건 중 11,973).
  이 짝은 이미 공식으로 받는 토지이동이력 문구(분할·합병 99.99%)와 같은 사건이고, §5 대로 계보를 만들지 않는다.
- **지적재조사는 짝이 없다.**
  - 폐쇄(사유 56)는 종목 90 접수에 있고, 전과 후가 같은 필지다(종목 90 의 431 건 모두 전 = 후). 어디로 갔는지 적지 않는다.
  - 완료(사유 55)는 종목 64 접수에 후(2)만 있다(22 건, 4,842 필지). 전 필지가 없다.
  - 폐쇄 접수와 완료 접수를 잇는 칸이 없다. 필지가 겹치는 정도로 짝지을 수는 있지만 그것은 추정이고 §2 의 선반이다.
- **번호는 대부분 그대로 산다.** 폐쇄된 5,720 PNU 가운데 4,603 은 완료 때 같은 번호로 다시 등록된다. 두 판이 함께 가진 PNU 이므로
  등록부는 같은 id 를 잇는다(공식 근거가 따로 필요 없다). 새 번호 239 와 사라진 번호 1,117 은 공식 1:1 짝이 없어 §4(e) 대로 잇지 않는다.
- **정한 것.** 30588 은 공식 링크 원천이 아니다. 수집(Bronze)은 그대로 둔다(사장 2026-12-09: 모든 원천 수집). §5 의 단서와
  이행 순서 8 은 이것으로 닫는다.

> 2026-12-12 덧붙임 (W134d, 출시 전 한 판, 코디네이터 결정 A): `silver.parcel_lineage`·`silver.parcel_lineage_run` 을 조정기 rebuild
> (`2026-12-12-lineage-rules-v3-only`)로 비우고 계보 레인이 rules v3 로만 다시 도출한다. 옛 규칙(v1·v2, 추정 링크와
> `jurisdiction_transfer`)의 묶음은 표에 남지 않는다. 그래서 읽는 쪽(`current_lineage`)은 표식이 가리키는 실행과 스튜어드 행만 읽는다.
> 표식 없는 묶음을 "가장 새 규칙"으로 읽던 대체 경로와, 표식 이전 묶음에 표식을 달던 `seed_markers` 는 지웠다. 스튜어드 행은 fold 가
> Postgres 의 서 있는 결정을 전부 다시 내보내고 표가 가진 것만 빼므로(`without_held`) 다음 레인 실행에서 돌아온다. 그 실행의
> `lineage-steward-fold-export-json.rows`(Postgres 결정 수)와 fold 요약의 `rows` 가 같아야 한다. 다르면 멈춘다.
> `lineage_carry` 의 `jurisdiction_transfer` 는 그 결정들의 관계를 본 뒤 지운다(스튜어드 행의 관계는 옛 검토 항목 후보의 관계다).
