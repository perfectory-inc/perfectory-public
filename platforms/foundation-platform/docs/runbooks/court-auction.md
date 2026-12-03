---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-11-12
---

# 법원경매정보 (courtauction.go.kr) — 수집·적재 런북

루트 ADR-0280(소유)과 ADR-0289(브라우저로 묻고, 스스로 속도를 조절하고, 막혀도 끝까지 모은다)의 운영 절차다.
값(엔드포인트·헤더·세션 풀·막힘 신호·대기 단계·속도 조절·시간 예산)은 `infra/lakehouse/contracts/courtauction-go-kr.contract.json`
하나에 있다. 이 문서는 값을 다시 적지 않는다.

## 흐름

| 작업 | 단위 | 하는 일 |
|---|---|---|
| `court_auction_collect` (작업 등록부 일정, default_pool) | `foundation-court-auction-collect.service` → `scripts/ops/court-auction-collect.sh` | `collect-courtauction-go-kr`: 물건 검색 네 조합 → 매각결과 검색 두 조합. 조합마다 첫 쪽으로 쪽 수를 알고, 나머지 쪽은 계약 `collection.pace` 의 폭만큼 동시에. 검색 하나에 gzip JSON Lines Bronze 객체 하나 |
| `court_auction_silver` (default_pool, 발행기 DuckDB) | `foundation-court-auction-silver-load.service` → `scripts/ops/court-auction-silver-load.sh` | `plan-silver-load-objects` 가 R2 만 보고 검색마다 표의 커밋 요약이 아직 기록하지 않은 객체를 받고(계약 `silver_load`), `load-courtauction-go-kr-silver`(루트 ADR-0559): 하나뿐인 해석기로 PNU, `silver.court_auction_item`·`silver.court_auction_sale_result` 에 바뀐 행만, 끝에 두 표의 법정동 변경 따라가기(옮겨진 행만). 물건상세 객체는 사진, 문서 여섯 표(사건·매각물건명세서 요약·기일내역·목록내역·제시외건물·감정요항표, 루트 ADR-0540)의 바뀐 것, 읽은 기록 순으로 커밋한다. 계획은 읽은 기록 표와 마지막 문서 표 둘 다 기준이라, 새 문서 표는 창 안의 물건상세 객체로 처음 채워진다. 공통코드 객체(목록을 끝까지 읽은 실행마다 한 요청, 계약 `common_codes`)는 이름이 바뀐 코드를 `silver.court_auction_code` 에 쌓는다(루트 ADR-0540 §5). 사건상세·현황조사·감정평가 객체는 문서 표(사건·관련사건·목록별 종국결과·당사자 구분, 현황조사 회차와 목록, 감정평가 회차)의 바뀐 것, 그다음 읽은 기록(`silver.court_auction_case_document_fetch_attempt`) 순으로 커밋하고, 계획은 문서마다 읽은 기록 표 기준이다 |

상태: `/var/lib/foundation-platform/court-auction/`(`journal.log`, 실행마다 `runs/<실행>/run.log`). 다음 실행을 막는 상태 파일은 없다.

## 막혔을 때 (사람 할 일 없음)

사이트는 막힘을 HTTP 200 + `data.ipcheck=false`, 리다이렉트, JSON 자리의 HTML 로 답한다(계약 `collection.block_signals`).
막힘의 단위는 쿠키다. 수집기는 막힘을 **거절로 읽지 않는다**: 계약 `collection.session.block_waits_seconds` 만큼 기다린 뒤
막힌 세션을 버리고 첫 화면으로 새 세션(새 쿠키)을 열어 같은 쪽을 다시 묻는다. 횟수 상한은 없다. 막힐 때마다 그 묶음의 동시
요청 폭이 줄어든다(AIMD). 프록시·IP 돌리기·CAPTCHA 풀기는 하지 않는다(ADR-0289 §6).

- 실행의 끝은 계약의 시간 예산(`run_time_budget_seconds`)뿐이다. 다 못 읽은 검색은 불완전 전수로 남고(삭제 표지 없음), 다음 실행이 처음부터 다시 읽는다.
- 막힘이 아닌 실패(네트워크·5xx·JSON 깨짐)는 계약 횟수만큼 다시 묻고, 그래도 안 되면 그 쪽을 Bronze 행의 `request_params.night.failed_pages` 에 남긴다(append-only 실패 장부, 루트 ADR-0352 §2). 조용히 버리지 않는다.
- **진행 없음 알림:** 한 실행이 답을 하나도 못 받으면(시간 예산 내내 막힘) 그 실행만 실패로 끝난다. 그 실패가 단위 실패 알림과 준비도 보고(ADR-0442)에 뜬다. 알림은 알리기만 한다. 다음 실행은 일정대로 다시 묻는다.
- 실행마다 무엇이 있었는지는 `manifest.json` 과 Bronze 행의 `request_params.night` 에 있다: `asking`(요청·답·막힘·세션 갱신·재시도·실패·미완 수)과 `sessions`(세션마다 연 시각·요청 수·막힌 시각).
- 운영자가 시간대를 좁히고 싶으면 더니어의 작업 창 스위치(루트 ADR-0282, `switches/court_auction_collect.window`)를 쓴다. 기본은 하루 어느 때나다.

옛 방식(ADR-0281: 거절 시 정지, `refused.json`, `job clear-refusal`, 새벽 창과 `job start-outside-quiet-hours`)은 없앴다.
2026-11-06 실행이 1,528 요청째 `ipcheck=false` 로 멈추고 11-07 실행이 그 파일 때문에 시작조차 못 한 것이 마지막이다.
배포 뒤 서버에 남은 `collector/refused.json` 은 아무것도 읽지 않는 파일이다.

## 실행 한 번의 양 (참고)

물건 검색 ±365일 창 약 108,306행(2026-10-21) ÷ 50 = 약 2,167쪽, 매각결과 약 251쪽 = 약 2,420 요청. 시제품(2026-10-21)은 목록
전체를 약 8분에 받았다. Bronze 는 요청당 약 9.9KB 라 한 실행 약 24MB, 한 해 약 8.8GB(append-only), R2 저장 월 약 $0.13.
사이트 호출 비용은 없다.

## 필지 패널에 처음 띄우기 (ADR-0353, ADR-0382)

명령은 사장 터미널(PowerShell·cmd)에 그대로 붙인다. `$` 도 작은따옴표 바깥 묶음도 없다: 바깥은 큰따옴표, 시각은 서버의
`date +%s` 가 `xargs -o` 로 넘긴다(`-o` 는 `sudo` 에 터미널을 되돌려 준다).

1. #969 병합·배포 뒤 첫 밤 전, 거절 파일을 지운다(위 "거절당했을 때" 3번과 같은 길, 지울 것이 없으면 66):

   ```
   ssh -tt ai-server "date +%s | xargs -o -I{} sudo -n /opt/perfectory-control/current/platforms/foundation-platform/scripts/ops/by-pnu-pack-operator.sh job clear-refusal court_auction_collect --requested-at {} --reason 'the 2026-10-20 refusal was a daytime attended run; the 2026-10-19 night passed; owner approved collection 2026-10-30'"
   ```

2. 다음 날 06:30 KST 적재 뒤 요약 줄(`courtauction-go-kr-duckdb-summary-json`)의 물건 검색 객체 `resolved_by_grade` 를 본다. 코드 길(ADR-0382)은
   `pnu_basis` 가 `legal_dong_code`·`legal_dong_code_superseded` 인 행이다.
3. 07:05 KST(22:05 UTC) `gold_court_auction_rebuild` 첫 커밋 뒤, 창(04:30–21:50 UTC) 밖에서 레인을 처음 전환한다.
   먼저 `--dry-run`, 그다음 진짜:

   ```
   ssh -tt ai-server "date +%s | xargs -o -I{} sudo -n /opt/perfectory-control/current/platforms/foundation-platform/scripts/ops/by-pnu-pack-operator.sh parcel-court-auction cutover 1 --dry-run --requested-at {} --reason 'first cut-over of the court auction lane, dry run (ADR-0353)'"
   ssh -tt ai-server "date +%s | xargs -o -I{} sudo -n /opt/perfectory-control/current/platforms/foundation-platform/scripts/ops/by-pnu-pack-operator.sh parcel-court-auction cutover 1 --requested-at {} --reason 'first cut-over of the court auction lane (ADR-0353)'"
   ```

   그 전까지 `by_pnu_court_auction_bake` 는 `nothing to do` 로 끝난다. 그 뒤로는 Gold 커밋마다 이 레인만 굽는다.

## 출처 표시

원천의 출처 표시 의무(대한민국법원 법원경매정보, 저작권 보호정책)는 ODCS 목적 칸과 Silver 행의 원천·Bronze 키에
남는다(ADR-0281 §6). 공짱 화면은 출처를 보이지 않는다(루트 ADR-0428).

## 코드 이름 (루트 ADR-0540 §5)

기일결과(매각·유찰 ...)·기일종류·목록구분·물건종류·입찰구분·감정요항표 항목의 이름은 저장소에 두지 않는다. 수집기가 실행마다
사이트의 공통코드(`/pgj/scframe/lib/sccd/list.on`)를 계약 `common_codes.groups` 의 묶음 전부로 한 번 묻고, Gold 가 `names` 에
적힌 칸 옆에 `*_name` 으로 붙인다. 화면에 이름 대신 빈칸이 보이면: 그 실행의 `courtauction.go.kr common codes:` 줄(실패 사유),
`silver.court_auction_code` 에 그 묶음·코드가 있는지 본다. 새 묶음이 필요하면 계약에 묶음과 칸을 더한다(다음 실행부터 받는다).

## 사건 문서 (루트 ADR-0540 §1·§3)

물건상세 뒤에 같은 실행이 이번 목록의 진행 사건 가운데 때가 된 것(한 번도 안 읽음 → 사건의 물건 목록 칸이 바뀜 → 기일 전후 →
30 일 backstop)의 사건상세·현황조사·감정평가를 묻는다. 현황조사·감정평가는 최신 회차를 묻고, 답이 다른 회차를 나열하면 그 회차도
묻는다. 예산은 계약 `case_documents.run_time_budget_seconds`(물건상세가 그만큼 먼저 멈춘다). 실행 줄
`courtauction.go.kr case documents:` 에 대상·요청·실패 수가 나온다. 다 못 물은 사건은 다음 실행이 이어 묻는다.

## 감정평가서 PDF (루트 ADR-0540 §1)

사건 문서 뒤에 같은 실행이 `silver.court_auction_appraisal` 의 회차 가운데 아직 저장하지 않은 감정평가서를, 사이트의 감정평가 화면이
여는 kapanet 뷰어(`ca.kapanet.or.kr/view/…`)에서 받아 공용 저장소(`onbid/media/sha256/<해시>.pdf`)에 한 번 담는다. 상한·동시·예산은
계약 `appraisal_reports`. 뷰어가 reCAPTCHA 를 요구하면 **풀지 않는다**: 그 파일은 `captcha` 로 기록하고 건너뛰며, 계약의 대기를 두고,
연속 `captcha_stop_after` 번이면 그 실행은 멈춘다(다음 실행이 다시 묻는다). 실행 줄 `courtauction.go.kr appraisal reports:` 에
요청·저장·캡차 수가 나온다. 캡차 기록은 `silver.court_auction_appraisal_report_fetch_attempt` 의 `outcome = 'captcha'`.

## 문건·송달 (루트 ADR-0575 §4·§5)

사건 문서(`case_documents`)의 네 번째 문서다: 때가 된 사건(목록이 바뀜 — 새 기일·결과·상태, 또는 기일 전후)마다 다른 사건 문서와
함께 한 번 묻는다. Silver 는 `silver.court_auction_case_filing`(접수일·제출자 자격·문건 종류·처리·결과)과
`silver.court_auction_case_delivery`(등록일·도달일·결과·받는 사람 자격·종류·처리), 사건마다 판. 사이트가 O 로 가린 이름 낱말은 싣지
않고, 가림이 없는 줄은 처리만 싣는다(이름과 종류를 가를 수 없다). 원문은 Bronze 에만 있다.

## 현황조사서 임대차관계 (루트 ADR-0575 §6)

사건 문서의 다섯 번째 문서(`case_survey_report`, PGJ15BP01 `selectCurstExmndc`)다. 현황조사 문서(`selectCurstExmnRletIndctLst`)가
주지 않는 임대차 목록(점유부분·용도·보증금·차임·전입일자·확정일자·비고)을 회차마다 받아 `silver.court_auction_survey_tenant` 에 판으로
싣는다. 임차인 이름(`intrpsNm`)과 주민번호 칸(`enrrno`)은 Silver 에 없고 Bronze 에만 있다. 화면은 현황조사서 칸의 임대차관계 표.

## 매각공고 (루트 ADR-0575 §6)

공통코드 뒤에 같은 실행이 법원 목록(60 곳) → 법원·입찰구분·달(이번 달·다음 달)마다 매각공고 목록 → 공고마다 상세를 읽는다(사이트는
오늘 이후 공고만 준다). Silver 는 `silver.court_auction_sale_notice`(공고마다 최신)와 `silver.court_auction_sale_notice_item`(공고마다
목록 판: 매각물건·정정공고·취소변경공고). 화면은 회차의 정정·취소·변경 공고. 실행 줄 `courtauction.go.kr sale notices:` 에 법원·목록·공고
수가 나온다.

## 배당요구종기공고 (루트 ADR-0575 §6)

매각공고 뒤에 같은 실행이 그 단계가 읽은 법원마다 담당계 목록 → 담당계마다 배당요구종기공고 목록(사건마다 개시결정일·공고일·배당요구종기일)
→ 아직 `silver.court_auction_dividend_property` 에 없는 사건만 물건 목록(주소·용도·등기 고유번호)을 묻는다. 목록은 채권자·채무자·소유자
이름을 가리지 않고 주지만 Silver 는 그 칸을 읽지 않는다(Bronze 에만). 실행 줄 `courtauction.go.kr dividend notices:` 에 담당계·목록·사건·
물건 목록 수가 나온다.

## 매각물건명세서 PDF (루트 ADR-0575)

물건상세 뒤, 사건 문서 앞에 같은 실행이 그 실행에 읽은 물건 가운데 사이트 화면이 명세서를 여는 것(실물, 기일입찰은 매각기일 7 일 전부터,
기간입찰은 입찰 시작 7 일 전부터)의 판(문서 ID)을 `silver.court_auction_sale_specification_fetch_attempt` 에 저장·없음으로 적히지 않았을 때만
묻는다. 한 판은 요청 셋이다: 사이트의 열람 기록 단계(법원 쪽 열람 기록이 판마다 한 번 남는다) → 법원 문서뷰어(`ecfs.scourt.go.kr`)
문서 정보 → PDF. 워터마크는 이름·받는 시각 없이 "개인정보유출주의 제출일시: <작성 시각>" 만 보낸다. PDF 에는 사람 이름이 있으므로
공용 저장소가 아니라 `courtauction-go-kr/sale-specifications/sha256/<해시>.pdf`(필지 경계가 서빙하지 않는 접두)에 둔다. 상한·동시·예산은
계약 `sale_specifications`. 캡차나 로그인 화면이 오면 풀지 않고 `captcha` 로 적은 뒤 그 실행의 명세서 단계를 멈춘다. 실행 줄
`courtauction.go.kr sale specifications:` 에 제안·대상·요청·저장 수가 나온다.

## 개인정보 (루트 ADR-0540)

받은 응답은 Bronze 에 바이트 그대로 있다. 사람 이름이 있는 칸(지분 서술 `dspslStkCtt`, 사법보좌관 `jdgeAojAsstnNm`, 당사자 `intrpsNm`, 감정평가사 `aeeEvlExamrNm` 등)은
Silver 칸이 없고, Silver 가 싣는 서술(명세서 요약·비고·감정요항표)은 계약 `personal_names` 규칙으로 이름을 `○○○` 로 가린다.
가림이 놓친 이름을 보면 그 낱말 자리(앞뒤 낱말)를 계약에 더하고, 다음 물건상세 읽기부터 고쳐진다(바뀐 판만 새로 붙는다).

## 법정동 코드 변경 따라가기

적재가 끝나면 같은 실행이 `silver.legal_dong_code_change` 를 본다(루트 ADR-0329 §3, ADR-0416). 표의 커밋 기록
`follow:silver.legal_dong_code_change@<스냅숏>@<UTC>` 이후 변경 표가 움직였으면, `views.changed_codes` 가 이름 대는 코드
아래의 현재 행과 PNU 가 없는 행만 다시 잇고, 연결이 바뀐 행만 덧붙인다. 따라가기 기록이 아직 없는 표는 처음 한 번 현재
행 전부를 다시 잇는다. 요약 줄의 `follow`/`follows` 가 `checked`·`appended` 를 센다.
