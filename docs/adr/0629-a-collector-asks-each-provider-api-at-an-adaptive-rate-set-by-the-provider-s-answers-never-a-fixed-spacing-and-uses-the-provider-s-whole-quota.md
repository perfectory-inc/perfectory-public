# ADR 0629: 수집기는 원천 API 마다 원천의 답이 정하는 적응형 속도로 묻는다 — 고정 간격은 없고, 할당량은 원천의 것 전부다

- Status: Accepted (사장 2026-12-02 "0.5초는 너무 길어", "간격을 고정으로 하는게 아니라 알아서 하게", "같은열쇠를 쓰는
  다른이용자는 고려할 필요 없어"; 코디네이터 2026-12-02 W119: AWS 적응형 제한기를 그대로 들여오는 것과 법원경매 기본안 수락,
  "우리 몫(공매 1/5, RTMS 90 %)을 버리고 원천의 할당량 답이 경계")
- Date: 2026-12-02
- 고치는 곳: [ADR-0339](./0339-a-public-auction-item-is-detailed-once-for-all-its-rounds.md) §6 "API 하루 상한(1/5)은 그대로
  둔다" — 공매 API 의 하루 경계는 우리 몫이 아니라 원천의 할당량이다. 원천 계약의 고정 간격 항목 전부(`request_spacing_*`:
  공매 500 ms, RTMS 100 ms, code.go.kr 15 s, data.go.kr 파일 5 s, 주소 전자지도 3 s, rt.molit 1 s, ILIS 2 s, 산단
  분양공고 0)와 코드의 간격 하한(ILIS 둘의 2 초 상수), RTMS 의 90 %(`daily_call_limit_per_api` 900,000,
  [ADR-0348](./0348-real-transactions-come-from-the-rt-molit-bulk-export-and-recent-months-are-pulled-again.md) 의 2026-11-28 개정).
- 그대로: 차단 신호의 멈춤 규칙 — 법원경매의 차단 대기·세션 갱신([ADR-0289](./0289-court-auction-is-collected-as-a-browser-at-an-adaptive-pace-and-never-gives-up.md) §3),
  팩토리온은 차단이면 멈춘다([ADR-0603](./0603-industrial-land-sale-notices-are-collected-from-factory-on-ilis-kicox-and-lh-with-their-attachments-before-they-are-taken-down.md) §8),
  AWS 주소를 버리는 원천은 보고만 한다([ADR-0616](./0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md) §7). 하루 할당량 답이면 그 API 는 다음 KST 날까지 멈추고 run 은 실패하지
  않는다([ADR-0280](./0280-public-sale-court-auction-and-factory-registration-are-foundation-parcel-sources.md)). 각 계약의 run 당 상한(`per_run_limit`)과 시간 예산.

## Context

**사고 (2026-12-01, W101c 실측).** 온비드 공매의 AWS 따라잡기 run d9786c61 은 105 MB 에 6,212 초(1 시간 43 분)를 썼다.
호출 5,733 번이 모두 고정 500 ms(`data-go-kr-onbid.contract.json` `request_spacing_ms`)를 기다렸으니 그것만 2,867 초
이상, 46 % 다(나머지는 미디어 렌디션 사다리와 응답 시간; run 이 단계 시간을 남기지 않아 나눈 값이다). 정해진 매일 run 은
3 시간 13 분 ~ 3 시간 28 분이었다(7256ddc6: 11,526 초, 863.5 MB 대부분 미디어 사다리). 500 ms 는 2026-10-19 의 추측으로
잰 적이 없다. 같은 간격 때문에 2026-10-26 에 밀린 입찰결과 ~7,600 번 × 0.5 초가 작업 시간제한을 넘겼다.

**우리 몫.** 2026-10-19 게이트웨이는 목록·결과 API 넷에 `X-RateLimit-Limit 100000` 을 답했고, 같은 열쇠의 다른 사용자가
있다 하여 계약은 1/5 인 20,000 만 썼다(ADR-0339 §6). RTMS 는 승인된 하루 1,000,000 의 90 % 만 썼다. 그런데 2026-12-01 의
`item_detail` 은 우리 몫이 아니라 **원천의 할당량 답**(quota_refused)으로 ~5,826 번(두 run, 같은 열쇠)에 멈췄다 — 그 API 의
실제 한도는 기록한 적 없는 응답 머리글에만 있다.

**고정 값들 (origin/main 4fd5b2707 조사).**

| 원천 | 오늘의 고정 값 | 원천이 공시한 한도 | 종류 |
|---|---|---|---|
| data.go.kr 공매 | 500 ms, API 마다 하루 20,000(1/5) | 개발 1,000/일, 운영은 신청으로 증가([15157207](https://www.data.go.kr/data/15157207/openapi.do)); 잰 `X-RateLimit-Limit` 100,000; 초당: 공시 없음, 오류 23 이 있다 | API |
| data.go.kr RTMS | 100 ms, 하루 900,000(90 %) | 승인 1,000,000/일(사장 11-28); 초당 없음 | API |
| data.go.kr 파일 | 5 s | 없음 | 포털 파일 |
| code.go.kr 법정동 | 15 s | 없음 | 웹사이트 |
| 주소 전자지도 | 3 s | 없음 | API(승인키) |
| rt.molit 실거래 | 1 s + 동시성, 두 배 backoff, 하루 100 중 90 | 내보내기 100/KST 날(원천의 개수 확인 답) | 웹사이트 |
| ILIS 고시·주소 | 2 s(계약 2,000 ms, 코드 하한 2 s) | 없음 | 웹사이트 |
| 산단 분양공고(팩토리온·ILIS·KICOX·LH) | 0(한 번에 하나, 사장 11-23) | 없음; 팩토리온 robots Disallow /bbs/ | 웹사이트 |
| 법원경매(+ca.kapanet) | 제 AIMD 동시 폭(시작 2/4/2, 최대 3/10/6), 차단 대기 5/15/60/300 s | 없음 | 웹사이트 |
| 건축HUB·V-World 파일 | 동시 4(메모리 봉투), 본문 재시도 5 s × 회 | 없음 | 파일 |
| (죽은 것) `provider-rate-policy.v1.json`·`provider-rate-controller` | 손으로 고른 AIMD(start_rps 20 …), 살아 있는 호출자 없음 | — | — |

data.go.kr 게이트웨이의 오류표(같은 쪽): 22 하루 호출량 초과, 23 짧은 시간 많은 요청(초당 허용량 초과, "잠시 후 다시"),
05 게이트웨이 시간 초과("잠시 후 다시"), 29 차단된 IP.

**대기업의 방식.** 서버의 답으로 클라이언트가 속도나 동시성을 정한다.

- AWS SDK 적응형 재시도 모드: 토큰 버킷의 속도가 CUBIC 을 따라 스로틀 답에 0.7 배로 깎이고 시간의 세제곱으로 돌아온다.
  AWS 는 "한 자원, 스로틀이 잦은, 지연을 견디는 배치"에 권한다([재시도 동작](https://docs.aws.amazon.com/sdkref/latest/guide/feature-retry-behavior.html)).
  Rust 구현은 aws-smithy-runtime 의 `client_rate_limiter.rs`([smithy-rs](https://github.com/smithy-lang/smithy-rs/blob/main/rust-runtime/aws-smithy-runtime/src/client/retries/client_rate_limiter.rs)).
- Netflix [concurrency-limits](https://github.com/Netflix/concurrency-limits): AIMD·Vegas·Gradient 로 동시 요청 수를 정한다.
- Envoy [적응형 동시성](https://www.envoyproxy.io/docs/envoy/latest/configuration/http/http_filters/adaptive_concurrency_filter): 서버 쪽 프록시 필터.
- 서버가 알려 주는 값: `Retry-After`, `X-RateLimit-Limit`/`-Remaining`, IETF [draft-ietf-httpapi-ratelimit-headers-12](https://datatracker.ietf.org/doc/draft-ietf-httpapi-ratelimit-headers/) 의 `RateLimit` 필드.

## Decision

1. **고정 간격은 없다.** 모든 수집기는 원천 API 하나(할당량 하나)마다 `outbound_http_infrastructure::ProviderRate` 하나로
   묻고, 시도는 `execute_paced` 가 돈다(이미 재시도·`Retry-After` 의 정본인 `outbound-http-infrastructure` 에, 부품 하나).
   처음에는 제한이 없다: 한 번에 하나씩 묻는 수집기는 원천의 응답 시간이 속도를 정한다. 원천이 늦추라 하면 AWS 의
   클라이언트 속도 제한기가 잰 송신 속도의 0.7 배로 깎고 CUBIC 으로 되돌린다. AWS Retry Behavior 2.1 대로 시도마다 송신
   토큰 하나, 답마다 속도를 고친다. 계약과 코드에 원천별 간격·속도 숫자는 없다.
2. **늦추는 답.** HTTP 429(하루 할당량 답이 아닌 것), 503, 504, 원천의 스로틀 코드(data.go.kr 23·05), 우리 쪽 시간 초과, 끊긴
   연결. `Retry-After` 는 그 API 를 그때까지 붙든다. 같은 요청은 원천의 기존 정책(`DATA_GO_KR`: 세 번, 250 ms–5 s 전체
   지터)으로 다시 묻고, 다 쓰면 그 요청은 실패다(오늘처럼).
3. **할당량은 원천의 것 전부다.** 원천별 값은 원천이 공시하거나 답하는 한도뿐이다. 우리 몫(공매 1/5, RTMS 90 %)은 없다.
   게이트웨이의 `X-RateLimit-Limit`/`-Remaining`(과 `RateLimit` 필드)은 읽고 계약에 다시 적지 않는다. 할당량 답(429 또는
   22)이나 `X-RateLimit-Remaining` 0 이면 그 API 는 다음 KST 날까지 멈추고 run 은 실패하지 않는다. RTMS 는 남은 수가
   그 달이 지난번 쓴 호출보다 적으면 그 달을 시작하지 않는다.
4. **차단은 스로틀이 아니다.** data.go.kr 29(차단 IP)는 run 을 실패로 알린다. 웹사이트의 차단 규칙은 그대로다(ADR-0289 §3,
   ADR-0603 §8, ADR-0616 §7). 적응은 차단을 "나중에 더 빨리"로 읽지 않는다. 빨라진 뒤 원천이 거절하기 시작하면 그 레인은
   멈추고 보고한다. 피하지 않는다(프록시·IP 바꾸기·User-Agent 놀음 없음).
5. **API 가 없는 웹사이트는 오늘 잰 속도에서 시작한다.** 산단 분양공고(팩토리온·ILIS·KICOX·LH)는 이미 한 번에 하나, 쉬지
   않고 묻는다(사장 11-23) — 제한기의 제한 없는 시작이 바로 그 속도다. 법원경매는 제 AIMD 동시 폭(ADR-0289 §4)을 공유
   부품으로 옮기고(우리 `Pace` 대신 tower-resilience-core 의 공개 `AimdController`) 공유 속도도 받는다, 오늘의 폭에서
   시작하고 차단 대기·멈춤 규칙은 그대로(코디네이터 2026-12-02).
6. **run 의 증거.** API 마다: 보낸 요청(재시도 포함), 늦추라는 답, 첫 요청부터 마지막 답까지의 초, 이룬 속도, 기다린 초,
   제한된 속도, 늦춘 까닭별 수와 처음 100 개(시각·전후 속도·`Retry-After`), 원천의 한도 머리글. 공매는 단계별 벽시계(API
   호출·물건 미디어·공고 미디어·Bronze 커밋)와 미디어의 내려받기/사다리 나눔, 사다리의 프로세스 CPU 시간까지. 한 줄
   `onbid-run-evidence-json` 과 manifest 의 `rates`·`phases`, RTMS 요약의 `rates`. 지표를 이미 내는 수집기(공매의 textfile)는
   `foundation_onbid_api_requests`·`_throttles`·`_achieved_requests_per_second` 를 더 낸다.
7. **지킴이.** `scripts/guard/collectors-wait-only-on-the-provider.sh` 가 수집기 코드의 `sleep`·`ProviderRequestSpacing` 과 원천
   계약의 간격 열쇠를 거부한다. 남은 것은 `tools/ci/fixed-provider-spacing.baseline.json` 에만 있고 그 목록은 줄기만 한다.
   막는 사고: 위의 2026-12-01 공매.

### 고른 것과 진 것

| 후보 | 판정 |
|---|---|
| **AWS SDK 적응형 모드(CUBIC 토큰 버킷)** | 채택. 속도 기반이라 한 번에 하나씩 묻는 수집기도 늦출 수 있고, 스로틀 전에는 아무것도 하지 않는다(간격 숫자가 없다). aws-smithy-runtime 1.16.2 는 `acquire_permission_to_send_a_request`·`update_rate_limiter` 를 `pub(crate)` 로 두어 오케스트레이터 밖에서 부를 수 없으므로, 그 파일을 Apache-2.0 고지와 함께 그대로 들여온다(`provider_rate/client_rate_limiter.rs`, 바꾼 곳은 머리말에 적은 넷). 제3자 정책 해시가 파일을 고정하니 판을 올리면 차이로 보인다. |
| tower-resilience-adaptive 0.14(Netflix AIMD·Vegas·Gradient2) | 동시성만 정한다: 하한 1 에서는 한 번에 하나 묻는 수집기를 더 늦출 수 없다. AIMD 는 원천마다 지연 문턱 숫자가 든다. 법원경매의 동시 폭에는 그 core 의 `AimdController` 만 쓴다(5항). |
| congestion-limiter 0.1(Netflix 이식) | 2024-10 한 판 뒤로 유지가 없다. 동시성만 정하는 것도 같다. |
| governor(GCRA) | 정한 할당량을 지키는 고정 제한기다. 실행 중 속도를 바꾸지 못한다. |
| Envoy 적응형 동시성 | 서버 쪽 프록시 필터다. 수집기 클라이언트가 아니다. |
| smithy `Operation` + `RetryConfig::adaptive()` | AWS 코드를 그대로 쓰지만 모든 수집기의 HTTP 클라이언트(reqwest, 브라우저 프로필 클라이언트)를 smithy 의 것으로 바꿔야 한다. |
| 직접 짠다 | 재발명 금지(AGENTS.md 해결 접근 순서 4·5). |

## Consequences

- **전과 후(계산).** 공매 따라잡기의 호출 5,733 번이 기다리던 2,867 초 이상이 스로틀이 없으면 0 이 된다. 응답 시간과 미디어
  사다리는 그대로다. 실측은 머지·배포 뒤 다음 매일 run 의 `onbid-run-evidence-json` 이 API 마다의 호출·속도·스로틀과 단계
  시간으로 낸다.
- **공매 `item_bid_result.per_run_limit`** 20,000 → 24,000(24 × 시간마다 1,000): 20,000 은 우리 몫이 막던 값이다.
- **원천의 초당 한도는 모른다.** 공시가 없으니 첫 run 들이 23·429 를 받을 수 있다. 제한기가 그 답으로 속도를 정하고 증거에
  남는다. 하루 할당량을 처음으로 다 쓰는 날이 올 수 있다: 그때 그 API 는 다음 날까지 멈춘다(공매 item_detail 이 이미 그렇다).
- **들여온 제3자 코드.** `LICENSES/Apache-2.0.txt`, `REUSE.toml` 주석, `THIRD_PARTY_NOTICES.md`, 제3자 정책의 해시와 법적
  공개 검사들의 목록이 그 파일 하나를 이름한다.
- **두 번에 나눈다.** 이 결정의 첫 PR 은 공유 부품·공매·RTMS·지킴이다. 다음 PR 이 나머지 수집기(파일·법정동·주소·rt.molit·
  ILIS 둘·분양공고·법원경매·HUB/V-World 재시도)를 옮기고 `ProviderRequestSpacing` 과 죽은 `provider-rate-policy.v1.json`·
  `provider-rate-controller` 를 지우며 기준 목록을 비운다.
- **비용.** 0(같은 호출, 기다림만 준다).

---

2026-12-02 개정(W119 PR 2, 코디네이터 결정 B): 속도 부품은 HTTP·I/O 가 없는 크레이트
`foundation-provider-pace` 하나다 — 들여온 `client_rate_limiter.rs`, `ProviderRate`, 동시 요청의 `InFlight`(tower-resilience-core
`AimdController`), 모든 재시도가 쓰는 `Backoff`. `outbound-http-infrastructure` 에는 HTTP 답을 그 신호로 읽는 도우미
(`execute_paced`, `record_response`, `slow_down_of_*`, `quota_fields`)만 남는다. 이로써 응용 계층(법원경매의 묻기)도 기반 계층과 같은
부품을 쓴다. 법원경매의 차단 대기와 실패 대기는 그 부품의 형식 있는 신호다(`wait_after_block`: 계약의 단계, 속도는 바꾸지 않는다;
`wait_after_failure`: 공유 `Backoff`). 감정평가서 보기의 CAPTCHA 대기도 차단 대기다. 그래서 지킴이의 기준 목록은 비었다. 나머지 수집기
(파일·법정동·주소 전자지도·rt.molit·ILIS 둘·분양공고 넷·V-World 본문·RAON 재요청)도 옮겼고, 계약의 `request_spacing_*` 는 모두 없어졌으며,
`ProviderRequestSpacing` 과 죽은 `provider-rate-policy.v1.json`·`provider-rate-controller` 는 지웠다. 바로잡음: 위 표의 "제3자 정책 해시가
파일을 고정" 은 틀렸다 — 정책은 `LICENSES/Apache-2.0.txt` 와 `THIRD_PARTY_NOTICES.md` 의 해시를 고정하고, 들여온 파일은 `REUSE.toml`
주석과 고지가 이름하며, 판을 올릴 때의 차이는 git 이 보인다.


## 덧붙임 (2026-12-02, W119j): 잃은 답은 연속 상한까지 다시 묻고, 닿지 않는 API 는 그 run 에서만 멈춘다

결정은 그대로이고, 시간 초과·연결 끊김(잃은 답)을 이렇게 다룬다. 2026-12-02 RTMS run 3e6d12f9 가 15시간 3분 뒤
`getRTMSDataSvcRHTrade2 ... error sending request` 하나로 exit 1 했다. 잃은 답은 이미 감속 신호였지만 정책의 세 번 시도(250 ms~5 s) 안에서만
다시 물었고, 다 쓰면 오류가 run 을 끝냈다.

1. **잃은 답은 정책의 시도를 쓰지 않는다.** `execute_paced` 는 잃은 답을 정책의 대기 곡선으로 다시 묻고, 그 API 의 속도를 깎는다(감속 신호
   그대로). 답이 하나라도 오면(429·503 포함) 세기가 0 으로 돌아간다.
2. **연속 `LOSSES_BEFORE_UNREACHABLE`(10)번이면 그 API 는 이번 run 에서 닿지 않는다**(`ProviderRate::unreachable`). 호출은
   `ProviderUnavailable` 로 끝나고, 증거(`RateEvidence`)에 `unreachable: true` 가 남는다. 수가 하나인 까닭: 모든 수집기가 같은 공용 속도를
   쓰고, 시간은 각 정책의 대기 곡선이 정한다. data.go.kr(`DATA_GO_KR`)은 상한을 5 s 에서 60 s 로 올렸다. 보통의 세 번 시도는 상한에 닿지
   않으므로, 바뀌는 것은 잃은 답이 이어질 때뿐이다(대기 약 1~2분과 요청 자신의 시간 초과).
3. **수집기는 그 API 만 멈추고 run 을 깨끗이 끝낸다.** RTMS 는 그 달을 `Stopped`(미룸), Onbid 는 `Sent::OverBudget` 으로 받는다. 하루
   할당량 표시(`quota_refused`)는 남기지 않으므로 다음 run 이 다시 묻는다. 상태를 저장하고 exit 0, 결과 단어는 쓴 것에 따라
   `changed`/`unchanged` 그대로다(코디네이터 결정).
4. **조용히 넘어가지 않는다.** 그런 run 은 Pipes 로 lane 의 done check(`collected`)를 severity WARN 의 실패로 보고하고
   (`pipes::outcome_warned`), 어떤 API 가 닿지 않았는지 `warning` 에 적는다. Dagster 화면과 경고 경로에 다른 WARN 처럼 닿는다.
   막는(blocking) 검사가 아니므로 하류는 그대로 돈다.

시험: `outbound-http-infrastructure` `rate_signals/tests.rs` 의 연결을 끊는 가짜 서버(끊다가 답함: 정책의 시도를 넘겨 성공; 늘 끊음:
열 번 뒤 `ProviderUnavailable`·`unreachable`), RTMS `an_unreachable_api_stops_its_month_asks_nothing_and_is_asked_again_next_run`,
`pipes` `a_run_that_read_to_the_end_with_a_warning_fails_its_done_check_as_a_warning`. 파일 데이터·ILIS 는 1·2 의 긴 재시도를 받고, 실패
처리는 각자의 것 그대로다(파일 데이터는 실패한 파일을 다음 run 에 다시 묻는다).

## 덧붙임 (2026-12-02, W119p): 창을 말하지 않는 rate-limit 필드는 하루를 정하지 않는다

결정은 그대로이고, 원천의 rate-limit 필드를 이렇게 읽는다. 2026-12-02 RTMS run 7dc66e5d 가 일곱 API(분양권·오피스텔 매매/전월세·연립다세대
매매/전월세·단독다가구 매매/전월세)를 그날 할당량 소진으로 멈췄다. 증거는 저마다 `X-RateLimit-Limit 35, Remaining 0` 이었지만 각 API 는
그 전에 59~4,143번 답했고, 429 도 code 22 도 없었다(throttle 0). 하루 할당량이 35 일 수 없으니 그 필드는 몇 초짜리 창이었다. 같은 run 의
다른 두 API 는 `limit 1,000,000` 을 냈다(사장 승인 트래픽). data.go.kr 의 `X-RateLimit-*` 는 창을 말하지 않는다.

1. **하루 멈춤은 원천의 할당량 답뿐이다**: 본문 code 22(`LIMITED_NUMBER_OF_SERVICE_REQUESTS_EXCEEDS_ERROR`), 또는 할당량이 넘었다고
   말하는 HTTP 429(`API token quota exceeded`). `Remaining 0` 은 하루를 멈추지 않는다(`call_gateway` 의 `quota_spent` 를 없앴다).
2. **그 밖의 429 와 code 23 은 감속이다**(`gateway_throttle`): 창이 비었다는 뜻이고, 속도를 깎고 `Retry-After` 를 지킨다.
3. **RTMS 는 Remaining 으로 달을 미루지 않는다**: 달은 그 API 가 그날 할당량 답을 하지 않았으면 시작한다(`State::fits`). 진짜 하루
   할당량이 달 중간에 끝나면 그 달은 통째로 버리고 다음 날 다시 묻는다(드물다, 하루 1,000,000).
4. 필드는 증거로 남긴다(`RateEvidence.quota`). 원천이 창을 말하면(`RateLimit-Policy` 의 `w=`) 그때 창 단위로 읽는다.

같은 잘못으로 Onbid 의 상세류 API(`limit 10, remaining 0`, 2026-12-02 측정)도 몇 번 만에 그날을 멈췄을 수 있다. 시험:
`gateway_throttle` 의 429 세 경우, RTMS `a_month_starts_unless_the_provider_gave_the_day_s_quota_answer`.

**2026-12-03 덧붙임(W101f, 코디네이터 결정): 시도를 다 써도 남는 429 는 그 API 만 할당량 초기화까지 세워 둔다.** 2026-12-03 02:04Z
RTMS run f3b55462 가 첫 API(`getRTMSDataSvcInduTrade`)에서 HTTP 429 `TooManyRequests` 를 세 번 받고 run 전체가 실패했다. 본문에
할당량 말이 없어 감속(2)으로 읽혔고, 시도가 끝나자 오류가 run 을 끝냈다. 그래서 일곱 주택 종류는 묻지도 못했다. 전날 run 7dc66e5d 가
KST 자정(15:00Z)을 넘겨 그 API 에 64,260번을 물었으니 그날 할당량이 다 쓰였을 것이다. data.go.kr 의 할당량은 API 마다 따로다.

1. **페이스 층의 시도를 다 쓰고도 마지막 답이 HTTP 429 면, 본문이 무엇이든 그 API 는 할당량 소진이다**(`call_gateway` 의
   `GatewayCall.parked`). 호출하는 쪽은 그날 할당량 답처럼 그 API 만 세운다(`quota_refused`). 다음 KST 자정(`quota_reset`)까지다.
   run 은 다른 API 로 계속한다. 응답을 잃은 것(도달 불가)과 다른 오류는 그대로다.
2. **run 은 세운 API 와 그 초기화 시각을 구체화 메타데이터에 적는다**(요약의 `parked_until`). run 은 초록으로 끝나고, 완료 검사가
   WARN 으로 그 API 들을 말한다(`run_warning`, `pipes::outcome_warned`).
3. **run 이 실패하는 것은 둘뿐이다**: 할당량이 아닌 오류, 또는 계획한 API 가 모두 세워졌고 아무것도 땅에 닿지 않았을 때(`all_parked`).
   아무것도 하지 못한 run 만 실패로 본다. 백필 날의 끝처럼 여러 달을 담은 뒤 모든 할당량을 쓴 run 은 WARN 이다.
4. 세 data.go.kr 수집기(RTMS, Onbid, 파일 데이터의 OpenAPI 대조)가 같은 `call_gateway` 를 쓰므로 함께 바뀐다. 파일 데이터의 대조는
   그날 건너뛴다(이미 할당량 답에서 그랬다).

시험: `a_bare_429_that_outlasts_the_attempts_parks_only_that_api`(본문 없는 429),
`a_parked_api_waits_for_the_next_kst_midnight_and_only_a_run_of_parked_apis_alone_fails`, RTMS
`a_429_that_outlasts_the_attempts_parks_its_kind_and_the_next_kind_is_asked`.

**2026-12-03 덧붙임 b(W101f, 코디네이터 결정): 서비스 키의 속도는 하나이고, 429 는 먼저 창을 기다려 넘긴다.** 위 덧붙임이 산 뒤의
RTMS run b76e0131(06:13-06:52Z)은 149 달을 담았다. 하지만 12 API 중 11 개를 그날 세웠다. 저마다 새 속도로 20-47 req/s 까지
올라가다 `X-RateLimit-Limit 35` 를 만났고, 0.1 초 안에 429 를 세 번 받았다(분양권: 0.715, 0.747, 0.824 초). 그 API 들은 38-245 번
답한 뒤였다. 혼자 남은 연립다세대 매매는 16.7 req/s 에 자리 잡아 38,218 번 물었다. 그러니 그 429 는 하루 할당량이 아니라 속도 제한의
창이다. 포털의 오류 코드 안내(https://www.data.go.kr/tcs/dss/selectErrCodePopupView.do)도 둘을 가른다. 22 는 API 서비스의 일일
허용량이고, 23 은 초당 허용량이며, `API rate limit exceeded` 는 서버의 동시 요청 한도다. 초당 한도가 키 단위인지 API 단위인지는
문서에 없다. 그래서 더 좁은 쪽, 키 하나로 본다.

1. **run 의 data.go.kr 요청은 서비스 키의 속도 하나를 함께 쓴다**(`KEY_RATE`): RTMS 와 Onbid 의 `Fetcher` 는 API 마다 `ProviderRate`
   를 두지 않는다. 어느 API 의 429 든 모두를 늦추고, 나중에 묻는 종류는 키가 배운 속도에서 시작한다. 하루 할당량(코드 22)과 세움은
   여전히 API 마다다(`quota_refused`). API 별 호출 수는 `budget.calls` 에 남고, Onbid 요약에도 넣었다.
2. **429 는 표준 지수 백오프로 창을 기다린다**(`WINDOW`, `WINDOW_WAITS`): 페이스 층의 시도가 끝난 뒤 1 초부터 두 배씩, full jitter,
   여섯 번(모두 63 초 이하)이다. 매번 공유 속도를 깎고, `Retry-After` 가 있으면 그만큼 잡는다(`ProviderRate::throttled`). 그 뒤에도
   429 면 덧붙임 1 대로 그 API 만 세운다. 시험은 밀리초를 기다린다.
3. Onbid 의 API 별 속도 지표(`foundation_onbid_api_*`)는 이제 키 하나의 계열이다. API 별 수는 `calls` 다.

시험: `a_429_window_is_waited_out_and_every_api_of_the_key_shares_one_rate`, `a_bare_429_that_outlasts_the_attempts_parks_only_that_api`
(시도 × (기다림 + 1)), RTMS `a_429_that_outlasts_the_attempts_parks_its_kind_and_the_next_kind_is_asked`.

**2026-12-03 덧붙임 c(W101f, 코디네이터 결정): 백오프를 넘긴 429 는 그 run 에서만 그 API 를 멈춘다. 하루를 세우는 것은 할당량 답뿐이다.**
덧붙임 b 가 산 뒤의 RTMS run 0e1a2a16(12-04 KST 첫 run, 15:02-15:16Z)에서도 12 API 중 11 개가 75-106 번 답한 뒤 429 를 냈다. 그 429 는
63 초의 백오프와 0.5 req/s 까지 깎인 키 속도를 넘겼다. 코디네이터가 사장의 포털에서 확인했다: RTMS 16 개 활용신청은 모두 운영 계정이고
하루 1,000,000 번이다. 그러니 그 429 는 하루 할당량이 아니라 게이트웨이의 폭주 벌칙이다.

1. **시도와 백오프를 넘긴 429 는 그 API 를 이 run 에서만 멈춘다**(`Fetcher::run_parked`, Onbid 는 `Sent::OverBudget`). 요약의 `parked_until`
   은 "the next run" 이고, 완료 검사는 WARN 이다. 다음 run(박자든 수동이든)이 다시 묻는다. 파일 데이터의 OpenAPI 대조는 그 run 에서
   그 이유로 건너뛴다.
2. **KST 하루를 세우는 것은 할당량 답뿐이다**: 코드 22, 또는 할당량이 넘었다고 말하는 429 다(`Budget::quota_answered`).
3. **잘못된 규칙으로 저장된 하루 세움은 버린다**: 상태의 필드가 `quota_refused` 에서 `quota_answered` 로 바뀌었다. 그래서 12-03 에 429
   로 적힌 세움은 읽히지 않는다. 그날 어떤 run 도 할당량 답을 받지 않았다(이력 12-03). 손으로 상태를 고치지 않는다.
4. 계획한 API 가 모두 세워졌고(하루든 run 이든) 아무것도 담지 못한 run 만 멈춘 것이다. Onbid 의 계획은 그날 물은 API 들이다
   (덧붙임 b 뒤로 속도 증거는 키 하나라 API 이름이 없다).

다음(측정 뒤): 벌칙이 얼마나 가는지와 실제 초당 한도를 매시간의 수동 run 으로 잰다. 그다음 키 속도가 한도 아래에서 시작해 올라가게
한다(AIMD/CUBIC, 처음부터 벌칙을 밟지 않게).

시험: `a_bare_429_that_outlasts_the_attempts_parks_only_that_api`(이 run 만, 다음 run 은 다시 물음),
`a_parked_api_waits_for_the_next_kst_midnight_or_the_next_run_and_only_a_run_of_parked_apis_alone_fails`,
`a_state_saved_with_the_old_day_parks_loads_without_them`, RTMS `a_429_that_outlasts_the_attempts_parks_its_kind_and_the_next_kind_is_asked`.

**2026-12-04 덧붙임 d(W101g): 키의 속도 하나도 API 마다 429 를 적는다.** 덧붙임 b 뒤로 속도 증거는 키 하나라 어느 API 가 몇 번째 답에서
429 를 받았고 그 벌칙이 언제 끝났는지 읽을 수 없었다. `call_gateway` 는 답마다 `ProviderRate::observe_answer(API, 상태, 필드)` 를 부르고,
증거의 `operations` 가 API 마다 답 수, 429 수, 첫 429 전의 답 수, 첫·마지막 429 의 시각, 첫 429 뒤 처음 받은 다른 답의 시각, 본
`X-RateLimit-Limit` 들, 가장 낮은 `Remaining`, 첫 429 까지의 마지막 답 40 개(시각·상태·필드)를 남긴다. 매시간의 수동 run 은 이것으로
API 별 벌칙 길이와 창(필드가 몇 초에 걸쳐 0 이 되는지)을 잰다. 시험: `each_operation_of_a_shared_rate_keeps_its_429s_and_the_fields_that_led_to_them`.

**2026-12-04 덧붙임 e(W101g, 코디네이터 결정): 할당량 답이 아닌 429 는 run 안에서 끝까지 물러섰다 다시 묻는다.** 덧붙임 c 의 1(백오프를 넘긴
429 는 그 API 를 run 에서 멈춘다)을 대신한다. 2026-12-04 17:07-17:20Z 에 노트북에서 같은 키로 API 마다 1.5 초에 한 번 물었는데도 12 API 중
3-6 개가 HTTP 429 코드 23(`LIMITED_NUMBER_OF_SERVICE_REQUESTS_PER_SECOND_EXCEEDS_ERROR`, `X-RateLimit-Limit 35, Remaining 0`)을 냈고, 어느
API 인지는 매번 달랐다. 그때 우리 AWS run 은 하나도 없었다. 코디네이터가 사장의 허락으로 옛 공짱 운영 계정을 읽기만 해서 찾았다. 그 계정의
실거래 배치(`prod-gongzzang-batch-real-transaction`, 매일 17:00Z, 약 45 분)가 같은 시각에 돌았다. 그러니 키의 초당 한도는 함께 쓰는
이가 있는 압력이다. 63 초 뒤 그 API 를 멈출 일이 아니다.

1. **할당량 답이 아닌 429 는 물러섰다 다시 묻는다. 횟수의 끝은 없다**(`call_gateway`): 페이스 층의 시도 뒤 `WINDOW` 백오프(1 초부터 두 배,
   32 초까지, full jitter)로 기다리고, 429 마다 키 속도를 깎는다. 답이 오거나, 할당량 답이 오거나, 응답을 잃어 도달 불가가 될 때까지다. 다른
   시간 상한은 두지 않는다. run 의 끝은 플랫폼의 한도(`dagster.yaml` `run_monitoring.max_runtime_seconds`) 하나다.
2. **run 세움(`Fetcher::run_parked`, `GatewayCall::parked`, 요약의 "the next run")은 없앴다.** 하루 세움은 그대로 할당량 답뿐이다
   (`quota_answered`).
3. **게이트웨이의 JSON 거절 본문을 읽는다**: `_type=json` 의 429 는 `OpenAPI_ServiceResponse.cmmMsgHeader.returnReasonCode` 에 코드를 담는다
   (2026-12-04 측정). `result_code` 가 이것을 읽지 못하면 코드 22(하루 할당량)도 끝없이 기다렸을 것이다. 이제 22 는 하루 세움, 23 은 감속이다.

4. **기다리는 동안 키의 풀에 다른 run 이 줄 서면 양보한다**(코디네이터 결정): 키 풀(root ADR-0630 2026-12-04 덧붙임)은 한 자리라 끝없는 기다림이
   Onbid 의 매시 run 을 굶길 수 있다. run 의 Dagster op 가 같은 풀의 대기 run 을 보면 `FOUNDATION_PLATFORM_YIELD_FILE` 의 파일을 만든다.
   `call_gateway` 는 429 를 기다릴 때마다 그 파일을 보고, 있으면 기다림을 끝낸다(`GatewayCall::yielded`). 그 run 은 더 묻지 않고, 담은
   달과 상태를 저장한다. 그리고 WARN "yielded the key to a queued run of its pool" 과 요약의 `yielded` 로 끝난다. 다시 큐에 넣는 것은
   Dagster 쪽이다(ADR-0630). 시험: `a_429_wait_yields_the_key_to_a_queued_run_of_its_pool`, RTMS
   `a_429_wait_yields_the_key_and_the_month_is_asked_again_after`.

시험: `a_429_that_outlasts_the_old_backoff_is_still_waited_out_and_answered`, RTMS
`a_429_is_waited_out_past_the_old_backoff_and_the_kind_s_month_lands`(옛 63 초 백오프보다 429 하나 더), `the_gateway_s_volume_answers_slow_down_or_stop_for_the_day`
(JSON 의 22·23), `a_parked_api_waits_for_the_next_kst_midnight_and_only_a_run_of_parked_apis_alone_fails`.

**2026-12-04 덧붙임 f(W101g, 코디네이터 결정): 한 번 막히면 그 run 은 막힌 속도의 BETA 아래에 머문다.** 측정(노트북, 운영 키, land_trade,
2026-12-04 02:53Z): 순차로 초당 5·10·15·20·25·30 번은 429 가 없었다(지연 28 ms). 초당 40 번에서는 38 번째까지 답하고 그 뒤는 모두 429 였다.
첫 429 뒤 60 초 만에 처음 답했다(2 초마다 물음). 그러니 API 의 초당 한도는 약 35-38 이고, 넘으면 1 분 막힌다. 덧붙임 e 가 산 뒤의 수동 run
672bd448(21:19Z-02:57Z, 멈춤)은 평균 초당 약 1.6 번이었다. 7.5 시간에 밀린 달 145 개를 담았다. 순차 요청이 지연 속도(약 35/s)로 올라가
한도를 밟고, 1 분 쉬기를 되풀이했다. 게다가 막힘 안의 429 마다 CUBIC 이 기다림의 속도로 다시 깎아, 배운 한도가 무너졌다.

1. **막힘 하나에 한 번만 깎는다**(`ProviderRate::throttled`): 답 뒤 첫 429 만 속도를 깎고 W_max(그때의 보낸 속도)를 정한다. 다음 답이 올
   때까지의 429 는 세고 기다리기만 한다.
2. **막힌 뒤로 그 run 은 BETA·W_max 를 넘지 않는다**(벤더링한 `ClientRateLimiter` 의 hold): CUBIC 의 BETA(0.7)다. 위로 더듬지 않는다.
   한 번 더듬을 때마다 1 분이 들기 때문이다.
3. **배운 것은 다음 run 으로 간다**(`LearnedRate`: W_max 와 막힌 시각, RTMS·Onbid 상태의 `pace`): 다음 run 은 `ProviderRate::resume` 으로
   CUBIC 자신의 시간 회복 곡선에서 시작한다. 막힌 뒤 지난 시간으로 시작 속도를 정하고, 측정 속도의 두 배를 넘지 않는다. 그래서 공유
   사용자가 바빴던 시각의 막힘이 뒤의 run 을 낮게 묶지 않는다. 손으로 적은 숫자는 없다.

시험: `after_a_throttle_the_rate_holds_below_it_and_never_probes_up`, `a_run_resumes_from_the_learned_rate_by_cubic_s_recovery_over_the_time_since`,
`only_the_first_throttle_after_an_answer_cuts_and_what_is_learned_is_carried`.

**2026-12-05 덧붙임 g(W101h, 코디네이터 결정): 속도는 (키, API)마다 하나이고, 그 상한은 API 가 적은 한도의 BETA 다.** 사장(12-04)이
속도 규칙이 늘어나 지저분하다고 했다. 그날의 규칙은 일곱이었다: 코드 22 하루 세움, run 양보(덧붙임 e 4), 막힌 뒤 BETA·W_max 에 머묾
(덧붙임 f 2), 키 하나의 속도(덧붙임 b 1), CUBIC 시간 회복으로 다음 run 재개(덧붙임 f 3), 키 풀과 Onbid 우선순위(root ADR-0630 2026-12-04
덧붙임). 측정이 그 전제를 바꿨다. 한도는 키가 아니라 API 마다다: land_trade 는 초당 30 번까지 429 가 없고, 40 번이면 38 번째 뒤로
막히며, 막힘은 약 60 초다. Onbid API 는 `X-RateLimit-Limit 10` 을 적는다. 그런데 키 하나의 속도라 12-04 Onbid run 은 item_bid_result 의
한 번 막힘 뒤로 모든 API 가 초당 6.2 번에 묶였다. 또 CUBIC 의 시간 회복은 몇 분만 지나도 한도를 넘으므로, 다음 run 마다 한 번씩 60 초를
막혔다.

1. **(키, API)마다 `ProviderRate` 하나**(공용 부품 `foundation-provider-pace` 의 `ApiRates`): 한 API 의 막힘은 그 API 만 늦춘다. 가장 느린
   API(item_bid_result, 10)가 다른 API 를 붙잡지 않는다. 닿지 않는 API 도 그 API 만 멈춘다.
2. **상한은 BETA(0.7) × API 의 한도다**(벤더링한 `ClientRateLimiter::cap`): 한도는 API 가 답의 `X-RateLimit-Limit` 에 적은 수다. 창을
   말하지 않으므로 초당으로 읽는다. 더 긴 창의 같은 수보다 엄하지 않다. 적은 것이 없으면 그 API 가 막힌 속도다. 그래서 위로 더듬는 일이
   없고, run 마다 60 초를 내지 않는다. data.go.kr RTMS 는 35 × 0.7 = 24.5/s, Onbid 는 7/s 다.
3. **run 안의 막힘은 덧붙임 f 의 1-2 그대로다**: 답 뒤 첫 429 만 깎고, 그 run 에서는 BETA·W_max 에 머문다(함께 쓰는 이의 시각).
4. **배운 한도는 API 마다 다음 run 으로 간다**(상태의 `paces`: API → 초당 한도). 적힌 한도가 있으면 그것이다. 그래서 함께 쓰는 이가 바빴던
   run 의 막힘이 다음 run 을 낮게 묶지 않는다. 예전 필드 `pace`(키 하나, 막힌 시각)는 읽지 않는다. 손으로 상태를 고치지 않는다.
5. **지운 것**: 키 하나의 속도 `KEY_RATE`(덧붙임 b 1), CUBIC 시간 회복 재개와 `LearnedRate.tripped_at_unix_seconds`(덧붙임 f 3), run
   양보(덧붙임 e 4: `FOUNDATION_PLATFORM_YIELD_FILE`, `GatewayCall::yielded`, 요약의 `yielded`, Dagster 의 `yield_watch`·`queued_lanes`·
   `<레인>_requeue` 센서·`perfectory-platform/yielded` 태그), Onbid 의 `priority`. data.go.kr 키는 풀에서 빠진다(root ADR-0630 2026-12-05
   덧붙임): RTMS 와 Onbid 는 묻는 API 가 겹치지 않으니 함께 돌아도 서로의 한도를 쓰지 않는다.
6. **남는 것**: 하루 세움은 할당량 답뿐(코드 22, 덧붙임 c 2)이고, 할당량이 아닌 429 는 `WINDOW` 백오프로 끝까지 기다린다(덧붙임 e 1).
   Onbid 의 `per_run_limit` 은 속도가 아니라 한 run 이 쥔 저장 안 된 Bronze 의 상한이라 그대로다.

시험: `a_stated_limit_caps_the_rate_below_it_from_the_next_request`, `a_run_starts_at_the_ceiling_of_each_api_s_carried_limit_and_learns_the_stated_one`,
`the_slowest_api_of_a_key_holds_only_itself`, Onbid `a_429_window_is_waited_out_and_holds_only_its_own_api`, RTMS
`an_unreachable_api_stops_its_month_asks_nothing_and_is_asked_again_next_run`.
