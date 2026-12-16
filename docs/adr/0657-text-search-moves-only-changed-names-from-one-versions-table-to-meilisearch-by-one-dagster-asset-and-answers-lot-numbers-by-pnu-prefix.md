# ADR 0657: 텍스트 검색은 이름 판 표 하나(gold.search_name)를 Dagster 자산 하나가 Meilisearch 에 바뀐 것만 옮기고, 지번은 법정동 코드와 번호로 PNU 접두를 찾는다

- Status: Accepted — 코디네이터 2026-12-16(설계 메모 승인, 번호 msg_abd1a9cf15ea). 사장 2026-12-16: Meilisearch 이름만·지번은 DuckDB·타자마다·상시 Fargate 작업 하나 + cloudflared(≈ $25.5/월) 승인.
- Date: 2026-12-17
- Builds on: [ADR-0655](./0655-one-api-platform-one-gateway-one-openapi-document-one-key-system-with-three-domains-and-scoped-keys.md) 결정 3(상시 작업 하나)·10(이름만, 타자마다)·E6(이름 색인 원본) — 이 ADR 은 0655 를 고치지 않고 그것을 짓는 방법을 정한다. [ADR-0564](./0564-a-gold-of-row-versions-is-born-as-its-own-versions-table-beside-the-replaced-one-and-its-current-row-rule-is-rendered-once-in-the-contract-artifact.md)(판 표)·[ADR-0615](./0615-a-duckdb-gold-lane-is-a-dagster-asset-partitioned-by-sido-and-the-status-of-a-part-is-dagsters-not-ours.md)(표 전체 레인)·[ADR-0646](./0646-every-parcel-source-reaches-a-place-in-three-steps-a-pnu-as-of-its-own-date-one-bridge-to-place-id-and-joins-on-place-id-only.md)(place_id)·[ADR-0656](./0656-a-versioned-table-keeps-its-current-rows-in-a-companion-current-table-that-the-commit-of-each-append-follows-for-the-keys-it-touched.md)(현재 행)·[ADR-0641](./0641-identity-runs-on-aws-as-a-fresh-zitadel-v4-with-login-v2-and-a-tunnel-in-one-task.md)(작업 하나 안의 터널)

## 맥락

ADR-0655 는 검색의 모양을 정했다: 산단·읍면동/리·도로·공장·매물의 **이름만** Meilisearch 에 넣고, 지번 번호는 DuckDB 가 답하며, 요청 하나가 종류별로 묶은 결과를 돌려준다. 남은 것은 넷이다 — 이름을 어디서 모으나, 색인을 언제·어떻게 고치나, 요청이 어디를 지나나, 사라진 이름을 어떻게 지우나.

## 결정

1. **이름의 원천은 판 표 하나, `gold.search_name`(E6).** 키 `name_id` = `<종류>:<원천 키>`. 열: `kind`, `name`, `aliases`(원천의 다른 표기), `chosung`(초성, 빌드 SQL 이 음절 산술로), `sido`·`sigungu`·`legal_dong_code`, `place_id`·`complex_id`(가리키는 것), `lon`·`lat`.

   | 종류 | 원천 | 현재 행을 읽는 곳 |
   |---|---|---|
   | 산단 | `gold.industrial_complex_profile`(현재 코드로 옮긴 산단 목록) + 경계 중심 `gold.industrial_complex_boundary_served` | 계약의 규칙 렌더링 하나(ADR-0564 §4). 동반 표(ADR-0656)가 이 표들로 넓어지면 그것을 읽는다 |
   | 시도·시군구·읍면동·리 | 법정동 이름 = 가장 새 법정동 스냅숏의 존재 행(`place_identity_stage` 의 이름 읽기 하나) + 읍면동 중심 `gold.administrative_boundary_served` | SSOT 1 의 읽기 모델(`silver.legal_dong_code_current`)은 코드→현재 코드만 담고 이름이 없다: 이름은 오늘 있는 읽기 하나를 쓴다 |
   | 공장 | `silver.registered_factory` 의 가장 새 판, PNU → place_id 는 해석기 하나(`place_id_join`) | 판(Editions) 표의 공용 읽기 |
   | 도로 | juso 도로구간 — Silver 가 아직 없다(ADR-0475, Bronze 0) | 생기면 한 줄 |
   | 매물 제목 | ADR-0655 도메인 2 의 변경 이벤트 | 도메인 2 설계 때 |

   짓는 곳은 표 전체 레인의 공용 짓기(ADR-0615, `WholeTableStage`): 원천이 작아(합 수십만 행) 매번 다시 계산하고, 공용 짓기가 현재 행과 `row_digest` 로 비교해 **바뀐 키만 덧붙이고 사라진 키는 `row_state = removed` 를 덧붙인다**. 새 diff 코드는 없다. 출시 전이라 옛 표 없이 자기 이름의 판 표로 태어난다.

2. **색인은 Dagster 자산 하나 `search/name_index` 가 고친다 — 바뀐 이름만.** `gold.search_name` 의 아래 자산이고, 위가 새 스냅숏을 내면 돈다(Dagster 기본 자동 조건). 실행은 발행기 서브커맨드 하나(`sync-search-names`):
   1. Meilisearch 의 작은 색인 `_sync` 에서 마지막으로 적용한 `version_seq` 를 읽는다.
   2. 있으면 그 뒤에 덧붙은 행만 읽어 바뀐 행은 문서 덧붙이기·바꾸기(주키 `name_id`), 제거 표시는 id 로 지우기.
   3. 없으면(처음, 작업이 새로 떠 디스크가 빔) 현재 행 전부로 `names_next` 를 짓고 색인 맞바꾸기(swap) — 서빙 중 빈 색인이 없다.
   4. 색인 설정(검색·거르기·정렬 속성, 두 글자 오타 `minWordSizeForTypos.oneTypo = 2`)은 `config/search-index.contract.json` 한 곳에서 읽어 매번 적용한다(멱등).
   5. Meilisearch 의 작업이 끝날 때까지 기다린 뒤 적용한 `version_seq` 를 `_sync` 에 쓴다.

   막는 자산 검사: 색인 문서 수 = `gold.search_name` 현재 행 수(범위별). 작업이 새로 뜰 때는 같은 이미지의 같은 서브커맨드가 **init 컨테이너**로 한 번 돈다(ECS 컨테이너 의존 `SUCCESS`) — 코드 길은 하나, 부르는 곳이 둘이다. 덧붙이기·바꾸기·지우기·맞바꾸기는 Meilisearch 기본 기능이고 우리 검색 엔진 코드는 없다.

3. **서빙 길.** 브라우저 → Cloudflare Worker(공개 키·출처·레이트 리밋, ADR-0655 결정 6) → cloudflared 터널 → **ADR-0655 도메인 1 서비스**의 첫 경로 `GET /v1/search?q=&lat=&lon=`(코디네이터 2026-12-16: 0655 의 뒤 경로도 같은 서비스로).
   - 이름: Meilisearch multi-search 한 번 — 종류마다 질의 하나(`kind` 거르기, 각 몇 개, 지도 중심에서 `_geo` 정렬).
   - 지번 번호(`고잔동 123-4`): Meilisearch 가 찾은 동의 법정동 코드 + 번호 → PNU 접두(`동 10자리 + 산 1/2 + 본번 4 + 부번 4`). 지번은 PNU 안에 있으므로 주소 표(E5) 없이 된다. 읽는 곳은 `gold.place_id_registry` 의 현재 필지 코드를 서비스가 작업 디스크의 DuckDB 파일에 코드 순으로 둔 사본(작업 시작과 등록부 스냅숏이 움직일 때 같은 sync 길이 고친다). 도로명 주소는 E5 몫이다.
   - 작업 하나(Fargate ARM 0.5 vCPU·4 GB, 서울, 상시): init(sync) → Meilisearch(공식 이미지, 버전은 버전 계약에 핀) · 도메인 1 서비스 · cloudflared. 들어오는 로드 밸런서 없음. Dagster 실행은 같은 VPC 의 서비스 이름으로 Meilisearch 에 닿고, 보안 그룹은 Dagster 실행에서 오는 7700 만 연다. Meilisearch 키는 둘(쓰기용·검색 전용), Secrets Manager.

4. **지우기.** 원천에서 사라진 키(산단 폐지, 공장 판에서 빠짐, 법정동 폐지·합침)는 1번의 공용 짓기가 제거 표시로 남기고 2번이 id 로 지운다. 맞바꾸기로 다시 지을 때는 현재 행만 쓰므로 표시는 저절로 빠진다. 2번의 검사가 수를 맞추므로 놓친 지우기는 실패로 보인다.

5. **얇은 조각 먼저: 인천(28).** 판 표는 전국 하나(작아서 분할 없음)이고, 색인·서빙의 첫 범위는 인천이다. 서울에서 끝까지 p95(목표 100 ms)와 질의 표(남동·남동공단·오타·초성)로 확인한 뒤 전국.

## 결과

- 이름은 원천의 바뀐 행에서만 색인에 들어가고, 색인은 정본이 아니다: 디스크를 잃어도 같은 길이 판 표에서 다시 짓는다(측정 40초, ADR-0655).
- 고정비는 ADR-0655 의 작업 하나 그대로다.
- 아직 없음: 도로 이름(juso Silver), 매물 제목(도메인 2), 공장 좌표(필지 중심점 출력이 생기면 — 그 전엔 `_geo` 없이 뒤로), 동반 표로의 이동(ADR-0656 이 넓어질 때).
