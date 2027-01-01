---
status: current
owner: foundation-platform
doc_type: README
last_reviewed: 2026-12-26
---

# foundation-data-api

API 플랫폼 도메인 1(공개 데이터)의 서비스입니다. 첫 경로는 텍스트 검색 `GET /v1/search` 이고, 장소 `GET /v1/places/{place_id}`(정체·코드 이력·구운 문서 주소)·`GET /v1/places:lookup?pnu=`(303, 레인과 같은 지번→장소 규칙 하나)·땅 주변의 시설 `GET /v1/parcels/{번호 19자리나 장소 번호}/nearby`(물을 때 땅의 점에서 셈, 점을 모르면 `located: false`)·등록공장마다의 점과 신고된 업종 `GET /v1/factories/points`(회사 이름 없음, 사람 수는 묶음. 다 지어 둔 답이라 아래의 주소로 보냄), 시군구나 읍면동마다 업종이나 자리를 모르는 공장 수 `GET /v1/industries/regions?level=`, 업종표와 자주 찾는 말 `GET /v1/industries`·필터 속성 `GET /v1/queryables`(필터 목록 하나의 places 칸)·지역 `GET /v1/regions?parent=`(E7)·법정동 코드 여럿이 지금 가리키는 지역 `GET /v1/regions:lookup?codes=`·산업단지가 있는 법정동이나 법정동 하나의 토지, 상업·업무, 공장 실거래 `GET /v1/deals?kind=land|commercial|factory&complex_ids=`·`&legal_dong_code=`(물을 때 사본에서 셈, 필지를 찾지 못한 거래도 한 번씩 셈, `year=` 이면 그 해의 거래, `zone=` 이나 필지의 용도지역 말 `land_use=` 이면 그 용도지역만)·지도에 올릴 실거래: 멀리서는 시군구나 읍면동마다 최근 1년의 건수와 값 `GET /v1/deals/regions?kind=&level=`, 가까이서는 지도 한 칸의 필지에 놓인 거래 `GET /v1/deals/cells/14/{x}/{y}`(거르기는 화면이 하므로 주소에 없음)가 옆에 있습니다. ㎡당 값은 여기 한 곳에서 셉니다: 통째로 판 거래는 땅 넓이로, 호실(집합)은 건물 넓이로 나누고, 지분은 가운데 값에서 빼고, 원천이 구분을 적지 않은 것은 `unknown` 으로 둡니다. 목록·개수 경로도 이 서비스로 옵니다.

- 땅 하나의 답: `GET /v1/parcels/{번호 19자리나 장소 번호}` 가 자리와 갈래마다의 상태(있음·없음·아직·가림)와 값을 한 번에 답합니다. 호실은 `/v1/parcels/{…}/units`, 호별 공시가격은 `/v1/parcels/{…}/unit-prices`(건물마다 한 줄, `?register_pk=` 이면 그 건물만), 산업단지는 `GET /v1/complexes`(목록)·`GET /v1/complexes/{단지 번호}`, 판의 이름과 갈래마다의 출처·기준일은 `GET /v1/edition` 입니다. 사본이 아니라 작업 저장소의 서빙 파일에서 물은 것의 토막만 읽고(크레이트 `foundation-serving-files`), 물음 하나는 판 하나로 끝까지 답합니다. 닫은 것은 그 갈래만 가립니다(계약 `public_closing`).
- 계약: [`generated/openapi/data.v1.json`](../../generated/openapi/data.v1.json) — `cargo run -p foundation-data-api --bin export-data-openapi -- generated/openapi/data.v1.json`
- 돌아가는 곳: 검색 작업 하나(Meilisearch·cloudflared 와 같은 작업, 루프백에서만 듣는다)
- 다 지어 둔 답: 물음에 따라 달라지지 않는 큰 답은 레인이 압축까지 해 두고, 묻는 주소는 `GET /v1/answers/{자료}/{이름}` 으로 보냅니다(307). 이름이 내용의 지문이라 그 주소의 답은 바뀌지 않고, 앞문과 브라우저가 오래 보관합니다(`answers.rs`).
- 읽는 것: 같은 작업의 init 이 남긴 검색 전용 키, 지역을 부르는 말(엔진의 동의어 그대로: 줄임말과 옛 이름), 등록부·지역 사본, 종류와 계약 해마다 하나씩인 실거래 파일들과 단지 경계가 품는 필지의 거래 파일 하나와 지번을 다 준 거래를 필지의 점에 놓은 해마다의 파일(`config/search-index.contract.json` 의 `serving_files`·`parcels`·`places`·`regions`·`complexes`·`deals_by_year`). 돌아가는 동안에도 작업 저장소의 기록을 5분마다 물어 새 사본이 있으면 받아 바꿉니다(`copy.rs`, 재배포 없음, 돌던 질의는 옛 사본에서 끝남). 현재 행은 사본을 만들 때 표 계약의 규칙이 정하고, 서비스는 정하지 않습니다.
- 헬스: `/healthz`
