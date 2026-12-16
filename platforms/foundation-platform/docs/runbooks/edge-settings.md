---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-12-16
---

# 엣지 스택 — Cloudflare·서울 앞문을 CI 가 코드로 맞춘다

[루트 ADR-0637](../../../../docs/adr/0637-cloudflare-deploys-and-edge-applies-run-in-github-actions-under-narrow-account-tokens-and-the-edge-state-is-kms-encrypted.md).
모든 엣지 스택은 GitHub Actions 가 적용한다. 평상시 사람이 하는 일은 없다. 더니어 콘솔의 엣지(Access·Tunnel·DNS)는
`infra/identity-edge`(`console-edge.tf`)의 것이다. 직원은 AWS Zitadel 의 역할로 들어오고, 허용 목록은 따로 없다.
호스트(ai-server)의 엣지 적용(`infra/edge`, `edge_settings.py`, `foundation-edge-settings.service`)은 지웠다(W142b, 2026-12-16).
R2 상태 버킷의 `edge/terraform.tfstate` 는 그 적용의 마지막 상태로 남은 객체이고, 아무도 읽지 않는다.

## CI 의 엣지 스택 (루트 ADR-0637)

- `.github/workflows/cloudflare-apply.yml` 이 main 의 release 빌드 뒤에 `shape-ledger`·`lakehouse-bucket`·`cdn` 을 적용한다(스택마다 작업 하나,
  `scripts/deploy/aws-stack.py`, 계약 `config/aws-platform.contract.json` `ci.cloudflare.stacks`). 다시 적용은 그 워크플로의
  "Run workflow"(main).
- 날마다 21:17 UTC 같은 작업이 계획만 하고, 계획이 비어 있지 않으면 실패해 #alerts 에 알린다(표류 또는 수렴 못 한 적용).
  대시보드에서 고친 것은 되돌릴 PR 이나 다시 적용으로 맞춘다.
- 자격: 역할 `perfectory-ci-cloudflare`(OIDC, 환경 `cloudflare-prod`), 환경 비밀 `PERFECTORY_CI_EDGE_APPLY_TOKEN`·
  `PERFECTORY_CI_TOFU_STATE_TOKEN_ID`·`PERFECTORY_CI_TOFU_STATE_TOKEN`·`CLOUDFLARE_ACCOUNT_ID`. 하나라도 없으면 이름을 대고 실패한다.
- 상태: 같은 버킷의 `identity-edge/`·`shape-ledger/`·`lakehouse-bucket/`·`cdn/`, KMS 키 `alias/perfectory-edge-state`(ap-northeast-2)로 암호화. 손으로 풀 때는 SSO 관리자가
  같은 스크립트로 계획한다(`AWS_PROFILE=perfectory-platform-prod-admin` 과 위 비밀을 환경에 두고 `aws-stack.py plan cdn --no-lock`).
- **남은 잠금**: 주인이 `runner@…` 이고 이 워크플로의 다른 실행이 진행 중이 아니면 스크립트가 풀고 로그에 남긴다
  (`released the state lock <id>`). 노트북 적용이 쥔 잠금은 그대로 실패다: 그 적용이 끝났는지 보고 SSO 로 `tofu force-unlock`.
- **메모리**: 적용마다 `memory peak <MiB> MiB (the largest process)`. 종료 137 은 `killed (exit 137, SIGKILL), most likely out of memory`.

## 레이크하우스 버킷의 생명주기 (루트 ADR-0634 덧붙임)

위 CI 의 `lakehouse-bucket` 작업이 `infra/lakehouse-bucket/main.tf` 를 적용한다. 버킷 `foundation-platform-lakehouse-prod` 를 한 번
들여오고(만들거나 지우지 않는다), 생명주기 목록 전체를 `config/lakehouse-bucket.contract.json` 에서 쓴다. 목록에 없는 규칙은 다음 적용에서
없어진다.

- **규칙을 더하거나 빼기:** 계약을 고치는 PR 하나. 영역 이동의 옛 접두는 `scripts/ops/r2_move.py expire`·`expired --remove-empty-rules`
  가 계약을 고친다. 대시보드·API·wrangler 로 목록을 쓰지 않는다(semgrep `one-writer-of-the-lakehouse-lifecycle`).
- **지켜지는 것:** 삭제 규칙은 지키는 저장소(Bronze·표·증거·사진과 문서의 원본)에 닿지 않고, 이름 계약의 `expiry_days` 를 가진 영역은 그
  규칙을 갖는다(`test_lakehouse_bucket_contract.py`).
- **확인(읽기만):** 계정 토큰으로 `GET /accounts/<id>/r2/buckets/foundation-platform-lakehouse-prod/lifecycle` 의 규칙 id 가 계약의
  순서 그대로다.

## 서울 앞문 (CloudFront, 루트 ADR-0461)

[루트 ADR-0461](../../../../docs/adr/0461-korean-visitors-enter-through-a-cloudfront-front-door-in-seoul-in-a-separate-aws-account-applied-by-the-host.md).

`cloudflare-apply.yml` 의 `cdn` 작업이 `infra/cdn/main.tf` 를 적용한다(위). 정본은 `config/cdn-front-door.contract.json`.
지금(2026-11-10) 문 셋 `tiles`·`catalog`·`web_preview` 가 모두 `answered_by: cloudfront` 다. 전달 경로·압축·캐시 수명의
모양은 [전달 계층](../../../../docs/architecture/edge-delivery.md).

- **성공**: 작업 요약에 계획의 이름(값 없음)과 `aws-stack: cdn applied`. 배포 이름은 출력에만 있고 공개 로그에는 없다.
- **전환**: 계약의 문 `answered_by` 를 `cloudfront` 로 바꾸는 PR 하나(문 하나씩). Worker 배포가 공개 이름을 Worker 도메인에서 빼고, 이 적용이
  DNS-only CNAME 을 만든다.
- **되돌리기**: 그 줄을 `cloudflare` 로 되돌리는 PR. 급하면 Cloudflare 대시보드 → Workers → 그 Worker → Settings → Domains & Routes →
  Add → Custom domain 에 공개 이름(예: `tiles.perfectory.io`) — 기존 CNAME 을 덮고 1분 안에 Cloudflare 가 다시 답한다. 그 뒤 계약도
  되돌린다(안 그러면 다음 적용이 CNAME 을 다시 만든다).
- **실측**(읽기만, 노트북):
  `python platforms/foundation-platform/scripts/ops/korea-edge-measure.py --sample <샘플.json> --cloudfront tiles=<배포이름> --cloudfront catalog=<배포이름> --globalping 12`
  샘플은 저장소 밖 로컬 파일(`{"tiles": ["/<source>/<z>/<x>/<y>"], "catalog": ["/parcels/by-pnu/<pnu>"]}`). 전환된 문은
  `--cloudfront` 가 필요 없다.
- **캐시 수명**: 불변 URL(`immutable`)은 1년, 매니페스트·색인(`no-cache`)은 매번, 같은 주소의 답이 바뀌는 by-PNU 문서·패치 타일은
  브라우저 1시간·CloudFront `s-maxage=60`(루트 ADR-0470, 가드 `orchestration/tests/test_cdn_shared_cache_lifetime.py`). 무효화는 쓰지
  않는다. 발행 직후 문 뒤의 옛 답은 최대 약 2분(CloudFront 60 s + Worker 매니페스트 60 s).
- **사진 변환**(`infra/cdn/photos.tf`, 루트 ADR-0634): 같은 적용이 존의 이미지 변환을 켜고, 변환이 읽을 원천을 사진 호스트 둘로 좁히고,
  WAF 사용자 규칙 하나로 `/cdn-cgi/image/` 를 계약 `parcel_media.display` 의 옵션 접두사만 지나게 한다. 폭·형식은 계약에서 읽고, 바뀌면
  다음 release 의 적용이 맞춘다. 확인(읽기만): 저장된 사진 하나의 해시로
  `curl -s -o /dev/null -w '%{http_code} %{content_type}\n' https://catalog.perfectory.io/cdn-cgi/image/width=400,fit=scale-down,format=webp/media/display/sha256/<해시>.jpg`
  는 `200 image/webp`, 폭을 `401` 로 바꾸면 `403`(규칙)이다. 값은 계정의 Images 사용량에 보이고, 예산 알림은 대시보드 설정 하나다(ADR-0634).
- **사진의 형식은 URL 이 정한다**: Cloudflare 는 `format=webp|avif` 를 요청의 `Accept` 가 허락할 때만 그 형식으로 낸다. 앞문의 캐시 키에는
  `Accept` 가 없으므로 `/cdn-cgi/image/*` 는 고정 `Accept`(계약 `parcel_media.display.formats`, `photos.tf` `photo_accept`)를 단 두 번째
  원천으로 간다(catalog 문만). 확인(읽기만, 헤더 없이): 앞문 `https://catalog.perfectory.io/cdn-cgi/image/width=400,fit=scale-down,format=webp/media/display/sha256/<해시>.jpg`
  는 `image/webp`, 같은 URL 의 `format=avif` 는 `image/avif` 다(2026-12-02 이 동작 전에는 둘 다 `image/jpeg`).
- **압축 확인은 `Accept-Encoding` 을 붙여서**: `curl -s -o /dev/null -D - -H 'Accept-Encoding: br, gzip' https://tiles.perfectory.io/<타일>`
  을 두 번(Miss → Hit), 둘 다 `Content-Encoding: br|gzip` 이어야 한다. 헤더 없이 보낸 `curl` 은 압축을 원하지 않는다는 뜻이라 identity
  로 답하는 것이 옳다(2026-11-09 의 "압축 없음 539,454 B" 오판, ADR-0470 Context).
- **비용 알림**: 예산 `perfectory-cdn-free-tier` 가 실제 지출 $0.01 을 넘으면 경보 주제 `perfectory-platform-alarms` 로 Slack #alerts 에 온다. 오면 콘솔 Billing → Bills 에서 서비스별로 본다.
