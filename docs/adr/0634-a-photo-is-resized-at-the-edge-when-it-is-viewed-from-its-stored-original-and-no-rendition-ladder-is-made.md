# ADR 0634: 사진은 볼 때 엣지에서 원본으로부터 줄이고, 표시 사다리는 만들지 않는다

- Status: Accepted
- Date: 2026-12-02
- Supersedes: [ADR-0427](./0427-a-photo-is-shown-from-a-rendition-ladder-made-once-from-its-stored-original.md)(표시 사다리를
  수집 때 미리 만든다). 그 §1(원본이 정본)·§5(원본 규칙 감시)·§6(출처 표시)·§7(경매도 같은 저장소)은 이 ADR 이 그대로 잇는다.
- Amends: [ADR-0297](./0297-parcel-media-captures-originals-first-and-pre-generates-display-sizes.md) §2(표시 크기를 미리
  만든다 → 볼 때 엣지에서 만든다)·§4(즉석 변환은 이제 예외가 아니라 기본 길이다). §1 원본 우선·§3 위생·§5 서빙·§6 한
  저장소는 그대로다.
- Builds on: [ADR-0298](./0298-content-addressed-media-is-a-write-once-store-not-a-per-object-bronze-ledger.md),
  [ADR-0461](./0461-korean-visitors-enter-through-a-cloudfront-front-door-in-seoul-in-a-separate-aws-account-applied-by-the-host.md)
  (서울 앞문), ADR-0626 §6-1(미디어 저장소 하나)

## Context

사장 2026-12-02("best"): 미리 만든 사다리 대신 볼 때 엣지에서 변환한다. 까닭: 보지 않는 사진은 만들지 않고, 크기를 바꿔도
백필이 없고, 지금 화면은 임시다.

지금(ADR-0427)은 수집기가 저장한 사진마다 AVIF·WebP × 긴 변 400·960·1920 의 사다리 6 파일과 그 표시(manifest)를 R2 에
쓴다.

- 만드는 곳은 둘이다(읽기만 한 목록, 2026-12-02).
  - 공매 수집기의 미디어 단계(`onbid_media.rs` → `media_renditions.rs`, 호스트와 AWS).
  - 호스트의 매시 작업 `media_ladder_backlog`(경매 사진).
- 경매·산단 고시 수집기와 매물 사진은 원본만 저장한다. 매물 사진의 `?rendition=` 길은 늘 404 다.
- 사다리의 규격은 네 곳에 복사돼 있다(`r2-connections` `parcel_media.renditions`, 웹 `photo-ladder.ts`, 공짱 공용 커널
  `media.rs`, `platform.definition.json`). 키는 두 철자로 세 곳에서 만든다.
- 공매 일일 run 은 3시간 13분~3시간 28분이고 그 ~54 % 가 미디어(대부분 사다리)다(코디네이터 2026-12-02, W101c 실측).
- 인코더는 어셈블리 없는 rav1e 였다(#1846, 닫음).

### Cloudflare 이미지 변환의 사실(공식 문서, 2026-12-02 읽음)

| 무엇 | 사실 | 출처 |
|---|---|---|
| 값 | Cloudflare 바깥(R2 등) 이미지의 변환: 매달 고유 변환 5,000 무료, 그 뒤 1,000 당 $0.50. Free 요금제는 한도를 넘으면 캐시된 것만 내주고 새것은 오류 9422(과금 없음) | [pricing](https://developers.cloudflare.com/images/pricing/) |
| 고유 변환 | (원천 이미지, 변환 매개변수) 하나가 하나다. 같은 달에 되풀이해도 한 번. `format`·`quality` 는 고유성에 들지 않는다: 같은 폭의 AVIF 와 WebP 는 하나로 센다. 달력의 달마다 새로 센다 | [pricing](https://developers.cloudflare.com/images/pricing/) |
| URL | `https://<zone>/cdn-cgi/image/<options>/<source>` | [transform via URL](https://developers.cloudflare.com/images/transform-images/transform-via-url/) |
| 원천 | 기본은 같은 존의 원천만 받는다. 허용 출처 목록은 호스트(정확히 또는 `*.`)와 경로 접두사로 맞춘다. API: `PATCH /zones/{zone_id}/settings/transformations`(`on`), `…/settings/transformations_allowed_origins` | [sources](https://developers.cloudflare.com/images/transform-images/sources/), [API](https://developers.cloudflare.com/api/resources/zones/subresources/transformations_allowed_origins/) |
| 캐시 | 변환 결과는 엣지에 캐시되고 원본의 `Cache-Control` 을 따른다. 결과를 따로 지울 수 없고, 원본 URL 을 지우면 그 변환도 지워진다 | [transform via URL](https://developers.cloudflare.com/images/transform-images/transform-via-url/), [features](https://developers.cloudflare.com/images/optimization/features/) |
| 메타데이터·방향 | 기본 `metadata=copyright`: 저작권 태그 말고는 EXIF·XMP·IPTC 를 버린다(GPS 포함). 원천 형식이 지원하면 방향을 먼저 적용한다 | [features](https://developers.cloudflare.com/images/optimization/features/) |
| 한계 | 바깥 원천: 파일 100 MB, 면적 100 MP, 긴 변 12,000 px, **AVIF 는 1,200 px**. AVIF 가 빨리 안 되면 WebP·JPEG 로 물러선다. AVIF 입력은 Enterprise 전용 | [limits](https://developers.cloudflare.com/images/get-started/limits/) |
| 형식 협상 | `format=auto` 는 브라우저가 읽는 가장 효율적인 형식을 준다 | [features](https://developers.cloudflare.com/images/optimization/features/) |

### 우리 엣지의 사실

- 사진은 by-PNU 게이트웨이 Worker 가 `catalog.perfectory.io` 에서 R2 바인딩으로 내보낸다(`media/display/sha256/<해시>.<확장자>`,
  `public, max-age=31536000, immutable`).
- 한국 방문자는 CloudFront 서울 앞문을 거친다(ADR-0461). 원천은 `catalog-origin.perfectory.io`(존 `perfectory.io`)다.
- 앞문의 캐시 키에는 `Accept` 가 없고 쿼리 문자열도 닿지 않는다(`cdn-front-door.contract.json` `cache`). 그래서 `format=auto`
  의 응답은 앞문에서 형식 하나로 굳는다.
- 게이트웨이는 쿼리가 붙은 요청을 받지 않는다.

## Decision

1. **원본이 정본이다(그대로).** 원본은 `media/display/sha256/` 에 내용주소로 한 번 쓴다(ADR-0298, ADR-0626 §6-1). 받기·저장은 오늘과
   같다. 위생(ADR-0297 §3)은 저장 때의 `display_master` 가 계속 한다.
2. **표시 크기는 볼 때 엣지에서 만든다.**
   - 길은 Cloudflare 이미지 변환의 URL 꼴이다: `/cdn-cgi/image/<options>/media/display/sha256/<해시>.<확장자>`.
   - 존 `perfectory.io` 에서 원천 호스트 `catalog-origin.perfectory.io` 로 쓴다.
   - 변환된 응답은 원본의 `immutable` 캐시를 따르므로, 앞문도 1 년 캐시한다.
   - 옵션은 계약이 정한 고정 문자열이다: 폭(긴 변, `fit=scale-down` 으로 원본보다 키우지 않는다)과 형식.
   - **형식은 URL 이 이름한다.** `format=auto` 는 쓰지 않는다(앞문의 캐시 키). 화면의 `<picture>` 가 AVIF 를 먼저, WebP 를
     다음으로 내놓는다. Cloudflare 는 형식을 고유성에서 빼므로 값이 늘지 않는다.
   - AVIF 는 Cloudflare 의 한계 1,200 px 안의 폭(400·960)에만 낸다. 1920 은 WebP 만이다.
3. **폭은 계약의 목록 하나다.** `parcel_media.display`(`definitions/platform.definition.json` → 생성되는 `r2-connections.contract.json`)
   가 폭 목록, 형식별 최대 폭, `fit` 을 지닌다. 세 곳이 그것을 읽는다.
   - 웹의 URL 만들기(아래 4).
   - 존 설정(아래 5).
   - 가드의 기대값(아래 7).
4. **사진 URL 은 만드는 곳 하나로 만든다.** 웹의 `lib/media/photo-ladder.ts` 를 `photo-src.ts` 로 바꾼다. 원본 URL 과 폭별
   `srcset`(형식별)을 계약에서 만든다. 공매·경매·매물 화면이 모두 그것을 쓴다.
   - 더니어와 이후의 Lynx 앱도 같은 계약의 같은 규칙을 쓴다(지금 둘 다 사진 URL 을 만들지 않는다).
   - 공급자를 바꿀 때(예: imgproxy) 바뀌는 곳은 이 함수와 아래 5 뿐이다.
5. **존의 설정은 OpenTofu 다(`infra/cdn`, 앞문과 같은 존).**
   - 변환을 켠다(`transformations` = `on`).
   - 허용 출처는 `catalog-origin.perfectory.io/media/display/` 와 미리보기 호스트의 같은 경로뿐이다.
   - **WAF 사용자 규칙 하나가 값을 묶는다.** 그 호스트의 `/cdn-cgi/image/` 요청 가운데 계약의 옵션 접두사(폭 × 형식, 다섯
     가지)로 시작하지 않는 것은 막는다(`starts_with`, 모든 요금제).
   - 그래서 한 달의 고유 변환은 "그달 본 원본 수 × 3 폭"을 넘지 않는다.
   - 웹의 규칙만으로 묶지 않는 까닭: URL 은 누구나 만들 수 있고, 폭 하나가 고유 변환 하나다.
6. **매물 사진(비공개 저장소, 인가된 길)은 이 길에 들지 않는다.** 원본을 API 로 내보내는 오늘 그대로이고, 깨진 `?rendition=` 길은
   지운다. 공개된 원천에만 쓰는 엣지 변환을 비공개 사진에 쓰는 길은 따로 정한다(열린 질문).
7. **사다리를 만드는 코드는 지운다.**
   - 공매 미디어 단계의 사다리.
   - `media_renditions.rs`, `media_ladder_backlog` 명령·작업·유닛·정의.
   - `foundation-media-renditions` 의 `render`. `image` 의 AVIF·WebP 인코더가 빠지므로 rav1e 도 빠진다.
   - 계약의 `renditions`·`ladder_backlog`·쓰기 접두사 `media/rendition/`.
   - 공용 커널의 `rendition_key`·`rendition_manifest_key` 와 그 공짱 사본, 지표 `ladders_*`.
   - 원본이 쓰는 것(`display_master`, `dimensions`, 캐시 머리글)은 남긴다.
   - 가드:
     - Rust 코드가 사다리 키를 쓰지 않는다(semgrep).
     - 웹에서 사진 경로(`display/sha256`, `/cdn-cgi/image`)는 `photo-src.ts` 밖에서 문자열로 나오지 않는다(semgrep).
     - 계약 시험이 웹·존 규칙·게이트웨이의 경로를 계약에 묶는다.
8. **R2 의 사다리 객체는 파생물이다.** 화면이 4 의 URL 만 쓰게 된 뒤에 지운다. 지우는 것은 나열한 키뿐이다(§지울 것).
   게이트웨이의 경로 규칙에서 `rendition/` 갈래도 그때 뺀다.

## 측정·값

### 사진 수(추정)

R2 의 목록은 결정에 쓰지 않는다(코디네이터·사장 2026-12-02, 기록용이라 건너뜀). 이미 적힌 Silver 사진 색인의 수로 잡는다.

| 원천 | 원본 수 | 출처 |
|---|---|---|
| 공매 | 29,180 | Silver `onbid_real_estate_item_photo`, 2026-11-06(ADR-0427 Context) |
| 경매 | ~220,000 | 사건 2만 × 사진 ~11, #1100 의 계산(`data-go-kr-onbid.contract.json` `media.ladder_backlog`) |
| 합 | ~249,000 | |

### 값의 꼴(계산)

한 달의 고유 변환 = 그달 본 원본 × 그 원본을 본 폭의 수(1~3). 형식은 세지 않는다. 5,000 까지는 0, 그 뒤 1,000 당 $0.50 이다
([pricing](https://developers.cloudflare.com/images/pricing/)).

| 그달 본 것 | 고유 변환 | 달 값 |
|---|---|---|
| 사진 2,500 장 × 2 폭 | 5,000 | $0 |
| 사진 10,000 장 × 2 폭 | 20,000 | $7.5 |
| 사진 50,000 장 × 2 폭 | 100,000 | $47.5 |
| 모든 사진(~249,000) × 3 폭, 매달 | ~747,000 | ~$371(천장) |

- 사다리의 값(ADR-0427 의 계산 꼴)은 저장 249,000 × 413 KB ≈ 103 GB(월 ~$1.5)와 수집 호스트의 CPU 였다.
  경매 첫 바퀴만 ~275 CPU 시간, 공매 백필은 ~36 시간이다.
- **이미지 Paid 요금제로 시작한다(사장 2026-12-02).** 보는 사람이 Free 요금제의 한도 넘김(오류 9422, 원본으로 대체)을 보지
  않게 한다. 사장이 2026-12-02 계정에서 켰다(확인 화면: 기본 $0/달, 고유 변환 5,000 포함, 그 뒤 1,000 당 $0.50; 변환만이고
  Images 저장·Stream 은 쓰지 않는다). Paid 의 값([pricing](https://developers.cloudflare.com/images/pricing/), 2026-12-02 읽음):
  - 처음 5,000 고유 변환은 포함, 그 뒤 1,000 당 $0.50/달.
  - 기본 요금은 적혀 있지 않다. "Images 밖에 저장된 이미지를 변환하면 Images Transformed 만 청구된다".
  - 저장(10만 장당 $5)과 전달(10만 장당 $1)은 Images 안에 저장한 이미지에만 붙는다. 사면서 "자체 저장소"를 고른다.
- **청구 알림.** Cloudflare 의 예산 알림([budget alerts](https://developers.cloudflare.com/billing/manage/budget-alerts/))은
  다음과 같다.
  - 계정 전체의 사용량 기반 지출이 정한 달러를 넘으면 메일을 보낸다. 하루 한 번 앞날까지를 세고, 막지는 않는다.
  - 문서에 API·Terraform 길이 없어 대시보드 설정 하나다(**Manage Account > Billing > Billable Usage > Create budget alert**).
  - 계정 전체라 R2·Workers 의 사용량도 든다. 그래서 문턱은 "지금 달의 사용량 기반 지출 + 계약의
    `parcel_media.display.monthly_budget_usd`(제안 $10)"이다. 사장이 Billable Usage 화면의 지금 값을 보고 한 번 정한다.
  - 2026-06 부터 예산 알림이 없는 PayGo 계정에는 $10 알림이 기본으로 생긴다
    ([changelog](https://developers.cloudflare.com/changelog/post/2026-06-15-budget-alerts-default-on/)). 이미 있으면 그
    문턱을 위 값으로 고친다.
  - 이미지만 보는 알림(Notifications 의 Usage Based Billing, API 의 `billing_usage_alert`, OpenTofu 의
    `cloudflare_notification_policy`)은 코드로 둘 수 있다. 다만 Pro 이상에서만 되고, Images 의 product 값이 공개 문서에 없다
    ([usage-based billing](https://developers.cloudflare.com/billing/understand/usage-based-billing/),
    [policies API](https://developers.cloudflare.com/api/resources/alerting/subresources/policies/methods/create/)).
    계정이 되면 그 값을 계정의 `available_alerts` 로 읽은 뒤 `infra/cdn` 에 더한다(열린 질문).

### 공매 run(전과 뒤)

- 전: 일일 run 3시간 13분~3시간 28분, 그 ~54 % 가 미디어(W101c 실측, 코디네이터 2026-12-02).
- 뒤: 이 결정의 첫 PR 이 배포된 뒤의 첫 일일 run 의 `onbid-run-evidence-json`(단계별 초). 사장의 말대로 그 측정을 기다리지 않고
  들인다(2026-12-02). 결과는 코디네이터에게 보고하고 여기 적지 않는다.

### 공급자를 다시 견줄 때

Cloudflare Images 로 시작한다. 한 달의 고유 변환이 ~30,000 을 넘으면 자체 imgproxy 와 다시 견준다. 그 무렵 변환 값이
늘 켜 둔 컨테이너 하나의 값과 엇갈린다(코디네이터 2026-12-02). 옮기는 곳은 결정 4 의 URL 만들기 하나와 변환 서버 하나다.

## Consequences

- 수집 run 에서 사다리 시간이 빠진다(§측정·값). 크기를 바꿔도 백필이 없다. 계약의 폭을 바꾸면 그달부터 새 고유 변환이다.
- 첫 보기는 Cloudflare 가 원본을 읽어 변환하는 시간만큼 느리다. 그 뒤는 Cloudflare 와 앞문의 캐시다.
- 보는 사진이 늘면 값이 는다(§측정·값의 꼴). 지금 사진 수의 천장은 모든 사진 × 3 폭 × 매달 ≈ 747,000 고유 변환, **달 ~$371** 이다.
  값을 묶는 것은 폭의 계약 목록과 WAF 규칙(결정 5)이고, 넘는 것을 알리는 것은 예산 알림이다.
- Cloudflare 의 URL 꼴에 묶인다. 바꾸는 곳은 4·5 뿐이다.
- AVIF 는 960 px 까지다.
- 존 설정을 적용하는 계정 토큰(`cloudflare-deploy` 그룹, 호스트의 `edge_settings.py`)은 이미 모든 존의 영역 설정·영역 WAF 편집과
  계정의 Images 편집을 가진다(코디네이터가 대시보드에서 확인, 2026-12-02). 그래서 이 결정에 토큰 바꾸기는 없다. ADR-0436 의 권한
  목록(DNS 편집·Zone 읽기)보다 훨씬 넓다. 최소 권한으로 좁히는 일은 코디네이터의 후속이다.

## 기각한 대안

- **사다리를 남긴다(ADR-0427).** 보지 않는 사진도 만든다. 크기를 바꾸면 모든 사진을 다시 만든다.
- **Worker 의 Images 바인딩.** 응답을 스스로 캐시하지 않고, 형식은 Worker 가 골라야 한다. 바인딩의 방향·메타데이터 처리는
  문서에 없다([bindings](https://developers.cloudflare.com/images/transform-images/bindings/)). 우리 코드가 늘고, 위생을
  확인할 길이 없다.
- **`format=auto`.** 앞문의 캐시 키에 `Accept` 가 없어 형식 하나로 굳는다.
- **imgproxy 등 자체 변환 서버.** ADR-0297 이 서버 운영 부담으로 기각했다. 4 가 그리로 가는 길을 한 곳으로 남긴다.

## 지울 것(화면이 4 를 쓴 뒤)

접두사 셋을 통째로 지운다. 개수와 바이트는 세지 않는다(기록용, 결정에 쓰지 않음; 코디네이터 2026-12-02).

| 접두사(버킷 `foundation-platform-lakehouse-prod`) | 무엇 |
|---|---|
| `media/rendition/ladder=1/` | 사다리와 그 표시 |
| `onbid/media/renditions/r1/` | 옛 철자의 남은 것(`r2_move.py` 뒤 비어 있어야 한다) |
| `media/listing-photo/renditions/r1/` | 매물 사다리 자리(쓰는 코드가 없다) |

## 덧붙임 (2026-12-02, W119f 4/4)

결정은 그대로이고, §지울 것의 길과 접두사를 이렇게 정한다(사장 승인 2026-12-02, 코디네이터 결정).

- **지우는 것은 규칙 하나다: `media/rendition/ladder=1/` 아래, 하루(86,400 초)가 지난 객체.** Cloudflare 가 비동기로 지운다. 원본
  `media/display/sha256/` 은 어떤 규칙도 닿지 않는다(시험 `test_lakehouse_bucket_contract.py` 가 지키는 저장소의 모든 꼴에 대해 본다).
- 표의 다른 둘은 규칙을 두지 않는다. `onbid/media/renditions/r1/` 은 옛 철자이고 ADR-0626 §6-2 의 `media` 이동이 이미 `onbid/media/` 전체에
  규칙을 두었다(남은 사다리는 그 이동이 `media/rendition/ladder=1/` 로 옮겼다). `media/listing-photo/renditions/r1/` 은 공짱 자기 버킷의
  자리이고 쓴 적이 없다(`?rendition=` 길은 늘 404 였다). 남의 버킷은 이 결정이 바꾸지 않는다.
- **레이크하우스 버킷과 그 생명주기 목록 전체는 코드다.** `infra/lakehouse-bucket` 이 버킷을 한 번 들여오고(만들지 않는다, `prevent_destroy`),
  목록을 `config/lakehouse-bucket.contract.json` 에서 읽어 통째로 쓴다. 호스트의 `edge_settings.py` 가 shape ledger 뒤에 같은 계정 토큰으로
  적용한다(ADR-0476 과 같은 길, 다른 Cloudflare 스택과 함께 나중에 CI 로 옮긴다). Cloudflare 의 목록 API 는 목록을 통째로 바꾸므로 쓰는 곳은
  하나다: semgrep `one-writer-of-the-lakehouse-lifecycle`. 계약은 버킷의 목록을 한 번 읽은 그대로(규칙 다섯, 코디네이터의 읽기 전용 GET)에서
  시작하고 사다리 규칙 하나를 더했다. 공급자는 목록을 들여올 수 없어서 첫 적용이 같은 다섯과 새 하나를 다시 쓴다.
- 병합은 #1859(화면이 4 의 URL 만 쓴다)가 살아 있는 뒤다. 확인은 그 뒤 접두사가 비었는지와 `media/display/sha256/` 의 개수가 그대로인지
  (코디네이터의 읽기 전용 목록, 전과 후).
- 사다리가 비면 이름 계약의 `rendition` 꼴과 이 규칙을 지운다(규칙이 비어 있는 접두사를 남기지 않는다, ADR-0626 §6-2 의 5).
