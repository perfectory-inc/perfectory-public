---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-10-19
---

# 온비드 공매 (data.go.kr) — 수집·적재 런북

루트 ADR-0280(공매·법원경매·등록공장은 Foundation 이 PNU 로 묶는 공공 원천) 의 운영 절차다.
엔드포인트·호출 상한·주기는 `infra/lakehouse/contracts/data-go-kr-onbid.contract.json` 하나에 있다. 이 문서는 값을 다시 적지 않는다.

## 흐름

| 작업 | 단위 | 하는 일 |
|---|---|---|
| `onbid_public_auction_collect` (매시 7분, default_pool) | `foundation-onbid-collect.service` → `scripts/ops/onbid-collect.sh` | `collect-data-go-kr-onbid`: 공고·공고 입찰결과(매시간), 물건 전수(계약의 간격마다), 목록에서 빠진 회차의 입찰결과. API 하나에 gzip JSON Lines Bronze 객체 하나. 적재로 넘기는 것은 없다 |
| `onbid_public_auction_silver` (매시 50분, default_pool) | `foundation-onbid-silver-load.service` → `scripts/ops/onbid-silver-load.sh` | `plan-silver-load-objects` 가 R2 만 보고 표마다 커밋 요약이 아직 기록하지 않은 Bronze 객체를 받고(계약 `silver_load`: 최근 7일, 표마다 24개), 발행기의 `load-data-go-kr-onbid-silver` 가 객체마다(발행기 안의 DuckDB 가 행을 만들고 발행기가 Iceberg 추가 커밋으로 붙인다, root ADR-0559) 커밋 하나로 여덟 표(`silver_load.tables`)에 쌓는다. 물건 목록의 필지는 `place_identity_stage`(원천 코드 먼저, 다음 물건명 주소)가 놓는다. 쌓을 것이 없으면 아무것도 띄우지 않는다. 저널 줄의 `data-go-kr-onbid-summary-json` 에 `"engine": "duckdb"` 가 찍힌다. 받은 사본은 끝나면 지운다 |

상태는 `/var/lib/foundation-platform/onbid/` 에 있다: `collector/state.json`(KST 날짜별 API 호출 수, 마지막 완전 전수 시각, 그 전수의 열린 회차, 결과를 기다리는 회차), `journal.log`. 대기열은 없다: 적재가 실패한 객체는 표에 기록이 없으니 다음 계획이 다시 받는다.

늦은 객체: 기록 없이 7일(`silver_load.window_days`)보다 오래 남은 Bronze 객체가 있으면 적재가 그것까지 쌓은 뒤 실패로 끝나고 알림이 간다(일지에 `LATE`). 적재가 그동안 실패해 왔다는 뜻이니 그 원인을 본다. 다음 실행은 이미 쌓였으므로 초록이다. 스냅숏 보존(30일)에서 2일을 뺀 지평선보다 오래된 객체는 기록이 만료됐을 수 있어 비교하지 않는다.

## 처음 켜기 (사장 단계 하나)

1. 키 파일을 놓는다. 값은 data.go.kr 마이페이지의 일반 인증키다. 2026-10-19 에 이 키로 네 API 가 모두 응답하는 것을 확인했다.
   값은 명령줄에 쓰지 않는다. 한 줄 파일(`DATA_GO_KR_SERVICE_KEY=...`)을 편집기로 만들어 넘기고 지운다.

   ```bash
   sudoedit /root/data-go-kr.lines
   sudo python3 /opt/foundation-platform/current/scripts/deploy/runtime_secrets.py set data-go-kr /root/data-go-kr.lines
   sudo shred -u /root/data-go-kr.lines
   ```

2. 감독 아래 한 번 돌린다. 꺼진 작업은 `start-scheduled-job.sh` 가 거부하므로 단위를 직접 시작한다:
   `sudo systemctl start foundation-onbid-collect.service` 뒤 `journalctl -u foundation-onbid-collect.service`.
   첫 전수는 약 95호출, 수 분이다. 물건 전수가 3시간마다인 것은 호출 한도가 아니라 Bronze 저장 비용 때문이다(계약 `item_list` 설명).
3. `foundation-onbid-silver-load.service` 를 한 번 시작하고 요약 줄(`data-go-kr-onbid-summary-json`)의 `item_rows`·`items_with_pnu` 를 본다.
4. 첫 적재의 Bronze 바이트를 재서 perfectory-ops 의 비용 추정(`runs/2026-10-19-parcel-sources-cost.md`)에 덧붙인다. 추정의 2배를 넘으면 켜지 않는다.
5. 두 작업의 `enabled` 를 켜는 PR(ADR-0122 §4).

## 읽는 법

- **API 가 멈췄다** (`report.stopped_by_budget`): 원천의 하루 할당량을 다 썼다 — 게이트웨이가 할당량 답(429 또는 코드 22)을 했거나 `X-RateLimit-Remaining` 이 0 이었다. 우리 몫은 없다(루트 ADR-0629, 사장 2026-12-02: 할당량 전부). 실패가 아니다. 다음 KST 날에 이어진다.
- **속도** (루트 ADR-0629): 고정 간격은 없다. API 마다 원천의 답이 속도를 정한다(23·05·429·503·504·시간 초과·끊긴 연결이면 깎고, `Retry-After` 면 그때까지 기다린다). 저널 줄 `onbid-run-evidence-json` 의 `rates[]` 가 API 마다 요청·늦추라는 답과 그 까닭·이룬 속도·원천의 `X-RateLimit-Limit`/`-Remaining` 을, `phases` 가 API 호출·물건 미디어·공고 미디어·Bronze 커밋의 초를 낸다. 미디어의 `download_millis`·`ladder_millis`·`ladder_cpu_millis`(사다리의 프로세스 CPU 시간; 벽시계에 가까우면 CPU 가 묶는다)는 `onbid-media-summary-json` 에 있다. 같은 API 의 스로틀이 run 마다 늘면 원천이 늦추라는 것이고, 29(차단 IP)면 실행이 실패로 멈춘다 — 피하지 않고 보고한다.
- **실행이 실패했다**: 00·03 이 아닌 답(키 미등록, 필수 파라미터, 서버 오류). 메시지에 resultCode 가 있다. 키는 로그·Bronze 어디에도 쓰지 않는다.
- **결과를 못 받은 회차** (`state.results_given_up`): 목록에서 빠졌는데 계약의 횟수만큼 물어도 결과가 없던 회차. 목록이 쪽을 넘기는 사이 밀려 잠깐 안 보였던 회차일 수 있다. 다음 전수에 다시 보이면 Silver 에 새 행으로 다시 들어온다.
- **물건상세·사진 커버리지** (루트 ADR-0330): 수집기가 매 run 끝에 `/var/lib/foundation-jobs/metrics/onbid-item-detail.prom` 에 입찰이 끝나지 않은 회차 수(`open`)·상세와 미디어가 모두 들어간 회차 수(`covered`)·그중 사진이 있는 회차 수(`with_photos`)·`coverage_ratio` 를 쓴다. 상세는 물건(`cltrMngNo`)마다 한 번, 마감 이른 열린 회차로 받고 그 미디어를 물건의 모든 회차가 쓴다(루트 ADR-0339). 물건은 미디어가 전부 저장(또는 영구 제외: 형식 불명·상한 초과·4xx)된 뒤에만 완료로 표시되고(`state.items`), 덜 받힌 물건은 다음 run 이 상세를 다시 받는다. 회차는 그 물건이 완료면 완료로 센다.
  - `FoundationOnbidDetailCoverageRegressed`: 비율이 하루 최고치보다 5%p 넘게 3시간 떨어져 있다. run.log 의 `onbid-media-summary-json` 에서 `errored`(KAMCO 오류·타임아웃)·`time_budget_reached`·`budget_exhausted`(하루 다운로드 상한) 중 무엇이 늘었는지 본다. 하루 상한이면 계약 `media.daily_download_limit` 을, 시간이면 `media.run_time_budget_seconds`(작업 40분 한도 안)를 잰 뒤 올린다.
  - `FoundationOnbidDetailCoverageStale`: 3시간째 파일이 갱신되지 않았다. 수집 작업 실패(위 '실행이 실패했다')이거나, 디렉터리가 없거나 권한이 다르다(`jobs.v1.json` `state_directories`, 릴리스가 만든다).
- **사진이 원본 크기로 보이는가** (루트 ADR-0424·0427·0486): 같은 파일의 `with_originals` 는 사진이 있는 완료 물건 중 사진 원본이 하나라도 저장된 물건 수다. 원본 URL 은 계약 `media.fields.originals` 규칙이 물건상세의 `potoUrlList[].urlAdr`(`…/FileMngPrcsController/dnldFile.do?…&downloadImageKind=THNL_NM`, 178×134 썸네일)에서 만든다(`downloadImageKind=CLG_FILE_NM` 이 원본).
  - `FoundationOnbidPhotoOriginalsNotShown`: 사진 있는 물건 중 원본이 있는 것이 이틀째 절반 미만이다. 먼저 `foundation_onbid_photo_original_attempted` 를 본다 — 0 이면 규칙이 API 의 URL 에 맞지 않는다(2026-11-06~11 의 사고: 규칙이 웹 화면의 `dnldImgFile.do` 를 적고 있었다). 최신 item-detail Bronze 객체에서 아직 `http` 로 남은 `urlAdr` 의 경로·질의 이름을 규칙의 `path_suffix`·`query` 와 대조하고, 그 URL 하나를 질의 값만 바꿔 공개 GET 해 픽셀 크기를 잰 뒤 계약을 고친다. 고친 뒤 이미 완료된 물건이 원본을 받게 하려면 `coverage::MEDIA_FIELDS` 를 올린다.
  - `FoundationOnbidPhotoOriginalRuleMismatch`: 원본을 물었는데 지난 run 의 절반 넘게 HTML 이거나 썸네일 크기였다 — 제공자가 질의 값의 뜻을 바꿨다. 위와 같이 대조한다.
