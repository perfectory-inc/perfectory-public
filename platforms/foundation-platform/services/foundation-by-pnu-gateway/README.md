---
status: current
owner: foundation-platform
doc_type: README
last_reviewed: 2026-11-11
---

# Foundation By-PNU Gateway

비공개 lakehouse R2의 미리 구운 by-PNU 문서(필지 상세, 건물·층·호)를 서빙하는 Cloudflare module
Worker다. 브라우저는 PNU만 알고, 현재 서빙 세대는 R2 의 serving manifest 가 고정한다.

**한 소스, 두 레인**: 필지 Worker(`foundation-parcel-gateway`, `/v1/parcels/`·`/media/`)와
건물 Worker(`foundation-building-gateway`, `/v1/buildings/`)는 이 소스 하나를 레인만 바꿔 묶는다.
공개 주소는 `api.perfectory.io` 하나(서울 CloudFront 앞문)이고, CloudFront 가 경로를 그대로 넘기며 각 Worker 는
자기 문의 원점 이름(`catalog-origin.perfectory.io` 등)으로만 답한다(`config/cdn-front-door.contract.json`).
레인은 묶을 때 정해진다(`src/lane.ts`, Wrangler 의 `define`). 배포는 레인의 설정 파일로 한다:
`wrangler deploy -c wrangler.parcel.jsonc` / `-c wrangler.building.jsonc`. 시험은 레인마다 따로 돈다
(`vitest.config.ts` 의 두 project; `parcel-*.test.ts` 가 필지 레인). 레인의 차이는 코드가 아니라 계약
블록(`parcel_by_pnu_gateway`, `building_by_pnu_gateway`)에만 있다.

## S3 옆의 함수

같은 소스가 AWS Lambda 함수 하나로도 묶인다(`src/function.ts`, `infra/aws/by-pnu-function.tf`). 굽기가 문서를 쓰는 S3(계약
`collect.work_store`)와 같은 리전에 있고, 서울 CloudFront 가 서명해서 묻는다. 답은 세 레인의 Worker 와 같다
(`test/parcel-function.test.ts` 가 머리글까지 견준다). 다른 것은 셋이다.

- 읽는 곳이 R2 바인딩이 아니라 S3 이고, 엣지 캐시 대신 인스턴스마다 작은 사본을 둔다.
- 닫힘 파일이 없으면 아무 문서도 내지 않는다(503, 계약 `public_closing.file_required_binding`). 닫기 레인이 닫은 것이 없을 때도
  파일을 쓴다.
- `/media/` 와 Worker 버전 머리글은 없다. 방문자 수는 앞문이 센다.

`pnpm run build:function` 이 `dist/index.mjs` 하나로 묶는다. 커밋하지 않는다: 플랫폼 스택을 계획하거나 적용하는 작업이 먼저 묶고
(`.github/actions/by-pnu-function`), OpenTofu 가 그것을 싼다.

## 계약과 응답

[`r2-connections.contract.json`](../../config/r2-connections.contract.json)의
`building_by_pnu_gateway`가 Worker/binding 이름, bucket 연결, 요청 경로 prefix, 키 root·세대
디렉터리·PNU pattern·suffix, manifest 주소, CORS 문법, content type과 cache 정책의 유일한
정의다. `wrangler.building.jsonc`·`wrangler.parcel.jsonc`는 `config:render`가 레인마다 만드는 투영이므로 직접 고치지 않는다.

- 허용: `GET`, `HEAD`, `OPTIONS`와 정확한 `/v1/buildings/by-pnu/{pnu}` (PNU 19자리, 11번째
  자리는 대장 구분 `[1289]`)
- 묶음 전용(계약 `pack_only`): 모든 레인은 manifest 의 `section_packs` 로만 답한다. 묶음 굽기는
  PNU 마다의 객체를 더 쓰지 않으므로 객체는 굽기 뒤 옛 문서이고, Worker 는 객체를 읽지 않는다 — 묶음 없는
  manifest 는 503 이다. 되돌리기는 이전 묶음 상태를 manifest 로 다시 발행하는 것이다([되돌리기](#되돌리기)). 객체는 R2 에 그대로 남는다: 지우는 것은 이 전환 배포 30일 뒤 이후의 소유자
  결정이다(append-only). 계약이 `pack_only: true` 가 아닌 레인으로는 Worker 가 시작하지 않는다.
- manifest(`serving/buildings/by-pnu/manifest.json`) 해석 결과는 엣지에 `manifest_edge_cache_seconds` 동안
  캐시된다. 패치 수는 계약의 고정 상한 `manifest_patch_ceiling` 까지 읽는다 — 조정값 `max_patches`·
  `pnu_prefix_length` 는 발행 명령이 새 manifest 를 쓸 때만 본다.
- `GET /v1/buildings/by-pnu/_capabilities` 는 이 Worker 가 읽는 manifest 스키마·팩 형식·문서 판을 낸다. 발행 명령은 첫 v2
  manifest 를 쓰기 전에 이것을 확인한다 — 게이트웨이를 먼저 배포한다.
- **지금 나가 있는 판**(계약 `serving_edition`, `../edge-worker/edition.ts`): R2 의 파일 하나가 레인마다 목록의 자리를 적는다. 요청
  하나는 판 하나를 골라 필지 레인의 `places` 까지 끝까지 그 판으로 답하고, 판의 이름을 `Foundation-Parcel-Edition` 헤더와 `ETag` 앞에
  적는다. 파일은 60초에 한 번 묻고, 그동안에도 마지막으로 읽은 판으로 답을 찾아 둔다. 파일이나 그 안의 레인 줄이 없으면 위
  manifest 자리를 읽고, 파일을 읽지 못하면 마지막으로 읽은 판이 남는다. 같은 파일을 필지 Worker 가 `GET /v1/parcels/edition` 으로
  내준다(없으면 404, 읽지 못하면 503). 판의 목록은 제 폴더(`editions/<장소 등록부 스냅숏>/manifest.json`)에 `before-change.json` 을
  함께 둔다. 굽기는 제 Gold 가 읽은 장소 등록부로 판을 정한다: 나가 있는 판이면 그 목록을 제자리에서 갈아 끼우고, 새 판이면
  나가 있는 목록에서 시작한 새 목록에 바뀐 것만 더 적는다. 어느 판도 적지 않은 목록은 `retire-…` 가 지운다.
- **지금 싣지 않는 것**(계약 `public_closing`, `src/closed.ts`): 닫힌 파일·문서·레인을 R2 의 비공개 파일 하나에서 읽는다. 쓰는 것은
  닫기 레인(`close-public`)뿐이고 정본은 `silver.public_closing` 이다. 닫힌 문서와 레인은 403, 파일은 404 이고 사본을 두지 않는다. 사건 때문에 닫힌
  자리는 목록의 `section_packs.closed_revision` 이 그 사건을 닫은 판에 닿으면 저절로 열린다: 굽기가 그 사건이 빠진 표로 구웠다는 뜻이다.
- 번호가 통째로 바뀐 동(`src/renumbered.ts`): 물은 번호의 문서가 없으면 그 동의 다른 번호로 구운 문서를 준다. 동의 다른 번호는
  장소 API 의 `/v1/regions:lookup` 이 공식 1:1 변경에서만 답하고 엣지가 하루 둔다. 뒤 9자리는 그대로다. 다른 동의 묶음은 이름이
  맞아도 답이 되지 않는다(`pack_of_another_dong` 기록). 번호로 담긴 묶음(형식 1)에만 쓰고, 그 형식과 함께 지운다.
- 묶음 형식 둘을 읽고, 어느 것인지는 목록(`section_packs.format_version`)이 말한다. 형식 2 는 장소 번호로 담긴 묶음이다: 물은 번호의
  장소를 필지 레인의 `places` 색인에서 찾고 그 장소의 문서를 준다. 형식 1(`PNU_KEYED_FORMAT`)은 번호로 담긴 묶음이고, 그것을
  적은 목록이 없어지면 `test/pnu-keyed.test.ts` 와 함께 지운다.
- 공개된 판이 이 Worker 가 읽지 않는 묶음 형식이나 문서 판이면 바로 앞 상태(`manifest-history/before-change.json`)를 내보낸다.
  장소로 담긴 레인도 필지 레인의 목록에 `places` 가 생기기 전에는 그렇게 한다.
  공개가 먼저, Worker 가 다음이다. 거꾸로 올리면(자료보다 Worker 가 먼저) 배포 확인이 되돌린다: 엣지 탐침이 이 Worker 의
  레인을 모두 묻고, 하나라도 manifest 를 읽지 못하면 실패한다. 한 번도 공개되지 않은 레인만 `manifest-absent` 로 지나간다.
- 묶음 파일(`src/packs.ts`): v2 manifest 에 `section_packs` 블록(자체 schema 3)이 있으면
  객체 대신 묶음으로 서빙한다. 건물 레인의 항목은 `documents` 하나이고(계약 `section_packs.sections`), 한 PNU 의
  항목은 문서 바이트를 gzip 한 덩어리다. Worker 는 법정동 묶음의 머리에서 이분 탐색해 그 덩어리를
  풀지도 파싱하지도 않고 `Content-Encoding: gzip` 으로 낸다(gzip 을 받지 않는 클라이언트에게만 풀어 준다). 그래서
  CPU 는 저장된 바이트를 내주는 일뿐이다 — 2026-10-05 계정이 Workers Free(요청당 10ms)이던 때 항목을 Worker 가 합치던 방식은 오류
  1102(503)를 냈다. gzip 여부는 엣지가 바꿔 쓴 `Accept-Encoding` 이 아니라 클라이언트 원래 값
  (`cf.clientAcceptEncoding`)으로 정한다. `ETag` 는 묶음의 R2 `etag` 와 덩어리 위치이고, 푼 답은 다른 표현이라
  `-identity` 를 붙인 다른 태그다. CPU 한도는 계약 `cpu_limit_ms` 를 `limits.cpu_ms` 로 투영한다(Workers Paid). 배치는 계약 `placement`(버킷 옆 Tokyo)를
  운영과 미리보기 둘 다에 투영한다. 패치는 `patch_floor` 위의 것 중
  법정동이 목록에 있는 것만 읽는다. 툼스톤은 typed 404, 없으면 404, 목록의 묶음이 없거나 형식이 어긋나면 503 이다.
  `_capabilities` 는 `[2, 3, 4]`(뒤의 둘은 계약 `manifest_section_packs_schema_version`·
  `manifest_section_packs_parted_schema_version`).
  - 조각(계약 `by_pnu_section_packs.parts`): schema 4 블록의 항목은 `parts: {key, sha256,
    parted_units}` 로 그 세대의 조각 목록 객체(`{root}/{항목}/g{n}/parts.json`)를 가리킨다. Worker 는 그 객체를
    isolate 마다 한 번 읽어 sha256·스키마·항목·세대·해시·조각 수(2 이상)를 확인하고 메모리에 둔다(몇 개까지).
    어긋나거나 없으면 503 이다. PNU 의 단위는 법정동, 또는 목록이 K > 1 이라 하면 `{법정동}-{fnv1a32(PNU) mod K}` 이고,
    기본 묶음과 그 세대의 패치 묶음이 같은 단위를 쓴다. schema 3 블록은 `parts` 를 가질 수 없고, schema 4 블록은
    하나는 가져야 한다. 미리보기(`?packs=g{n}`)는 manifest 블록이 없으니 관례 키의 목록을 읽고, 없으면 조각 없는
    세대로 읽는다. 목록 읽기는 미리보기 `Server-Timing` 에 `parts-{항목};dur=…;desc="{r2|memory|absent} gets=…"` 로
    따로 적는다(`r2` 의 gets 는 묶음 읽기만 센다).
  - 읽기(계약 `by_pnu_section_packs.read_path`): 범위 없는 GET 하나가 머리를 찾는다. 묶음이 `whole_pack_max_bytes`
    이하면 그 GET 으로 통째 읽고 문서도 그 바이트에서 꺼낸다(R2 한 번). 크면 머리까지만 읽고 끊은 뒤 문서를
    범위 읽기로 꺼내고, 답의 `etag` 가 머리의 것과 다르면 합치지 않는다(조건 `onlyIf` 는 보내지 않는다: 키가
    create-only 라 아무것도 가르지 않으면서 CPU 를 썼다). R2 가 범위를 잘라 주기를 기대하지 않는다.
  - 묶음 사본은 isolate 메모리(바이트 예산 LRU)에만 둔다. 엣지 캐시에는 두지 않는다: Worker 를 버킷
    옆에 두면(계약 `placement`) 한 번 읽힌 묶음의 R2 읽기가 엣지 조회만큼 싸고, 사본 쓰기가 나머지 읽기보다 CPU 를
    더 썼다.
  - PNU 마다의 엣지 응답 사본: 한 번 답한 문서의 덩어리를 묶음 계획의 지문(`plan.fingerprint`) 아래
    합성 주소에 둔다. 같은 서빙 상태에서 그 PNU 를 다시 읽으면 캐시 조회 하나로 답한다. 툼스톤과 부재는 두지 않는다. 새 세대나 패치가 발행되면 지문이 바뀌어 옛 사본을 쓰지 않는다.
  - R2 일시 오류는 `r2_attempts` 번까지, `r2_deadline_ms` 안에서 전체 지터 백오프로 다시 묻는다. 시도 하나는
    `r2_attempt_timeout_ms` 를 넘기면 버리고 다시 묻는다(멈춘 읽기 하나가 기한을 다 쓰지 않게). 형식 불일치는
    다시 묻지 않는다. 다시 물을 때와 503 마다 구조화된 로그(`pack_read_retry`, `pack_outage`: 항목·키·단계·오류
    종류·경과)를 남긴다.
  - 미리보기 버전은 `Server-Timing` 을 낸다: `outcome`, `r2;dur=…;desc="gets=… retries=…"`, 항목마다
    `pack-{항목};dur=…;desc="{memory|edge|r2}-{whole|head}[+range]"`, `total`.
    묶음 경로를 끄던 `*_PACK_SERVING` 바인딩은 은퇴했다 — 끌 객체 경로가 없다.
  `?packs=g{n}` 은 미리보기 Worker(바인딩 `FOUNDATION_PLATFORM_BUILDING_PACK_PREVIEW=true`, 계약
  `section_packs.preview_worker`, `wrangler.<레인>.jsonc` 의 `env.preview`)에서만 미발행 세대를 서빙하고, 운영 경로에서는
  manifest 가 그 세대를 가리킬 때만 답한다(전환 관문).
- **manifest 를 신뢰할 수 없으면 503** (부재·비파싱·다른 unit/schema/세대 0): 포인터 장애는
  레인 전체의 장애다. R2 읽기 실패도 503이며 `no-store`로 캐시되지 않는다. manifest 읽기도 묶음 읽기와
  같은 재시도·기한(`read_path.r2_attempts`, `r2_deadline_ms`)을 한 요청 안에서 함께 쓴다.
- 모든 503 은 원인을 `Foundation-Outage`(계약 `read_path.outage_header`)에 적는다: `manifest-unavailable`,
  `manifest-invalid`, `no-section-packs`, `r2-unavailable`, `pack-inconsistent`, `edition-unavailable`, `unexpected`. 감시와 카나리아는
  실패를 `http-503:<원인>` 으로 기록한다(2026-10-18 감시의 503 한 건은 원인이 남지 않았다).
- 다시 짓는 동안 닫은 레인은 `lane.ts` 의 `PAUSED` 에 적힌 묶음 번호까지 403 에 `Foundation-Outage: paused`, `no-store` 로 답하고, 그다음 번호로 통째로 구운 것부터 바로 낸다. 404 는 "없음"이라는 뜻이라 쓰지 않는다.
- 모든 답은 자기를 만든 버전 id 를 계약 `version_header`(`Foundation-Worker-Version`)에 적는다. 값은 버전
  메타데이터 바인딩(`version_metadata_binding`)에서 오고, 카나리아 단계가 고정 읽기의 도달을 이것으로 센다.
- PNU 부재(툼스톤 포함)는 CORS 헤더를 포함한 404 `public, max-age=60`이다. "없음"도 서빙 상태의 답이라 공유 캐시가 문서를 두는 만큼(manifest 캐시와 같은 1분) 둔다. 웹은 이를 `BuildingNotServedError`로 구분한다.
- 거부: query, 원시 객체 키, 다른 prefix, traversal, 비정규 PNU는 404; 다른 method는 405;
  미허용 Origin은 403
- 캐시: 문서 응답은 `public, max-age=3600, s-maxage=60`(공유 캐시 — 서울 앞문 CloudFront — 는 manifest 캐시와 같은 1분). 개별 PNU 응답의 엣지 캐시 키에 서빙 상태의 지문(묶음 계획의 지문)이
  들어가므로, 새 패치나 새 기본 세대가 발행되면 엣지는 옛 응답을 즉시 쓰지 않는다(manifest 캐시 1분 이내).
  **브라우저는 다르다**: 같은 URL 의 응답을 `max-age`(계약의 `cache_control`) 동안 다시 묻지 않고 쓸 수 있다.
- 조건부 요청: 묶음 덩어리의 ETag 와 `If-None-Match` 를 약하게 비교해 일치하면 304. 툼스톤은 typed 404 이고
  조건부 헤더로 삭제된 PNU 의 304 를 받아 낼 수 없다.
- 권한: R2 binding 하나의 `get`만 타입에 노출; list/write와 S3 자격증명 없음

## 로컬 검증

Node와 pnpm 버전은 `package.json`의 `engines`와 `packageManager`를 따른다.

```bash
corepack pnpm@12.21.0 install --frozen-lockfile
corepack pnpm@12.21.0 run config:check
corepack pnpm@12.21.0 run typecheck
corepack pnpm@12.21.0 test
corepack pnpm@12.21.0 run build:check
```

## Cloudflare 운영 연결

1. **R2 > Overview > foundation-platform-lakehouse-prod > Settings**에서 Public Access가 꺼져
   있음을 확인한다. R2 custom domain은 연결하지 않는다.
2. **Workers & Pages > Create application > Create Worker**에서 계약 이름의 Worker를 만든다.
3. Worker **Settings > Bindings > Add > R2 bucket**에서 계약 이름의 binding 하나를 기존
   lakehouse bucket에 연결한다.
4. CORS 허용 origin 은 계약 `config/r2-connections.contract.json` 의 `browser_origins` 한 목록이고, 생성 구성의 `vars` 로 배포가 넣는다(손 설정·`keep_vars` 없음).
5. zone **Rules > Settings > URL Normalization**에서 RFC-3986 incoming normalization을 켠다.
6. 사용자 도메인은 대시보드에서 붙이지 않는다. 생성 구성의 `routes` 가 앞문 `buildings` 문의 원점 이름을
   Custom Domain 으로 붙인다. Worker가 origin이 되는 Custom Domain이며 R2 bucket custom domain과 다르다.
   Cache API가 `workers.dev`에서 보장되지 않으므로 생성 구성은 `workers_dev: false`로 그
   경로를 닫는다.
7. 배포 전에 `show-building-by-pnu-serving-state`로 묶음 세대가 실제로 구워져 있고 manifest 가 그
   세대를 가리키는지 확인한다 — manifest 가 없으면 Worker는 설계대로 503만 낸다.

배포와 Dashboard 변경은 이 코드 작업의 범위 밖이다. 연결이 끝난 뒤의 코드 배포는 main 의 릴리스 빌드가
끝나면 `cloudflare-apply` 워크플로가 레인마다 미리보기 → 운영 순서로 한다.

## 되돌리기

`rollback-<레인>-by-pnu-section-packs`(발행자 `foundation-outbox-publisher` 의 명령)는 잘못 발행된 묶음을
되돌릴 때 **사람이** 쓰는 사고 대응 명령이다. 일정과 레인은 이것을 부르지 않는다. manifest 만 바꾸고 묶음은
건드리지 않으며, 바꾸기 전 manifest 는 이력에 남는다. 모든 레인에 있다(`rollback-parcel-by-pnu-section-packs` 등).

환경 변수의 앞자리 `P` 는 레인마다 다르다: 필지는 `FOUNDATION_PLATFORM_PARCEL_BY_PNU_SERVING`, 건물은
`FOUNDATION_PLATFORM_BUILDING_BY_PNU_SERVING`.

| 변수 | 값 |
| --- | --- |
| `P_CONFIRM_PUBLISH` | `true`. 없으면 거절한다 |
| `P_OUTPUT_STORAGE_DRIVER` | `s3`. 비우면 `local` 이고, 그때는 `P_OUTPUT_ROOT` 폴더가 저장소다 |
| `P_ROLLBACK_TO_PREVIOUS_PACK_STATE` | `true`: 이력에서 바로 앞 묶음 상태를 찾는다 |
| `P_ROLLBACK_TO_MANIFEST_KEY` | 위 대신, 돌아갈 이력 키를 직접 적는다 |
| `P_ROLLBACK_RELEASE` | 위 둘 대신 `true`: 되돌린 레인의 고정을 푼다. 셋 중 하나만 준다 |
| `P_ROLLBACK_REASON` | 까닭. 고정 표시에 그대로 남는다. 없으면 거절한다 |
| `P_ROLLBACK_DRY_RUN` | `true`: 검사하고 무엇이 바뀔지만 출력한다 |

AWS 에서는 운영 확인의 `launch-run` 이 이 명령의 문이다. 굽기 레인마다 `<레인 id>_rollback` 작업이 있고
(`orchestration/foundation_dagster/by_pnu_rollback.py`), 센서와 일정은 이 작업을 부를 수 없다. 그 레인의 역할과 자리(pool)로
돌아서, 같은 레인의 굽기가 도는 동안에는 기다린다.

1. 무엇이 바뀔지만 본다: `{"lane": "by_pnu_parcel_bake", "job": "rollback", "to": "previous", "reason": "…"}`.
   실행 로그의 `"rollback":` 줄에 지금 서빙하는 상태(`served`), 돌아갈 상태(`back`)와 그 이력 키(`rollback_to`)가 있다.
2. 되돌린다: 같은 인자에 `"to"` 를 그 이력 키로, `"dry_run": false` 를 더한다. `previous` 로는 쓰지 않는다. 그 사이
   다른 발행이 manifest 를 바꿨으면 쓰지 않고 거절한다.
3. 1 을 다시 돌려 `served` 가 바뀌었는지 본다.
4. 잘못을 고친 뒤 푼다: `{"lane": "by_pnu_parcel_bake", "job": "rollback", "to": "release", "dry_run": false, "reason": "…"}`.
   15분 안에 다음 굽기가 스스로 돈다. 그 사이 Gold 가 되돌아간 스냅숏을 지웠으면 바뀐 것을 셀 수 없어 굽기가
   `no_comparison_snapshot` 으로 멈추고, 그때는 까닭을 단 전체 굽기를 사람이 띄운다.

**되돌린 레인은 고정된다.** 되돌린 manifest 에 `hold`(까닭 `reason`, 시각 `since`)가 함께 쓰이고, 푸는 명령만 그것을 뗀다.
굽기는 까닭을 말하며 멈춤(`held`)으로 끝나고, 풀 때까지 스스로 다시 돌지 않는다(되돌린 직후 한 번, 그 뒤 입력이 바뀐 때마다
한 번 돌아 멈춤만 적는다). 푼 뒤의 굽기는 Gold 를 manifest 와 견주므로 그 사이 바뀐 것이 빠지지 않는다. 굽는 도중에
되돌렸으면 늦게 쓰는 쪽이 진다(manifest 는 읽은 판 위에만 쓰인다). 하루가 지나면 "입력보다 늦음" 경보가 되돌리기로
고정됐다고 한 번 알린다. 센서를 손으로 멈추지 않는다.

되돌린 뒤 엣지는 manifest 사본이 사는 60초 안에 새 상태로 넘어간다. 답의 엣지 사본은 세대와 패치 번호 모두로 이름이 달라 옛 답과
섞이지 않고, 새 굽기는 묶음이 있는 가장 높은 번호 다음을 쓰므로 물린 번호를 다시 쓰지 않는다. 이미 받은 브라우저는
`max-age`(1시간)까지 옛 답을 쓸 수 있다.

되돌리는 것은 지금 나가 있는 판의 목록 하나다. 판을 바꾼 것이 잘못이면 레인을 하나씩 되돌리지 않고 판을 앞 판으로 되돌린다:
문서만 앞 판으로 가면 검색과 지도의 번호와 어긋난다. 판 파일도 필지 레인의 같은 작업이 쓴다.

1. 앞 판의 이름을 본다: `{"lane": "by_pnu_parcel_bake", "job": "rollback", "to": "previous_edition", "reason": "…"}`.
   실행 로그의 `it would be:` 줄에 바뀔 판 파일이 그대로 있고, 그 `edition` 이 앞 판의 이름이다.
2. 되돌린다: 같은 인자에 `"to"` 를 그 이름으로, `"dry_run": false` 를 더한다. 자료 API 가 앞 판을 여는 동안(길면 25분)
   기다렸다가 문서·검색·지도가 함께 돌아간다. 하나라도 준비되지 않으면 아무것도 바뀌지 않는다. 레인은 그 뒤 멈춤(`held`)으로
   끝나고, 하루가 지나면 같은 경보가 한 번 알린다. 그동안의 굽기는 물린 판에만 쌓이므로 보이는 문서는 멈춰 있다.
3. 잘못을 고친 뒤 푼다: `"to": "release_edition", "dry_run": false`. 레인이 15분 안에 물린 판을 처음부터 다시 견주고, 맞으면
   스스로 그 판으로 바꾼다. 풀지 않아도 장소 등록부의 다음 판은 스스로 나간다.

판 파일이 아직 없으면 모든 목록은 늘 있던 자리에 있다. 첫 파일은 `"to": "first_edition"` 으로 같은 두 걸음에 한 번 쓴다. 두 걸음
모두 판을 바꿀 때 물을 곳(문서 목록, 자료 API 의 파일과 작업, 지도의 타일)에 이 레인이 닿는지 먼저 보고 로그에 적는다. 하나라도
닿지 않으면 쓰지 않는다.

팩 형식이나 문서 판이 바뀌는 자리를 넘어 되돌릴 때는 운영 Worker 에게 그것을 읽는지 먼저 묻는다(능력 답의
`pack_format_versions`·`document_schema_versions`). `previous` 는 Worker 가 읽는 상태를 고르고, 하나도 없으면 까닭을 말하며
거절한다: 그때는 그것을 읽는 Worker 를 먼저 올린다. 되돌리기는 물린 상태를 `before-change.json` 에 남기지 않는다: 고정된
동안 새 형식의 Worker 를 올리면 물린 문서가 다시 나가는 대신 배포 확인이 실패하고 앞 버전으로 돌아간다. `served` 와 `back` 의 `pack_format` 이 두 형식을 보여 준다.

갈아 끼운 세대가 정리 기간을 넘겨 지워졌으면 거절한다: 그때는 Gold 에서 다시 굽는다. R2 에 쓸 자격과 카탈로그
접속(스냅숏 고정)이 있는 곳에서 돌려야 한다. AWS 에서는 그 자격을 굽기 레인의 역할만 발급받는다.

## 어느 파일을 내주는가

`media/display/` 의 그림은 `src/originals.json` 에 없으면 내준다. 서류(PDF·HWP·HWPX)는 거꾸로 `src/documents.json` 에 있는 것만
내준다. 아무도 적지 않은 서류는 새로 들어와도 닫혀 있다. 지금 적힌 것은 산업단지 고시에서 떼어 낸 쪽이다. 새로 떼어 낸 쪽은
`industrial_complex_edge_export` 를 돌리기 전에 여기에 더한다.

## 서류 파일 하나 내리기

1. 신고를 받은 사람은 그 파일의 주소(`https://api.perfectory.io/media/display/sha256/<해시>.pdf`)를 main 에 올릴 수 있는 개발자에게 준다. 커밋 글과 이슈에는 주소를 적지 않는다.
2. 개발자는 `printf %s <해시> | sha256sum | cut -c1-12` 의 값을 `src/originals.json` 의 `files` 에 정렬한 자리에 한 줄 더해 main 에 올린다.
3. `cloudflare-apply` 가 초록이 되면(앞문의 사본도 이때 비운다) `curl -s -o /dev/null -w "%{http_code}" <주소>` 가 `404` 인지 본다. `200` 이면 아직 내려가지 않은 것이다.
4. 문서에는 그 파일의 이름이 다음에 지을 때 빠진다. 목록이 바뀌면 `gold_court_auction_versions_build`·`gold_public_auction_versions_build`·`industrial_complex_edge_export` 의 코드 판이 바뀌므로, 셋을 승인된 실행으로 다시 돌리고 경매·공매는 이어서 굽는다. 그 전까지는 문서의 링크가 `404` 로 열린다.

## Gold와 웹 계약 검증

Gold 는 AWS 판 표 `gold.building_profile`(`gold_building_profile_versions_build`)이다.
다섯 Silver 원천의 판을 고정하고 자연키를 검증해 장소마다 건물·층·호를 묶는다.

Foundation 디렉터리에서 기존 Python CI 스위트로 순수 계약을 검증한다. `cargo xtask verify
foundation`의 `scripts/lakehouse/tests` 디렉터리 커버리지는 필지와 건물 검사를 함께
발견한다. 별도의 Java·PySpark CI 환경은 추가하지 않는다.

```bash
python3 -m unittest discover -s scripts/lakehouse/tests -p 'test_building_panel*.py'
```

실제 Spark 컨테이너 검증은 개발 산출물로 실행하고 측정 결과를 PR에 기록한다. 합성
Silver 입력으로 셔플 순서·내용 지문·중복 거부·미연결 호를 검사한 결과가
`scripts/lakehouse/tests/fixtures/building_panel_gold_row.json`이다. Rust 문서 조립 검사도 같은 Gold 행을
읽어 Catalog UUID 함수와 공개 DTO 일치를 검증한다. 운영 데이터의 읽기·굽기와 이
합성 식별자 검증은 구분해 보고한다.

웹의 `NEXT_PUBLIC_BUILDING_EDGE_BASE_URL` 기본값은 계약의 공개 호스트이며,
`building-edge.ts`가 문서 버전과 요청 PNU를 검사한다. 건물 패널은 같은 문서의 호를
펼치며, 미연결 호는 별도로 표시한다. 층수 미기재는 `null`을 유지한다.
