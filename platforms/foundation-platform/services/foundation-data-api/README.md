---
status: current
owner: foundation-platform
doc_type: README
last_reviewed: 2027-01-01
---

# foundation-data-api

API 플랫폼 도메인 1(공개 데이터)의 서비스입니다. 첫 경로는 텍스트 검색 `GET /v1/search` 이고, 장소 `GET /v1/places/{place_id}`(정체·번호의 이력. 아래의 땅 하나의 답에서 옮겨 적는 옛 주소)·`GET /v1/places:lookup?pnu=`(303, 레인이 지은 번호 → 땅 파일)·땅 주변의 시설 `GET /v1/parcels/{번호 19자리나 장소 번호}/nearby`(물을 때 땅의 점에서 셈, 점을 모르면 `located: false`)·등록공장마다의 점과 신고된 업종 `GET /v1/factories/points`(회사 이름 없음, 사람 수는 묶음. 다 지어 둔 답이라 아래의 주소로 보냄), 시군구나 읍면동마다 업종이나 자리를 모르는 공장 수 `GET /v1/industries/regions?level=`, 업종표와 자주 찾는 말 `GET /v1/industries`·필터 속성 `GET /v1/queryables`(필터 목록 하나의 places 칸)·지역 `GET /v1/regions?parent=`(E7)·법정동 코드 여럿이 지금 가리키는 지역 `GET /v1/regions:lookup?codes=`·산업단지가 있는 법정동이나 법정동 하나의 토지, 상업·업무, 공장 실거래 `GET /v1/deals?kind=land|commercial|factory&complex_ids=`·`&legal_dong_code=`(물을 때 그 법정동의 거래만 읽어 셈, 필지를 찾지 못한 거래도 한 번씩 셈, `year=` 이면 그 해의 거래, `zone=` 이나 필지의 용도지역 말 `land_use=` 이면 그 용도지역만)·지도에 올릴 실거래: 멀리서는 시군구나 읍면동마다 최근 1년의 건수와 값 `GET /v1/deals/regions?kind=&level=`(다 지어 둔 답), 가까이서는 지도 한 칸의 필지에 놓인 거래 `GET /v1/deals/cells/14/{x}/{y}`(거르기는 화면이 하므로 주소에 없음)가 옆에 있습니다. ㎡당 값은 여기 한 곳에서 셉니다: 통째로 판 거래는 땅 넓이로, 호실(집합)은 건물 넓이로 나누고, 지분은 가운데 값에서 빼고, 원천이 구분을 적지 않은 것은 `unknown` 으로 둡니다. 목록·개수 경로도 이 서비스로 옵니다.

- 땅 하나의 답: `GET /v1/parcels/{번호 19자리나 장소 번호}` 가 자리와 갈래마다의 상태(있음·없음·아직·가림)와 값을 한 번에 답합니다. 호실은 `/v1/parcels/{…}/units`, 호별 공시가격은 `/v1/parcels/{…}/unit-prices`(건물마다 한 줄, `?register_pk=` 이면 그 건물만), 산업단지는 `GET /v1/complexes`(목록)·`GET /v1/complexes/{단지 번호}`, 판의 이름과 갈래마다의 출처·기준일은 `GET /v1/edition` 입니다. 작업 저장소의 서빙 파일에서 물은 것의 토막만 읽고(크레이트 `foundation-serving-files`), 물음 하나는 판 하나로 끝까지 답합니다. 닫은 것은 그 갈래만 가립니다(계약 `public_closing`).
- 계약: [`generated/openapi/data.v1.json`](../../generated/openapi/data.v1.json) — `cargo run -p foundation-data-api --bin export-data-openapi -- generated/openapi/data.v1.json`
- 돌아가는 곳: Meilisearch·cloudflared 와 같은 작업, 두 구역에 한 대씩(`infra/aws/data-api.tf`). 엔진이 멈추면 찾기만 안 되고 나머지는 그대로 답합니다.
- 다 지어 둔 답: 물음에 따라 달라지지 않는 큰 답은 레인이 압축까지 해 두고, 묻는 주소는 `GET /v1/answers/{자료}/{이름}` 으로 보냅니다(307). 이름이 내용의 지문이라 그 주소의 답은 바뀌지 않고, 앞문과 브라우저가 오래 보관합니다(`answers.rs`).
- 읽는 것: 작업 저장소의 서빙 파일(작은 표는 판을 열 때 통째로, 나머지는 물은 토막만), 같은 작업의 init 이 남긴 검색 전용 키와 지역을 부르는 말(엔진의 동의어 그대로: 줄임말과 옛 이름). 실거래도 판의 서빙 파일이라 새 거래는 판의 목록이 바뀔 때 보입니다.
- 껍데기: 문·오류·기록·한도·시작은 `service-shell` 이 합니다. 오류는 `application/problem+json` 의 `code` 로 가르고, 한 물음은 3초 안에 끝나거나 504 입니다.
- 헬스: 작업의 건강 확인은 판에서 읽는 답 하나(`/v1/regions`)를 묻습니다. `/healthz` 는 프로그램이 떠 있는지만 말합니다
