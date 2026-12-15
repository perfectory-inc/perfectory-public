# ADR 0154: 건물 게이트웨이는 버킷 옆에서 돌고, 묶음은 isolate 메모리에만, 답은 PNU 마다 엣지에 둔다

- Status: Accepted
- Date: 2026-10-06
- Amends: [ADR-0151](./0151-building-packs-serve-each-document-whole.md) 결정 2(PNU 마다의 엣지 응답 캐시는 묶음 경로에서
  쓰지 않는다)·결정 3(묶음 사본은 isolate 메모리와 엣지 캐시, 범위 읽기는 `onlyIf.etagMatches`)

## Context

2026-10-05 의 1,000-PNU 표본(ai-server, 동시 8, gzip)에서 묶음 경로는 객체 경로보다 차가운 p50 +441ms·p95 +561ms,
따뜻한 p50 +169ms 였고 503 이 한 건 있었다(계약 한도: p50·p95 +50ms, p99 +150ms). Workers 분석의 wall p50 은 운영 162ms,
미리보기 606ms, 미리보기 CPU p99 11ms(한도 5ms). 2026-10-06 같은 방식으로 원인을 쟀다(표본마다 처음 읽는 1,000 PNU,
운영 코드 사본 Worker 와 미리보기를 같은 배치로, 차가운 읽기 뒤 따뜻한 읽기, `Server-Timing`, Workers 분석).

1. **따뜻한 읽기**: 객체 경로는 PNU 마다 엣지 사본을 두고, 묶음 경로는 묶음 사본에서 다시 범위 읽기를 했다(R2 왕복 하나).
2. **R2 왕복 비용은 Worker 가 어디서 도느냐가 정한다.** 이 존의 한국 트래픽은 LAX 로 들어오고 버킷은 APAC 이다. 한 번
   읽힌 객체의 R2 읽기: LAX 실행 ~190ms, Tokyo(`aws:ap-northeast-1`) ~40ms, Seoul(`aws:ap-northeast-2`) ~70ms,
   Singapore(`aws:ap-southeast-1`) ~120ms. 배치는 Smart Placement 도 쟀다: 미리보기는 NRT 로, 운영 사본은 LAX 에 남겨
   두 경로가 다른 곳에서 돌았다(같은 배치 비교가 안 된다).
3. **R2 의 계층 읽기 캐시**([How R2 works](https://developers.cloudflare.com/r2/how-r2-works/)): 한 번도 안 읽힌 객체의 첫
   읽기는 느리다(LAX 실행 420–540ms, Tokyo 100–300ms). 관문 표본의 객체는 관문 (나)가 전날 이미 읽어 R2 에서 따뜻했고
   묶음은 처음 읽혔다. 같은 PNU 라도 두 경로의 R2 온도가 달라, 차가운 비교의 차이 대부분이 경로가 아니라 온도였다.
   온도를 맞추면(같은 배치 Tokyo): 둘 다 R2 에서 따뜻 +22/+10/−144ms, 둘 다 처음 −10/+136/+317ms(p50/p95/p99).
4. **묶음 크기**(documents g1, 19,010 묶음, 4.95GB): p50 112KiB, p90 488KiB, p95 981KiB, 최대 14.2MiB. 계약의
   `whole_pack_max_bytes`(256KiB) 근거는 4항목 묶음의 측정(문서 읽기 62.3% 한 번)이었고, documents 묶음에서는 문서의
   **40.6%** 만 한 번에 읽힌다(512KiB 55.4%, 1MiB 67.5%). 큰 묶음은 머리 + 범위로 R2 를 두 번 다녀온다. 그러나 비용은
   전송량이 아니다: 같은 배치에서 큰 묶음의 처음 읽기가 작은 것보다 빠르기도 했고(Tokyo, 처음 읽기 512KiB 이하 274ms, 2–4MiB
   81ms), 차이는 R2 호출의 **수**와 첫 읽기의 온도다.
5. **CPU**(Workers 분석, 차가운 읽기 구간): 묶음을 엣지 캐시에 쓰기 p99 8.2ms → 안 쓰기 5.7ms. 머리만 쓰기 6.5ms(작은
   묶음까지 범위 읽기가 됐다). 큰 묶음 범위 읽기의 `onlyIf.etagMatches` 8.4ms → 없이 6.7ms(각 약 590건). 첫 GET 을 흘려
   읽고 끊는 대신 범위로 한 번에 읽어도 같았다(8.6ms). 한 번에 읽는 작은 묶음만 읽으면 p99 5.1ms(1,093건). 따뜻한 읽기를
   엣지 사본의 스트림으로 흘려보내면 오히려 늘었다(p50 0.93 → 1.21ms).
6. **503**: 시도 하나가 기한(`r2_deadline_ms` 6s)을 다 쓸 수 있었다. 그 한 건은 클라이언트에서 6.44s(기한 + 클라이언트 경로),
   1MiB 묶음이었다. 재시도가 시작될 틈이 없었다.

## Decision

1. **PNU 마다의 엣지 답 사본을 둔다.** 한 번 답한 문서의 gzip 덩어리를 묶음 계획의 지문(`plan.fingerprint`, 세대·패치
   포함) 아래 합성 주소에 `immutable` 로 둔다. 다시 읽으면 캐시 조회 하나로 답한다(객체 경로의 PNU 캐시와 같은 일). 툼스톤과
   부재는 두지 않는다. 새 세대나 패치는 지문이 달라 옛 사본을 쓰지 않는다.
2. **묶음은 isolate 메모리(LRU)에만 둔다. 엣지 캐시에는 쓰지도 찾지도 않는다.** 버킷 옆에서는 한 번 읽힌 묶음의 R2 읽기가
   엣지 조회만큼 싸고, 사본 쓰기가 나머지 읽기보다 CPU 를 더 썼다. 사람이 다시 읽는 것은 자기 PNU 이고 그것은 결정 1 이다.
3. **범위 읽기는 조건을 보내지 않고, 답의 `etag` 를 머리의 것과 비교한다.** 키가 create-only 라 조건은 아무것도 가르지
   않으면서 CPU 를 썼다. 다른 태그의 바이트는 여전히 합치지 않는다(받은 뒤 거부).
4. **R2 시도마다 상한을 둔다**: 계약 `read_path.r2_attempt_timeout_ms`(2,000ms, 측정한 시도의 최대 1.4s 위). 넘긴 시도는
   버리고 기한 안에서 다시 묻는다.
5. **두 Worker 를 버킷 옆에 둔다**: 계약 `building_by_pnu_gateway.placement`(`{"region": "aws:ap-northeast-1"}`)를
   `wrangler.jsonc` 의 운영과 미리보기 둘 다에 투영한다. 관문은 같은 배치에서 두 경로를 비교한다. 배치는 올린 버전에
   붙는다(2026-10-06, 버리는 Worker 를 배치 없는 버전과 이 배치의 버전으로 50/50 나누자 답이 둘로 갈렸다). 그래서 운영의
   배치 변경은 카나리아의 코드 단계가 다른 변경처럼 올리고 내린다. Smart Placement 는 쓰지 않는다: 두 경로를 다른 곳에
   두었고 엣지 답 사본을 두 곳으로 나눴다.

## Consequences

- 같은 배치(Tokyo)·같은 R2 온도에서 묶음 경로는 계약 한도 안이다: 최종 코드, 처음 읽는 1,000 PNU, 차가운
  633/842/1347ms 대 운영 사본 600/958/1463ms(+33/−116/−116), 따뜻한 552/709/1165 대 554/750/1308. 503 은 측정한 모든
  실행(약 2만 읽기)에서 0 이다.
- **운영 객체 경로도 배치의 값을 치른다**: 엣지 사본 적중이 LAX → Tokyo 를 다녀와 따뜻한 p50 이 444 → 553ms 가 된다(차가운
  것은 623 → 595ms). Workers Cache(Worker 앞의 캐시, 사용자 쪽 하위 계층이 Worker 와 배치보다 먼저 답한다,
  [Workers Cache](https://developers.cloudflare.com/workers/cache/))가 그 값을 없앨 후보지만 키에 버전이 들고 만료가
  `Cache-Control` 이라, manifest 지문으로 즉시 바뀌는 지금의 엣지 사본과 의미가 달라 별도 결정이다.
- **CPU p99 5ms 는 아직이다.** 최종 코드의 차가운 읽기 p99 6.4ms(운영 사본 3.2ms), 따뜻한 3.3–3.8ms(운영 1.4–2.5ms). 큰
  묶음(R2 두 번)이 p99 를 만든다. 한 번에 읽는 묶음만이면 5.1ms 였다. 다음 단계는 묶음 크기 상한(큰 법정동을 PNU 앞자리로
  나눠 모든 묶음을 한 번에 읽기)이고, 그것은 발행기·manifest·Worker 의 형식 변경과 전체 재굽기(약 3만 묶음, R2 Class A)라
  소유자 승인 뒤 별도 ADR 이다. 관문의 한도는 바꾸지 않는다.
- **관문 (나)의 차가운 비교는 R2 온도가 같아야 공정하다.** 같은 표본을 여러 번 재면 객체 쪽만 R2 에서 따뜻해진다. 실서비스
  에서는 반대로 묶음이 따뜻하다(법정동 하나를 누가 읽으면 그 묶음 전체가 따뜻해진다, 객체는 PNU 마다). 관문 탐침이 두 쪽을
  먼저 같은 온도로 만드는 단계는 후속 작업이다.
- 미리보기와 운영 코드 사본의 실측 배포는 이 결정의 측정을 위해서만 했다(운영 Worker·manifest·R2 쓰기 없음). 버린 Worker 는
  지웠다.

### 덧붙임 (2026-12-12, W139c): 묶음 머리와 타일 아카이브의 머리·디렉터리는 colo 의 엣지 캐시에도 둔다

결정 2(묶음은 isolate 메모리에만)를 고친다. 이유는 isolate 가 하나가 아니라는 것이다.

- **잰 것(2026-12-11~12).**
  - cold 부하 시험(서울 앞문, root ADR-0649)에서 필지 패널 p95 는 1.02 초였다. 거의 모두 Worker 가 R2 에서 머리를 처음 읽는 시간이다(`edge_worker_ms` p95 1.0 초).
  - 앞문 뒤 타일 miss 의 Server-Timing(노트북, ICN): `cdn-upstream-connect` 10 ms, `cdn-upstream-fbl` 606 ms 가운데 `cfWorker` 588 ms, `cfEdge` 3 ms.
    - 새 타일 14개에서 Worker 시간이 175–550 ms 로 두 무리로 갈렸다.
    - 느린 무리는 새 isolate 가 헤더·디렉터리를 R2 에서 다시 읽은 뒤 타일을 읽은 것이다.
  - 앞문↔Cloudflare 구간은 원인이 아니다. 원점 요청은 ICN colo 에 떨어지고, 연결은 10 ms 다.
- **왜 결정 2 의 근거가 지금은 맞지 않나.**
  - 결정 2 는 "버킷 옆에서는 한 번 읽힌 묶음의 R2 읽기가 엣지 조회만큼 싸다(35–45 ms)" 였다.
  - 그러나 isolate 메모리는 그 isolate 하나의 것이다. 손님이 적으면 요청마다 다른 isolate·기계에 떨어진다. 그래서 다른 isolate 가 이미 읽은 머리를 R2 에서 다시 읽고, 처음 읽는 R2 읽기는 100 ms–1 초가 든다(이 ADR 의 Context 3).
  - Cache API(`caches.default`)는 colo 의 모든 isolate 가 함께 쓴다(Cloudflare [Cache API](https://developers.cloudflare.com/workers/runtime-apis/cache/), [How the Cache works](https://developers.cloudflare.com/workers/reference/how-the-cache-works/)).
- **결정.**
  1. by-PNU Worker 는 묶음 머리를 isolate 메모리 → colo 의 엣지 캐시 → R2 순서로 읽는다.
     - 엣지 사본은 R2 가 준 머리 바이트 그대로이고, 묶음 키(섹션 세대·패치가 들어 있다) 아래 합성 주소(`<worker>.invalid/pack-head/<키>`)에 둔다. 키는 create-only 라 사본은 낡지 않는다.
     - 해석은 읽는 버전이 한다. 엔터티 태그를 곁에 두어, 범위 읽기는 지금처럼 그 태그와 비교한다.
     - 없는 묶음은 두지 않는다. 사본 쓰기는 `waitUntil` 로, 답의 임계 경로 밖이다.
     - 컷오버 미리보기(`previewPlan`)는 엣지 머리를 읽지도 쓰지도 않는다(`PackPlan.edgeHeads`). 그 세대는 아직 발행 전이고, 관문은 R2 첫 읽기를 잰다(`cold_reads_not_from_r2_max_share`).
  2. 타일 Worker 는 PMTiles 아카이브의 헤더와 디렉터리 범위(타일 데이터 오프셋 앞의 범위)를 같은 방식으로 colo 의 엣지 캐시에 둔다(`<worker>.invalid/archive/<키>?offset&length`).
     - 타일 바이트는 지금처럼 답 사본으로만 둔다.
     - 범위는 헤더·디렉터리로 해석된 뒤에만 나눈다. 그래서 깨진 아카이브의 바이트는 퍼지지 않는다.
- **CPU.** 2026-10-06 에 잰 '머리만 쓰기'의 차가운 CPU p99 는 6.5 ms 다(쓰지 않으면 5.7 ms). 이것은 `cpu_limit`(50 ms) 안이다. 쓰기는 R2 에서 읽은 경우에만 한 번 일어난다.
- **가드.** `pack-read-path.test.ts` 와 `tile-gateway.test.ts` 가 확인한다.
  - 새 isolate 는 머리·디렉터리를 엣지에서 받고, R2 에는 문서·타일 바이트만 간다.
  - 미리보기는 엣지 머리를 남기지 않는다.
  - 깨진 아카이브는 엣지에 남지 않는다.
- **측정의 같은 부류.** 부하 시험의 `edge_worker_ms` 는 이제 `cfEdge` 와 `cfWorker` 를 더한 값이다.
  - 들어온 colo 에서 도는 Worker(타일)는 `cfWorker` 를 따로 보낸다.
  - 배치된 Worker(by-PNU, remote-NRT)는 `cfWorker` 없이 `cfEdge` 안에 들어 있다.
  - `cfEdge` 만 읽어서 타일 Worker 가 4 ms 로 보였고, 그 시간이 앞문 구간으로 잘못 돌려졌다.
- **남는 것.** 아무도 읽은 적 없는 묶음·타일 범위의 R2 첫 읽기는 그대로다. 앞문이 패치 단위 타일을 60 초만 드는 것(`s-maxage=60`, root ADR-0470)도 그대로다.
- **덧붙임의 덧붙임 (2026-12-15, W139c).** 배포 뒤 cold 시험(2026-12-15, 같은 시나리오)에서 타일 p95 는 0.46 초였다. 패널은 1.09–1.13 초로 그대로였다.
  - 타일의 남은 꼬리는 isolate 마다 60 초마다 R2 에서 다시 읽는 패치 manifest 였다. 그래서 그 manifest 의 확인된 상태도 colo 의 엣지 캐시에 둔다(`<worker>.invalid/patch-manifest/<키>`).
    - R2 가 답한 시각을 함께 저장한다. 그래서 어디서 읽든 상태는 `manifest_cache_seconds` 보다 낡지 않는다(root ADR-0470 의 60 초 그대로).
    - 상태는 그 상태가 정한 타일을 답한 뒤에만 나눈다. 없는 패치를 가리키는 manifest 는 나누지 않는다.
  - 패널: 같은 동의 두 번째 PNU 부터는 Worker 84–107 ms, 전체 0.16–0.25 초였다(노트북, 2026-12-15). 동의 첫 PNU 는 709 ms 였다. cold 시나리오는 아무도 읽지 않은 동만 묻기 때문에 머리의 R2 첫 읽기가 남는다. 발행 뒤 머리를 미리 데우는 일은 새 장치라 따로 정한다.
- **고친 뒤 (2026-12-15, W139d).** 위 패치 manifest 엣지 캐시는 지웠다. 패치 대상 타일은 이제 URL 이 패치 세대를 담고 모든 답이 불변이다(루트 [ADR-0650](./0650-a-patched-tile-is-addressed-by-its-patch-generation-and-every-tile-answer-is-immutable.md)).
- **덧붙임 (2026-12-15, W139d) — 발행 뒤 머리를 데운다.** 코디네이터 결정: cold 목표 0.3 초는 모든 동에 그대로 둔다. 그래서 발행이 바꾼 묶음의 머리를 첫 방문자보다 먼저 읽는다.
  - by-PNU 굽기 레인(`run-by-pnu-bake`)은 발행 바로 뒤, 같은 Dagster run 안에서 그 run 이 쓴 묶음마다 첫 키 하나를 공개 호스트로 한 번 읽는다(`section_packs::warm`). 배치된 Worker 가 방문자 요청과 같이 답하고, 머리를 그 colo 의 엣지 캐시에 남긴다.
    - 일정도 시간창도 없다. 발행이 일어날 때만 돈다.
    - 바뀐 것만 읽는다. 패치는 패치 묶음만, 새 세대는 모든 묶음(레인마다 약 1.9만)을 읽는다. 첫 키는 굽기 요약의 `packs[].first_key` 다.
    - 같은 동의 여러 section 묶음은 첫 키가 같으면 요청 하나로 함께 데워진다. 동시 64 요청이다.
  - 읽기가 실패해도 묶음은 이미 서빙 중이다. 그래서 run 을 실패시키지 않고, 레인의 `heads_warm` 확인이 WARN 으로 알린다(`findings.py`, 실패 수와 데운 수).
  - 비용: 새 세대 한 번에 Worker 요청 약 1.9만(약 0.006 달러)과 앞문 CloudFront 요청 같은 수(상시 무료 한도 안)다.
