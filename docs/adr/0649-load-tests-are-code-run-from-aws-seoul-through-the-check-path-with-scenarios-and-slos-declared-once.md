# ADR 0649: 부하 시험은 코드다 — AWS 서울에서 점검 길(ADR-0648)로 돌고, 시나리오·SLO·예산은 계약 하나에 한 번만 적는다

- Status: Accepted
- Date: 2026-12-11

## Context

사장 요청(2026-12-11, W139): 대기업 수준의 공격적인 부하 시험. 1회차는 오늘의 읽기 길, 2회차는 필터·검색·데이터 API·로그인이 생긴 뒤다. 2회차가 1회차를 그대로 다시 쓰도록 만든다.

걸리는 사실(2026-12-11 실측·조사):

- 사용자가 읽는 길은 모두 Cloudflare Worker 다(`lib/api/*`). 다만 tiles·catalog·buildings·unit-prices·web-preview 다섯 이름은 서울 CloudFront 앞문 뒤에 있다(ADR-0461, `cdn-front-door.contract.json`). 응답에 `X-Cache`·`X-Amz-Cf-Pop: ICN…` 이 붙고, Cloudflare 의 `cf-ray` 는 앞문이 원점으로 간 colo 를 보인다(ICN). 앞문 계정의 예산은 CloudFront 상시 무료 한도(한 달 요청 1,000만·1 TB)이고 첫 1센트에 메일이 간다.
- 미리보기의 런타임 매니페스트(`/catalog/v1/vector-tiles/runtime-manifest`)가 지금 유일하게 공개된 타일 목록이다. 필지 타일 하나(z15, 도심)는 gzip 42 KB 에 PNU 1,436 개를 담고, 차가운 첫 요청은 1.2 초(Worker 1.18 초), 데운 뒤에는 수십 ms 다.
- 계정의 Worker 요청은 12월 1~11일 약 25만 건이다(GraphQL Analytics). Workers Paid 포함분은 한 달 1,000만, R2 Class B 무료분은 1,000만이다.
- AWS 의 작업은 NAT 인스턴스 하나(fck-nat, c6gn.medium, 기준 1.6 Gbps)로 나간다(`network.egress`). 이 NAT 는 운영 적재의 유일한 출구이고, 2026-12-05 에 기준 대역에 붙어 적재가 실패한 적이 있다(`alarms.nat_saturated`).
- 운영 점검 길(ADR-0648)이 이미 있다: perfectory-ops 의 workflow_dispatch(main) → OIDC 역할 → Step Functions 실행기 → ECS 일회성 작업 → 로그 → collect.
- 노트북에서는 부하를 내지 않는다(사장). 1회차 전체 비용 상한은 10 USD 다.
- 공짱에 k6 시나리오 묶음이 이미 있다(`products/gongzzang/tests/load`, `docs/testing/load.md`). 대상은 공짱 Rust API(`api-read-mix`·`map-marker-mix`·`capacity-stress`)다. 대상 호스트와 잰 용량은 비공개 운영자 입력이고, 커밋된 목록은 `.invalid` 대상과 상한 1 로 묶여 있다(`public-fixture-safety.py`). 그 문서는 "운영 사용자 트래픽 경로에 stress·spike·soak 를 돌리지 않는다" 고 한다. 오늘의 엣지 읽기 길은 그 묶음의 대상이 아니다. 출시 전이라 사용자는 미리보기를 보는 팀뿐이다.

검토한 도구:

| 후보 | 판단 |
|---|---|
| k6(OSS, Grafana) | 채택. 시나리오·실행기(executor)·임계(threshold)를 스크립트 옵션으로 선언하고, 여러 기계로 나눌 때는 실행 구간(execution segment)으로 같은 시험을 겹치지 않게 나눈다(공식 문서 Running distributed tests). 정적 바이너리 하나라 우리 이미지에 그대로 넣는다. |
| k6-operator | 구간 나누기를 Kubernetes 위에서 대신 해 줄 뿐이다. 우리에게 Kubernetes 가 없다. |
| Grafana Cloud k6 | 돈이 들고(분 단위 과금), 결과가 우리 밖에 남는다. 서울 부하 지역 선택도 유료 범위다. |
| Locust | 파이썬 이벤트 루프라 같은 vCPU 에서 k6 보다 낮은 초당 요청을 낸다. 분산은 마스터·워커 프로세스를 직접 묶어야 한다. |
| Gatling·Artillery | JVM·Node 런타임과 별도 DSL 이 더 들어온다. 이미 쓰는 것이 없다. |

## Decision

1. **도구는 k6 다.** 버전은 버전 계약의 이미지 하나로 고정한다(`tools/technology-versions.contract.json` `container_images` 의 `grafana/k6:<버전>`). 코드 위치 이미지(`Dockerfile.aws`)가 그 이미지에서 바이너리를 복사한다. 그래서 시험은 언제나 공개 저장소에 병합된 코드로 돈다.
2. **선언은 한 번, 계약 하나다.** `platforms/foundation-platform/config/load-test.contract.json` 이 다음을 가진다.
   - 시나리오: k6 실행기와 그 모양, 흐름, 인스턴스 수, 요청 예산
   - 흐름: 여정·차가운 길의 단계와 요청 상한
   - SLO: 종류(tile·panel·page)마다 p95·p99·기대 상태, 오류율, 스스로 멈추는 오류율
   - 보고할 값의 목록, 비용 모형과 상한

   스크립트(`orchestration/load/read-paths.js`)는 옵션·임계·흐름을 이 계약에서 만든다. 호스트는 그것을 가진 계약(`r2-connections`·`cdn-front-door`)에서 읽는다. 스크립트에는 숫자도 호스트도 없다. 2회차와 CI 는 같은 숫자를 읽는다. 가드는 `orchestration/tests/test_load_test.py` 다.
3. **실행은 점검 길이다.** 새 역할·새 워크플로를 만들지 않는다.
   1. 작업자가 perfectory-ops 의 `prod-check` 를 `check=load-test`, `args={"scenario": "<이름>"}` 로 부른다.
   2. 실행기가 그 점검을 시나리오의 인스턴스 수만큼 Map 으로 띄운다.
   3. 각 인스턴스는 `instance`·`instances` 와 `start_at`(실행 시작 + `checks.load.start_delay_seconds`)을 받는다. Spot 작업이 몇 분씩 다르게 떠도 함께 시작한다.
   4. 러너(`prod_check.py` `load-test`)가 이를 계약의 꼴로 다시 검사한다. 그 뒤 k6 를 자기 실행 구간(`i/n:(i+1)/n`)으로 돌리고, 요약의 지표마다 한 줄과 판정 한 줄(k6 종료 코드, SLO 유지 여부, 가장 바빴던 CPU, k6 의 마지막 로그)을 낸다.
   5. collect 가 Map 이 띄운 모든 작업의 로그를 모은다.
4. **부하 작업은 자기 작업이다.** 작업 정의 `checks.load.family` 다.
   - 점검 작업과 같은 이미지·진입점을 쓴다. 작업 역할은 없다. k6 는 AWS 도 비밀도 읽지 않는다.
   - 보안 그룹은 자기 것이다. HTTPS 로 나가기만 하고 들어오는 것은 없다.
   - 공용 서브넷에서 자기 공인 주소로 나간다(`network.egress.exceptions` 의 유일한 예외).
   - 운영 적재의 NAT 는 시험의 응답을 나르지 않는다. 부하도 한 주소가 아니라 인스턴스 수만큼의 주소에서 온다.
   - 용량은 계약의 Spot 전략이다.
5. **표본은 실행할 때 뽑는다.** 각 인스턴스의 setup 이 표본을 만든다.
   - 런타임 매니페스트에서 릴리스 id 를 읽는다.
   - 나라 경계 상자 안의 무작위 z14 필지 타일을 읽고, 필지가 있는 타일을 씨앗으로 둔다.
   - 흐름은 자기가 읽은 필지 타일의 PNU 를 누른다.

   저장소에는 PNU 도 지명도 적지 않는다(공개 저장소).
6. **비용은 계획 단계에서 막고, 실행 중에도 막는다.**
   - 시나리오마다 계획한 요청(여정 수 × 흐름 상한 + setup)이 `budget_requests` 안이다.
   - 그 합이 `cost.request_budget` 안이다.
   - 무료 한도가 하나도 남지 않았다고 가정한 최악 비용(`worst_case_usd_per_million_requests`)과 작업 비용의 합이 `cost.cap_usd` 안이다(시험이 검사한다).
   - 도는 인스턴스는 자기 몫의 예산을 다 쓰면 스스로 멈춘다(`exec.test.abort`, 종료 코드 108).
   - 오류율이 `slo.abort_error_rate` 를 `slo.abort_after` 동안 넘으면 멈춘다(임계 `abortOnFail`, 종료 코드 99). 이것이 램프의 한계점이다.
7. **잰 것은 사용자가 서는 곳의 값이다.** 서울에서 앞문을 거쳐 잰다. 지연은 종류별 p50·p95·p99 로 낸다. 응답 수는 종류마다 앞문 `X-Cache`, Cloudflare `cf-cache-status`, `cf-ray` 의 colo, 앞문 `X-Amz-Cf-Pop`, 상태별로 낸다. Worker CPU·오류와 R2 연산 수는 Cloudflare GraphQL Analytics 에서 시험 시간 창으로 읽는다. 백분위는 인스턴스마다다. 구간이 부하를 고르게 나누므로 각 인스턴스가 전체의 표본이다. 보고서는 인스턴스 중 가장 나쁜 값을 쓴다.
8. **공짱 API 묶음과의 관계.** 플랫폼 엣지의 읽기 길은 이 계약이 맡는다. 공짱 API 묶음은 자기 대상(공짱 Rust API)을 맡는다. 같은 도구(k6)와 같은 SLO 꼴(p95 300 ms·p99 1 s·오류 1%)을 쓴다. 엣지 읽기 길의 spike·soak 는 사장의 2026-12-11 요청이고, 출시 전이라 사용자 트래픽에 닿지 않는다. 출시 뒤에는 같은 시나리오를 운영 경로에 돌리기 전에 그때의 사용자 트래픽을 보고 다시 정한다. `docs/testing/load.md` 의 안전 규칙에 이 예외를 적는다.
9. **2회차는 덧붙인다.** 새 흐름·종류·SLO 를 같은 계약에 더하고, 같은 스크립트·러너·실행기로 돈다. 공짱 API(검색·필터·로그인한 읽기)가 그때 AWS 에 서 있으면, 그 흐름도 이 계약과 이 실행 길로 옮긴다. 그러면 공짱 묶음의 SLO 목록은 이 계약을 가리킨다. 이 ADR 을 대체하지 않고 덧붙이는 결정으로 다룬다.

## Consequences

- **처음 묶음**(W139):
  - 계약·스크립트·러너·실행기 분기·부하 작업 정의·보안 그룹·버전 고정·시험
  - perfectory-ops 의 collect 가 Map 의 여러 작업을 모으게 하는 변경
- **비용.** 1회차 계획은 시나리오 여섯 개, 요청 약 184만 건이다.
  - 무료 한도가 없다고 쳐도 최악 9.4 USD 에 작업 약 0.25 USD 로 상한 10 USD 아래다.
  - 이번 달 남은 무료 한도(Workers 1,000만, R2 Class B 1,000만, CloudFront 1,000만·1 TB) 안이면 예상 비용은 작업뿐이다.
  - 실제 청구는 보고서가 다시 적는다.
- **한계.**
  - 시험은 앞문 하나의 서울 POP 에서 들어오므로, 여러 통신사·지역 사용자의 분포는 아니다. colo 경로는 앞문이 원점으로 간 길이다.
  - Worker 캐시 API 의 적중은 `cf-cache-status` 에 나타나지 않으므로, Worker 적중은 Analytics 의 R2 읽기 수로 본다.
  - Spot 회수로 인스턴스 하나가 빠지면 그 구간의 부하가 빠진다. 판정 줄에 그 인스턴스가 없다.
  - 앞문 계정의 사용량은 이 길로 읽지 못한다. 앞문 비용은 요청 수와 바이트로 추정한다.
- 묻지 않고 바꾸지 않는 것: zone·WAF·봇 설정. 시험이 막히면 발견으로 적고 사장에게 묻는다.

## 개정 (2026-12-11, W139 PR A)

1회차 첫 실행(cold)에서 드러난 것을 고친다. 결정은 그대로이고 실행 방식만 바뀐다.
- 부하 인스턴스는 Spot 대신 온디맨드로 돈다(`ecs.long_run_capacity_provider_strategy`, 이어 돌 수 없는 실행이라는 레인과 같은 규칙). 계기는 cold 의 인스턴스 1 이 시작 약 7분 뒤 Spot 회수로 멈춘 일이다.
- 인라인 Map 에는 실패 허용(ToleratedFailurePercentage)이 없다. 그래서 인스턴스마다 Catch 를 달아, 한 인스턴스의 실패를 그 인스턴스의 결과로 남기고 나머지는 끝까지 돈다.
- 실행기는 ECS 의 SIGTERM 을 k6 에 넘긴다. k6 는 우아하게 멈추고 요약을 쓴다(exit 105 도 결과로 남김). 실행 중에는 모든 표본을 태스크 디스크에 csv.gz 로 흘려 쓴다.
- 사장 표(동시 사용자 × 행동 × 초)를 위해, 흐름의 걸음마다 k6 group 을 두고 표본마다 단계(stage) 태그를 붙인다(계약 `report.steps_reason`).
- journey 의 둘러보기 4번 중 1번은 줌아웃 4번과 자유 탐색을 더한다(계약 `flows.journey.mix`). cold 의 둘러보기 100번 중 1번은 같은 화면 10번과 매번 옮긴 화면 10번을 잰다(`flows.cold.cache_pair`). 시나리오별 예산과 전체 예산은 그대로이고, 비율만 그만큼 낮췄다.

## 개정 (2026-12-11, W139 PR B)

결과가 로그 줄 밖에도 남고, 사람이 보는 브라우저의 값이 같은 표에 들어온다. 결정 3·4를 넓히고 나머지는 그대로 둔다.
- **결과 버킷.** 계약은 `checks.load.results`다. 비공개 S3 버킷 하나를 두고 14일 뒤 수명 규칙으로 지운다. 각 인스턴스는 `runs/<실행 이름>/<인스턴스>/` 아래에 k6 요약, 모든 표본(csv.gz), k6 웹 대시보드 내보내기(HTML)를 올린다. 브라우저 인스턴스는 브라우저의 행·영상·trace도 올린다. 실행 이름은 실행기가 넘긴다(`$states.context.Execution.Name`).
- **부하 작업의 역할.** 결정 4의 "작업 역할 없음"이 바뀐다. 역할은 그 접두 아래에 객체를 넣기만 하고, 아무것도 읽지 않는다.
- **수집.** perfectory-ops 의 check 역할은 그 버킷을 나열하고 그 접두 아래만 읽는다. 이 권한은 고정층(`infra/aws-ci-root` check_guard)이 쥔다. collect 는 한 실행의 파일을 아티팩트로 받는다. 표본과 trace 는 크기 때문에 버킷에만 남는다(비공개 저장소의 아티팩트 한도 500 MB).
- **브라우저.** 계약은 `checks.load.browser`와 load-test 계약의 `browser`다. 부하 작업의 둘째 컨테이너로 Microsoft 공식 Playwright 이미지를 쓴다. 이미지는 digest 로 고정하고 우리 저장소로 미러한다. ramp·spike 의 인스턴스 0 에서만, 미리보기 지도 화면에서 journey 의 걸음을 마우스로 되풀이한다.
  - 걸음 시간은 우리 호스트로 가는 요청이 settle_ms 동안 없을 때까지의 시간이다.
  - 영상(recordVideo)과 trace 를 남긴다.
  - 그 행은 k6 의 걸음 행과 같은 이름·단계로 사장 표에 들어간다.
  - 필수 컨테이너가 아니다. k6 가 끝나면 실행기가 멈추라고 알린다.

### 덧붙임 (2026-12-12, W139): Fargate 의 브라우저는 우리 지도 층을 재지 못한다

- 지도의 벡터 층(Naver GL 백엔드)은 하드웨어 WebGL 에서만 뜬다. 웹앱의 Naver SDK 프로브도 같은 조건을 요구한다.
- Fargate 태스크에는 GPU 가 없다. 그래서 브라우저는 SwiftShader(소프트웨어)로 그린다.
  - 바탕 지도는 그려진다.
  - 우리 층은 타일을 한 번도 묻지 않는다.
- 2026-12-11 ramp 의 브라우저는 그 상태로 16번 둘러봤다. 모든 걸음이 요청 0개였는데 '성공'으로 남았다.
- 이제 브라우저는 소프트웨어 렌더러에서 시작하자마자 멈추고, 그 까닭을 done.json 의 오류로 남긴다. 열기에서 우리 요청이 하나도 없으면 그 걸음은 실패다.
- 같은 날 spike 의 브라우저 행은 노트북(하드웨어 GPU)에서 같은 시각에 같은 걸음으로 잰 값이다.
- GPU 가 있는 실행 장소(EC2 GPU 용량 공급자 등)를 둘지, 곁 컨테이너를 뺄지는 따로 정한다.

### 덧붙임 (2026-12-12, W139b): 곁 브라우저를 뺀다

- 소프트웨어 WebGL 을 먼저 시험했다. Chromium 문서대로 `--use-angle=swiftshader --enable-unsafe-swiftshader` 로 노트북에서 지도 화면을 열었다.
  - WebGL 은 켜졌다(렌더러 `SwiftShader Device (Subzero)`).
  - 하지만 화면은 `mapbox-gl bridge unavailable; vector layers disabled` 를 남겼고, 우리 요청은 0개였다.
  - 같은 화면을 하드웨어 GPU(RTX 2070)로 열면 우리 요청이 71개였다.
- 그래서 소프트웨어 렌더링으로는 우리 지도 층을 잴 수 없다. GPU 용량은 두지 않는다(코디네이터 2026-12-12).
- 부하 작업은 다시 컨테이너 하나다. 다음을 지웠다.
  - `checks.load.browser`, `checks.load.shared_volume`
  - load-test 계약의 `browser`
  - Playwright 이미지 고정과 미러
  - `orchestration/load/browser.cjs`
- 브라우저 값은 GPU 가 있는 곳(노트북)에서 따로 잰다. 그 값은 부하 시험 표의 행이 아니다.
- k6 의 `edge_worker_ms` 는 이제 Cloudflare 가 실제로 보내는 `cfEdge` 를 읽는다. 앞문 miss 일 때만 읽는다(hit 는 저장된 miss 의 머리를 되풀이한다). 전에는 Cloudflare 가 보내지 않는 `cfWorker` 를 찾아 늘 0 이었다.

### 덧붙임 (2026-12-12, W139b): 방문자마다 한도, 부하 시험은 토큰으로 빠진다

- 1차 부하 시험이 찾은 일 3번이다. 타일 Worker 와 by-PNU Worker 는 방문자 주소마다 한 기간(10초)에 받을 요청 수를 센다. Cloudflare Workers Rate Limiting 바인딩을 쓴다(Workers Paid). 계약은 r2-connections 의 `visitor_rate_limit`다.
  - 앞문 hit 는 Worker 에 닿지 않는다. 그래서 세는 것은 Worker 와 R2 에 비용이 드는 요청뿐이다.
  - 넘으면 429 를 낸다. `Cache-Control: no-store`라 앞문도 브라우저도 담지 않고, `Retry-After`는 한 기간이다.
- **한도는 이 ADR 의 방문자 모형에서 나온다**(코디네이터 2026-12-12). 계약에 숫자를 적지 않는다. `services/edge-visitor/limits.mjs`가 load-test 계약 `flows.journey`에서 셈하고, 각 Worker 의 Wrangler 렌더러가 그 값을 바인딩에 적는다.
  - 타일: 가장 무거운 둘러보기 한 번의 타일 수다. 단위마다 열기·옮기기·확대·축소들·자유 탐색의 격자 수를 더한다. 쓴 날 315.
  - by-PNU: 필지 한 번 누르기의 요청 수(필지·패널 레인·건물, 12)에 가장 짧은 생각 시간이 한 기간에 들어가는 횟수(20)를 곱한다. 쓴 날 240.
  - 통신사 CGNAT 로 여러 가입자가 한 주소를 쓰므로, 평균 방문자가 아니라 빠른 방문자 하나를 넉넉히 받는다.
- **방문자 주소.** 서울 앞문(root ADR-0461) 뒤에서는 Cloudflare 가 CloudFront 의 주소를 본다.
  - 앞문은 원본 요청 정책 `perfectory-visitor-address`로 `CloudFront-Viewer-Address`를 넘긴다. 캐시 키에는 넣지 않는다.
  - Worker 는 요청이 Amazon 망(AS16509, Cloudflare 가 붙이는 `request.cf.asn`)에서 왔을 때만 그 머리를 믿는다. 주소 모양이 아니면 버린다. 나머지는 `CF-Connecting-IP`로 센다. IPv6 는 /64 로 센다(RFC 6177).
  - 이 방식은 CloudFront 만이 아니라 AWS 안의 아무 송신자나 믿는다(코디네이터 2026-12-12). AWS 안의 송신자는 어차피 주소를 바꿔 가며 막기를 피할 수 있다. 이 한도는 비용·남용을 줄이는 장치이지 접근 통제가 아니라서 약해지는 것이 거의 없다.
  - 더 엄격한 길은 CloudFront 가 원본 머리로 공유 비밀을 보내고 Worker 가 확인하는 것이다. 지금은 두 적용이 같은 값을 알 길이 없다. CI 역할은 비밀을 되읽지 못하고(NoWorkloadData), edge 적용 토큰은 Cloudflare Secrets Store 에 쓰지 못한다. 사장이 다른 일로 그 토큰을 바꿀 때 이 길로 옮긴다(정리 원장).
- **부하 시험 토큰.** 부하 시험은 적은 작업 주소에서 나오는 많은 방문자다.
  - Workers 배포가 k6 가 부르는 Worker(타일·필지·건물)마다 토큰을 만든다(`collect.minted_source_secrets`, 각 블록의 `load_token_binding`). 칸은 셋이다. unit-price 는 어느 흐름도 부르지 않아 칸이 없다(코디네이터 2026-12-12). 그 값은 `checks.load.load_tokens`의 칸에 넣고, 부하 작업 역할만 읽는다.
  - 실행기는 시작할 때 그 칸들을 읽어 k6 환경으로 넘긴다. k6 는 그 Worker 의 호스트로 가는 요청에 `Foundation-Load-Token`을 붙이고, Worker 는 그 요청을 세지 않는다.
  - 판정 행의 `load_tokens`는 토큰을 받은 Worker 들이다. 아직 칸이 비면 그 Worker 는 시험을 센다.
- 비용은 Secrets Manager 칸 셋, 월 1.20 USD 다. Rate Limiting 바인딩은 Workers Paid 에 들어 있고, CloudFront 원본 요청 정책은 무료다. CloudFront WAF 는 쓰지 않는다.
