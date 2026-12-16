# ADR 0651: by-PNU 문서의 읽기 저장소를 서울 DynamoDB 로 옮기는 안 — 먼저 한 레인·한 시도의 섀도로 잰다

- Status: Rejected (지금은, 사장 2026-12-16 — 아래 「판정」, 다시 열 조건 있음)
- Date: 2026-12-15

## Context

W142 의 점검(2026-12-15, `orca-coord/w142-serving-paradigm.md`)에서 나온 사실이다.

- 굽기 쪽(변경 집합 `row_digest`, 문서 빌더, 스키마 레지스트리, 섹션 묶음)은 업계 표준이다. Voldemort·Venice 의 일괄 푸시, PMTiles 가 같은 방식이다.
- 패널 cold p95 는 약 1.1 s 다(목표 0.3 s, ADR-0649 SLO). 원인은 묶음 형식이 아니라 R2 가 아무도 안 읽은 바이트를 처음 읽는 시간이다(ADR-0154 Context 3, W139c: 동의 첫 PNU 709 ms, 둘째부터 0.16–0.25 s). R2 위에 얹는 모든 방식이 같은 값을 치른다.
- 그 문제의 표준 답은 "빠른 저장소 위의 키-값 저장소에 일괄 적재하고, 바뀐 키만 upsert"다. AWS 를 전제로 하면 관리형 판은 DynamoDB(ap-northeast-2)다.

W142 가 보지 못한 제약(코디네이터, 2026-12-15)도 있다.

- 서울 CloudFront 앞문(ADR-0461)은 우리가 읽기만 하는 계정에 있다. 섀도는 우리 계정 091109217099 안에서 서빙한다.
- CI 는 함수에 리소스 정책을 붙일 수 없다. 고정 층(infra/aws-ci-root, ADR-0640)의 천장과 작업 경계가 `ci.sharing` 의 `lambda:AddPermission`·`lambda:CreateFunctionUrlConfig` 를 거부한다. 그래서 Lambda 함수 URL 과, 그 앞에 OAC 로 붙이는 CloudFront 는 쓸 수 없다. 코디네이터는 고정 층을 그대로 두기로 했다.
- 대지권 레인(parcel-land-rights)은 아직 ai-server Airflow(`by_pnu_serving_bake`)에서 굽는다. AWS 에서 굽는 레인은 `run-by-pnu-bake`(ADR-0635 덧붙임)의 종류 레인이다. 코디네이터는 parcel-ownership 을 고르고, DynamoDB 쓰기를 Rust 굽기 안에 공식 aws-sdk-dynamodb 로 넣으라고 했다. 굽기는 어차피 AWS 로 옮겨 가고, R2 묶음에서 읽어 내는 별도 작업은 버릴 코드가 되기 때문이다.

## Decision

이 ADR 은 측정을 기다리는 제안이다. 아래 얇은 조각이 실데이터에서 판정을 낸다. 넓힐지는 사장이 숫자와 비용 차이를 보고 정한다.

1. **표 하나, 온디맨드.** `<project>-by-pnu-shadow`, PK `pnu`(S)·SK `lane`(S)다. 항목은 `doc`(B: 묶음이 가진 gzip 멤버 그대로), `generation`·`patch`(N)를 가진다. 쪽 나뉜 문서(ADR-0325)는 `pages`, 항목 한도(400 KB)를 넘는 문서는 `oversize` 표시만 가진다. 레인마다 표지 항목 `#projected` 하나가 무엇을 반영했는지(섹션별 세대와 패치)를 적는다. 표는 묶음의 투영이다. 묶음에서 다시 만들 수 있으므로 정본이 아니다. 섀도 동안 백업과 PITR 은 켜지 않는다.
2. **켜는 곳은 레인의 계약 한 줄이다.** `config/aws-platform.contract.json` `collect.lanes.by_pnu_parcel_ownership_bake.environment` 의 `SHADOW_TABLE`·`SHADOW_SIDO`(30, 대전)다. 굽기는 그 환경을 읽는다. `infra/aws/by-pnu-shadow.tf` 는 그 줄을 가진 레인을 찾아 표를 만들고, 그 레인의 실행 역할에 표 쓰기만 준다. 설정은 `by_pnu_shadow` 블록(런타임·메모리·로그 보존·스로틀)에 있다.
3. **쓰기는 굽기의 일이다.** `run-by-pnu-bake` 가 끝나면 무엇을 했든(바꾼 것이 없어도) `by_pnu_bake_lane/shadow.rs` 가 표를 서빙 manifest 까지 따라잡게 한다.
   - 섹션의 기준 세대가 바뀌었으면 그 시도의 기준 묶음 전부와 그 위의 패치를 차례로 쓴다.
   - 아니면 아직 쓰지 않은 패치만 오래된 것부터 쓴다. 나중 패치가 앞의 것을 덮고, 묘비는 지운다.
   - 패치가 그 시도의 동을 하나도 담지 않으면 읽지 않는다(`units`).
   - 쓰기는 `BatchWriteItem` 25개씩, 동시 16 묶음이다. 처리되지 못한 항목은 간격을 늘려 다시 보낸다.
   - 섀도가 실패해도 그 실행의 결과는 바뀌지 않는다. 섀도는 굽기를 실패시키지 않는다.
4. **읽기 길은 서울의 HTTP API 다.** `GET /parcels/<kind>/by-pnu/<pnu>` 로, 게이트웨이와 같은 경로다.
   - Lambda 연동은 자격 역할(`credentials_arn`)을 쓴다. API Gateway 가 그 역할로 함수를 부르므로 리소스 정책이 필요 없다.
   - Lambda(python3.14, arm64, 512 MB)는 `GetItem`(최종 일관 읽기) 하나로, 게이트웨이와 같은 답을 낸다: gzip 멤버 그대로, `Content-Encoding: gzip`, 계약의 content type·cache control. 없는 PNU 는 404, 쪽 나뉨·초과 문서는 404 에 `X-Shadow-Skip` 이다.
   - 스테이지 스로틀(초당 50, 순간 100)이 주소를 찾은 남이 쓸 수 있는 돈을 묶는다. 시험의 가장 높은 섀도 속도는 초당 약 40 번이다. 하루 최악은 약 430만 건, 약 7 USD 다. Worker 의 방문자 한도(`visitor_rate_limit`) 같은 방문자별 통제는 없다. 그래서 섀도 API 는 측정하는 동안만 둔다. 판정을 보고한 뒤 따로 PR 을 내서 API·스테이지·함수를 지운다. 표는 사장이 결정할 때까지 남긴다.
   - CI 적용 역할은 이 표와 HTTP API 만 관리하는 정책 하나를 더 받는다(`apply_serving`). 관리형 정책 열 칸 중 마지막 칸이다.
5. **측정은 W139 의 cold·soak 모양이다.** `load-test.contract.json` 의 `shadow` 흐름과 `shadow_cold`·`shadow_soak` 시나리오로 잰다.
   - 한 번 볼 때 대전 안의 필지 타일 하나를 고르고, 그 타일의 대전 PNU 두 개를 두 길로 함께 읽은 뒤 한 번 더 읽는다. 처음 읽기가 cold, 다시 읽기가 warm 이다.
   - 바이트 비교는 상태와 디코딩한 본문으로 한다. 결과는 `shadow_compared{read,outcome}` 에 남는다.
   - 지연은 `shadow_ms{path,read}` 에 남는다.
   - 러너는 `shadow_url`(HTTP API 의 그 지역 기본 주소)만 받고, 다른 시나리오에는 그 인자를 거부한다.
   - Lambda cold start 는 로그의 `REPORT … Init Duration` 으로 센다.
6. **통과 기준.** 읽은 모든 키에서 바이트가 같고(쪽 나뉨·초과는 따로 셈), DynamoDB 길의 cold p95 ≤ 0.3 s 여야 한다.
   - 통과하면 숫자와 출시 트래픽의 월 비용 차이를 사장에게 올린다. 넓히기 전에 사장이 정한다.
   - Lambda cold start 가 p95 를 0.3 s 위로 밀면, 결론 전에 API Gateway 의 DynamoDB 직접 연동(Lambda 없음)을 두 번째 변형으로 잰다(코디네이터 2026-12-15).
   - 실패하면 R2 묶음과 W139d 의 데우기(ADR-0650)가 계속 길이다.

## Consequences

- **비용(계산, 서울 온디맨드 가격, 2026-12-15).**
  - 대전 소유자 문서의 첫 적재 쓰기는 약 0.3–0.5 USD, 저장은 월 0.1 USD 미만이다.
  - 시험 한 번의 읽기는 0.01 USD 미만이다.
  - 출시 트래픽(문서 읽기 월 9천만)에서 HTTP API 는 백만 건에 약 1.3 USD, Lambda 는 약 0.33 USD, DynamoDB 읽기는 약 0.07 USD 다. 함수 URL 이면 HTTP API 몫이 빠진다. 그러려면 고정 층을 바꿔야 하므로 사장의 결정이다.
  - 출시 숫자는 측정 보고서가 다시 적는다.
- **append-only 와의 관계.** DynamoDB 는 항목을 덮어쓴다. 섀도는 묶음(쌓이는 정본)의 투영으로 둔다. 운영으로 넓힐 때 `(pnu, generation)` 으로 쌓을지, 되돌리기를 manifest 7일(ADR-0274 §5)에서 PITR 로 바꿀지는 사장이 정한다.
- **대전에서 R2 길은 빨리 데워진다.** 같은 동의 둘째 PNU 부터 머리가 Worker 에 남는다(W139c). 그래서 섀도의 R2 cold 는 전국 cold(1.1 s)보다 낮게 나올 수 있다. 보고서는 두 숫자를 함께 적는다.
- **비교 길이가 다르다.** R2 길은 서울 앞문(다른 계정의 CloudFront)을 거치고, 섀도 길은 HTTP API 로 바로 간다. 서울 안 한 번의 경유 차이다.
- **넓힐 때.** 함수 대신 기존 ECS API 에 붙이면 Lambda cold start 가 사라진다. 나머지 레인은 `SHADOW_TABLE` 한 줄로 따라온다. 호스트 굽기 레인은 AWS 로 옮긴 뒤에 따라온다.

2026-12-15: 구현 점검 — Proposed 유지. 남은 것: 섀도 실측(shadow_cold·shadow_soak의 바이트 비교, cold·warm p95, Lambda cold start), 출시 트래픽 비용 차이, 사장의 넓히기 결정.

## 판정 (2026-12-16): 지금은 Rejected

사장 결정(2026-12-16): 첫 보기에 약 1초는 받아들일 수 있다. 그래서 R2 묶음을 그대로 두고 저장소를 바꾸지 않는다. 출시 전에는 두 번째 길을 두지 않는다. 섀도(표, 레인의 표 쓰기 권한, 굽기 안의 DynamoDB 쓰기, 읽기 Lambda, HTTP API, prod-check 의 섀도 읽기, 계약 항목)는 모두 지웠다(W142b).

### 잰 것 (M = 실측, E = 추정·계산)

섀도(소유자 레인, 대전, 러너는 AWS 서울, 2026-12-15, #2420·#2442·#2445):

| 항목 | R2 길(게이트웨이) | DynamoDB 길(HTTP API + Lambda) |
|---|---|---|
| shadow_cold 첫 읽기 p50 / p95 | 86–87 / 109–117 ms (M) | 20–21 / 25–28 ms (M) |
| shadow_cold 다시 읽기 p95 | 7 ms (M) | 25–27 ms (M) |
| shadow_soak(30분) 첫 읽기 p95 | 119–123 ms (M) | 32–41 ms (M) |
| 바이트 비교 | 18,238 키 중 18,238 같음, 다름 0, 건너뜀 0 (M) | 같음 |
| 서버 쪽 GetItem p50 / p95 / p99 | – | 1.0 / 1.4 / 1.8 ms (M, CloudWatch) |
| Lambda | – | 실행 p95 6.3 ms, cold start 18,238번 중 3번, 초기화 최대 1.05 s (M) |

대전 숫자는 작은 레인(소유자)을 좁은 키 범위에서 잰 값이다. 그래서 전국 키로 다시 쟀다(spread_cold, #2450, 2026-12-16, 전국 키 900개, 패널 경로와 필지 레인 18개, 앞문 경유, 요청 16,484번):

| 항목 | R2 첫 읽기 |
|---|---|
| 모든 요청 p95 | 821 ms (M) |
| 패널 경로 p95 | 1,046 ms (M) |
| 큰 레인 p95(nearby·transfer-history·price·characteristics·zoning·forest-ledger·regulation-zones·real-transaction) | 0.85–1.17 s (M) |
| 작은 레인 p95 | 118–241 ms (M) |

W139d 의 1.26 s 는 패널 읽기 셋을 함께 보내고 가장 느린 것까지 기다린 값이라 이 결과와 맞는다.

월 비용(문서 읽기 기준, 앞문 요금은 모든 안이 같아서 뺐다):

| 안 | 첫 읽기 p95(전국) | 지금 / 출시 9천만 / 10배 9억 | 쓰기 비용 | 종속 |
|---|---|---|---|---|
| (a) R2 묶음(지금) | 821 ms (M), 레인별 최대 1.17 s | 약 5 / 65 / 600 USD (E) | AWS→R2 전송 월 약 2–10 USD (E) | Cloudflare Workers + 우리 묶음 형식 |
| (b) PostgreSQL 전용 RDS, ECS API | 15–25 ms (E) | 88 / 88 / 약 185 USD (E) | 거의 0 (AWS 안) | 없음 |
| (c) SlateDB on S3 서울, ECS API | 캐시에 없으면 60–120 ms (공식 문서) | 약 15 / 20 / 50 USD (E) | 약 1 USD (E) | 없음, 단 1.0 이전 판 |
| (d) DynamoDB, ECS API | 10–20 ms (E, 서버 쪽 1.4 ms M) | 38 / 44 / 약 100 USD (E) | 월 약 20 USD (E) | AWS 전용 |
| (d′) DynamoDB, HTTP API + Lambda(섀도 모양) | 25–41 ms (M) | 약 38 / 190 / 1,480 USD (E) | 월 약 20 USD (E) | AWS 전용 |

섀도에 쓴 돈은 모두 1 USD 미만이다.

### 다시 열 조건

다음 가운데 하나가 생기면 이 ADR 을 다시 연다. 비교표의 (b)·(c)·(d)를 실측으로 바꾸는 한 레인·한 시도 섀도부터 한다.

1. **비용.** 실제 트래픽에서 R2 길의 월 비용(Workers 요청 + R2 Class B 읽기 + AWS→R2 쓰기 전송)이 전용 저장소의 월 비용을 넘을 때. 위 표의 추정으로는 문서 읽기가 월 약 1.3억 번을 넘는 곳이다((a) 약 5 USD + 0.66 USD/백만 대 (b) 고정 88 USD). 숫자는 실제 청구서로 다시 잰다.
2. **사용자 불만.** 사용자가 첫 보기 속도를 불평할 때(지원 문의, 이탈, RUM 의 첫 패널 지연).

그 사이 첫 읽기를 줄이는 길은 R2 묶음 위의 머리 데우기(ADR-0650)다. W129 의 첫 `/parcels/by-pnu/` 발행 뒤 spread_cold 를 한 번 더 돌려 데우기가 준 차이를 잰다.
