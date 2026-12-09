# ADR 0646: data.go.kr OpenAPI 는 한 스냅숏 수집기가 통째로 받고, 이용조건은 카탈로그에 기록만 한다

- Status: Accepted
- Date: 2026-12-09

## Context

- **사장 결정(2026-12-09).** 이용조건은 기록만 하고, 그 때문에 원천을 빼지 않는다.
  - 작업자가 적은 "공공누리 제4유형 원천은 받지 않는다" 규칙은 사장 결정이 아니었다. 그래서 지웠다(W137b, 산업 부동산 자료 지형 §8).
  - 그 규칙이 뺐던 원천에 OpenAPI 4종이 있었다: KRX 상장종목 15094775, 도시침수지도 15141734, 하천범람지도 15141722, 워크넷 강소기업 3071251.
- **실측(2026-12-09, data.go.kr 상세 페이지와 그 안의 Swagger).**

| 원천 | 제공형태 | 호출처 | 우리 data.go.kr 열쇠 | 이용조건 |
|---|---|---|---|---|
| KRX 상장종목 15094775 | REST | `apis.data.go.kr/1160100/GetKrxListedInfoService_V2/getItemInfo_V2` | 쓴다 | 제3자 권리 포함, 공공누리 제4유형 |
| 도시침수 침수심 통계 15141716 | REST | `apis.data.go.kr/1480964/InquireSaCtyFLService/get-list` | 쓴다 | 공공누리 제4유형 |
| 도시침수지도 15141734 | LINK, WMS | 한강홍수통제소 지도 그림 | 해당 없음 | 공공누리 제4유형 |
| 하천범람지도 15141722 | LINK, WMS | 한강홍수통제소 지도 그림 | 해당 없음 | 공공누리 제4유형 |
| 워크넷 강소기업 3071251 | LINK | 고용24 OPEN-API(기업회원 가입·담당자 심사 뒤 인증키) | 해당 없음 | 제3자 권리 포함, 공공누리 제4유형 |

- 같은 홍수위험지도는 SHP 묶음(15077744, floodmap 포털)에 도형으로 들어 있다. 지도 그림 WMS 는 그 도형을 그린 것이다.
- 도시침수 침수심 통계(15141716)는 같은 기관의 REST 로, 처음 목록에 없었다. 같은 PR 에 넣는다(코디네이터 2026-12-09).
- 지금 data.go.kr OpenAPI 수집기는 원천마다 하나씩이다(실거래 RTMS, 온비드, LH 공고). 그런데 둘 다 "모든 쪽을 묻고, 수가 맞으면 Bronze 객체 하나"인 같은 일이다.

## Decision

1. **이용조건은 카탈로그에 기록만 한다.**
   - 엔드포인트 카탈로그의 `license` 에 제공자 표기(`terms`), 읽은 곳(`read_from`), 읽은 날(`read_on`)을 적는다.
   - 다른 곳에 사본 페이지가 있으면 `mirror` 에 그 표기를 함께 적는다.
   - 이용조건은 수집 여부를 가르지 않는다.
2. **통째로 읽는 data.go.kr OpenAPI 는 한 수집기가 받는다.**
   - 수집기는 `collect-data-go-kr-open-api-snapshots` 이고, 계약은 `infra/lakehouse/contracts/data-go-kr-open-api-snapshot.contract.json` 이다.
   - AWS 레인 `data_go_kr_open_api_snapshot_collect` 가 돌린다. 호스트 사본은 없고(handover `none`), 하루 한 번 14:00 KST 에 돈다.
   - API 마다 단위가 있다. 새 API 는 계약 한 줄과 카탈로그 한 줄로 더한다.
     - `day`: 기준일 하나가 단위다. `history_from` 부터 어제(KST)까지, 최근 것부터 묻는다.
       - 행이 있었던 날은 다시 묻지 않는다.
       - 행이 없던 날은 `settle_days` 가 지날 때까지 다시 묻는다. 제공자는 다음 영업일에 올리고, 휴일은 계속 비어 있기 때문이다.
     - `whole`: 답 전체가 단위다. `refresh_days` 마다 다시 읽는다.
   - 단위는 모든 쪽이 답하고 쪽의 행 수가 제공자의 수와 같을 때만 Bronze 객체 하나가 된다. RTMS 달과 같은 규칙이다.
   - 행이 없는 단위는 레인 상태에만 적는다.
   - 호출은 data.go.kr 공용 호출(ADR-0629)로 한다. API 마다 스스로 맞추는 속도로 묻고, 제공자 할당량을 다 쓴다. 할당량 응답을 받으면 그 KST 날에는 쉰다.
   - KRX 는 2020년 첫 거래일부터 받는다(`day`, `basDt`). 침수심 통계는 한 달마다 통째로 받는다(`whole`).
3. **WMS 2종은 SHP 묶음이 덮는다(`file_covers_the_api`).**
   - 묶음을 먼저 받는다는 원칙에 따라 지도 그림은 받지 않는다.
   - 같은 도형은 홍수위험지도 SHP(15077744)를 floodmap 포털 수집기가 받는다. 그 수집기는 따로 짓는다.
4. **워크넷 강소기업은 미룬다(`deferred_by_owner`).**
   - 고용24 기업회원 가입이 필요하다. 사장이 이를 미뤘다(2026-12-09).
   - 카탈로그에는 들어가지만 묻지 않는다.
   - 판정 `deferred_by_owner` 는 이 ADR 이 ADR-0400 의 목록에 더한다(의도적, `scripts/catalog/pipeline_graph.py` `COLLECTION_VERDICTS`).

## Consequences

- **새 원천.** Bronze 원천 `datagokr__krx_listed_item` 과 `datagokr__urban_flood_depth_area_statistics` 가 생긴다. Silver 는 이 ADR 밖이다.
- **첫 실행이 확인하는 것.**
  - 우리 열쇠가 두 서비스에 등록되어 있는가. `SERVICE_KEY_IS_NOT_REGISTERED` 가 나오면 코디네이터에게 보고한다.
  - 결과 코드(`00` / `03`)와 JSON 답의 모양.
- **KRX 첫 채움의 크기.** 2020년부터 평일 약 1,550일이다. 날마다 쪽 3개쯤이니 개발 계정 하루 10,000회 안에 든다. 할당량이 막으면 다음 날 이어서 묻는다.
- **기존 수집기.** RTMS·온비드·LH 수집기는 그대로 둔다. 원천마다 다른 계획(달·시군구, 공고 목록)이 있기 때문이다.
