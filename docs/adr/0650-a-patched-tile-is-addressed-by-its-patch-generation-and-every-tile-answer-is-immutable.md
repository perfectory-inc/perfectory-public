# ADR 0650: 패치 타일은 패치 세대로 주소를 갖고, 모든 타일 답은 불변이다 — 패치 발행은 Catalog 사실, runtime manifest 가 고른다

- Status: Accepted
- Date: 2026-12-15
- Supersedes in part: [ADR-0323](./0323-parcel-tiles-patch-only-the-tiles-changed-parcels-touch.md) §5(R2 manifest 하나만 가변)·§6(같은 URL, `max-age=3600`)
- Related: [ADR-0470](./0470-a-mutable-answer-stays-in-a-shared-cache-only-as-long-as-its-worker-holds-the-manifest-and-the-catalog-door-moves-to-seoul.md)(바뀌는 답의 공유 캐시 수명),
  [ADR-0154](./0154-building-pack-read-path-is-placed-beside-the-bucket.md) 2026-12-12 덧붙임(W139c, 패치 manifest 엣지 캐시),
  [ADR-0254](./0254-the-runtime-manifest-is-an-r2-object-the-tile-edge-serves.md)(runtime manifest 공개 이벤트·R2 사본),
  [ADR-0649](./0649-load-tests-are-code-run-from-aws-seoul-through-the-check-path-with-scenarios-and-slos-declared-once.md)(부하 시험)

## Context

패치 대상 unit(계약 `vector_tile_gateway.patches.units`: 필지·용도지역)의 타일은 ADR-0323 에서 기본판 URL
`/<unit>-<release>/{z}/{x}/{y}` 그대로 패치 바이트를 냈다. 같은 URL 의 답이 바뀌므로 다음이 따랐다.

| 자리 | 그때 | 결과 |
|---|---|---|
| 브라우저 | `max-age=3600` | 한 시간마다 다시 확인 |
| 서울 CloudFront 앞문 | `s-maxage=60`(ADR-0470) | 60 초마다 Cloudflare 로 다시 감 |
| Worker | R2 의 `<unit>-<release>.patches.json` 을 isolate 마다 60 초마다 다시 읽음 | W139c 가 이를 엣지 캐시로 줄였지만 가변 상태는 남음 |

- 2026-12-11 soak 에서 타일 답의 30% 가 RefreshHit 였고 p95 는 0.51 초였다(W139b).
- 불변 unit(행정구역·산단)은 release id 가 URL 에 있어 1년 `immutable` 이다. 패치 대상 unit 만 그렇지 않았다.
- 대기업 표준은 내용이 바뀌면 주소를 바꾸는 것이다. 바뀐 주소는 manifest 가 알린다(Mapbox·Protomaps 의 버전
  붙은 타일 URL, 웹 자산의 해시 붙은 파일명과 같은 방식).

ADR-0323 §5 는 R2 manifest 를 정본으로 두었다. 이유는 "Worker 는 DB 를 읽지 않는다"(ADR-0111 §6)였다.
주소가 패치를 담으면 Worker 는 무엇이 서빙 중인지 알 필요가 없다. 그러면 그 이유가 사라진다. 그런데도 R2
manifest 를 남기면 서빙 중인 패치를 두 곳(R2 manifest 와 runtime manifest)이 말한다. 되돌리기 때 둘이
어긋난다. 예를 들어 runtime manifest 만 돌리면, 다음 굽기가 R2 manifest 의 나쁜 패치 위에 누적한다.

## Decision

1. **패치 발행은 Catalog 의 append-only 사실이다.**
   - 표는 `catalog.vector_tile_patch` 이고 키는 (release_id, publication_generation) 이다.
   - 열은 ADR-0323 §5 의 manifest 와 같다: 세대·Gold 스냅숏·접은 편집 순번·누적 패치(세대·sha256·바이트·타일
     수·툼스톤 수, 또는 없음).
   - 마이그레이션은 `20261215023000_a_patched_tile_unit_s_patch_is_a_catalog_fact_the_runtime_manifest_names.sql` 이다.
   - UPDATE·DELETE·TRUNCATE 는 트리거가 거부한다. 되돌리기는 이전 발행을 다시 고르는 것이다.
   - R2 의 `.patches.json` 은 더 쓰지도 읽지도 않는다.
   - 계약에서 `manifest_suffix`·`manifest_schema_version`·`manifest_cache_seconds`·`patches.cache_control` 을 지웠다.
2. **runtime manifest 가 발행 하나를 고른다.**
   - `catalog.vector_tile_runtime_manifest_unit.patch_publication_generation` 이 그 열이다.
   - (release_id, 그 열) 은 같은 release 의 발행만 가리키는 FK 다.
   - 다른 unit 의 승격은 이 선택을 그대로 옮긴다. unit of work 의 `CarriedSelection` 과 `promote-<unit>-runtime`
     명령이 그렇게 한다. 새 release 를 고르면 선택은 비고, 기본판만 서빙한다.
   - 패치 발행은 `catalog_infrastructure::publish_tile_patch` 다. 한 트랜잭션에서 다음을 한다.
     - 포인터 잠금;
     - 이 base 가 아직 서빙 중이고, 읽은 뒤 다른 발행이 골라지지 않았는지 확인;
     - 행 쓰기;
     - 모든 unit 을 옮긴 새 manifest 를 만들어 `catalog.promote_vector_tile_runtime_manifest` CAS 로 승격;
     - 다른 승격과 같은 v2 공개 이벤트.
3. **URL 이 패치 archive 를 이름한다.**
   - 기본판만: `/<unit>-<release>/{z}/{x}/{y}`.
   - 패치 N 위: `/<unit>-<release>/p<N>/{z}/{x}/{y}`.
   - 접두 `p` 는 Rust 의 `catalog_domain::TILE_PATCH_PATH_SEGMENT_PREFIX` 와 계약 `patches.path_segment_prefix` 에 있다.
     패치 발행기는 둘이 다르면 시작하지 않는다(`PatchPolicy::parse`).
   - API 는 `tiles_url_template` 에 그 세그먼트를 넣는다(`RuntimeTilesUrlTemplate::with_patch`). 정적 source 는
     `patch_generation` 을 함께 낸다(OpenAPI `VectorTileStaticPmtilesResponse`).
   - 도메인 검증과 웹 검증(`vector-tile-manifest.ts`)은 URL 끝이 그 세대와 맞지 않으면 거부한다.
4. **Worker 는 주소대로만 답하고, 모든 답은 1년 `immutable` 이다.**
   - 두 주소 모두 바뀌지 않는 바이트를 가리킨다. release 는 불변이고, 패치 archive 는 create-only 누적
     패치다(ADR-0323 §4).
   - `p<N>` 은 패치 대상 unit 만 받는다. 다른 unit 이나 정규가 아닌 세그먼트(`p0`·`p02`·`p`)는 404 다.
   - 패치 N 이 가진 타일은 패치에서, 툼스톤은 204 로, 나머지는 기본판에서 답한다.
   - 기본판 타일의 엣지 캐시 키는 기본판 URL 의 키다. 그래서 새 패치가 와도 바뀌지 않은 타일의 엣지 사본은
     그대로 남는다. CloudFront 는 새 URL 마다 Cloudflare 에 한 번 묻고(엣지 적중), R2 에는 가지 않는다.
   - 없는 패치 archive 는 404 다. 캐시하지 않는다.
   - Worker 는 가변 manifest 도, 60 초 manifest 캐시도 갖지 않는다. W139c 의 `patch-manifest` 엣지 캐시는 지웠다.
5. **웹은 같은 변경에서 옮긴다.** 출시 전이므로 옛 판을 남기지 않는다(사장 2026-12-12).
   - 폴러는 serving generation 이 같아도 정적 unit 의 `tiles_url_template` 이 바뀌면 소스를 다시 건다
     (`foundation-vector-source-refresh.ts`). 패치는 release 와 serving generation 을 유지하고 URL 만 옮기기 때문이다.

## Consequences

| 항목 | 전 | 후 |
|---|---|---|
| 패치 타일 브라우저 캐시 | `max-age=3600` | `max-age=31536000, immutable` |
| 패치 타일 앞문 공유 캐시 | `s-maxage=60`(60 초마다 원점 확인) | 1년, 새 패치 때만 새 URL |
| Worker 의 가변 읽기 | patches.json(isolate·colo 마다 60 초) | 없음 |
| 서빙 패치의 정본 | R2 JSON(Catalog 와 따로) | Catalog 한 곳(runtime manifest CAS) |
| 되돌리기 | R2 manifest 를 이전 세대로 | 이전 발행을 고른 manifest 로 승격(모든 unit 과 같은 길) |

- 클라이언트는 새 패치를 runtime manifest 폴링 주기(`refresh_after_seconds`, 4 초) 안에 본다. 예전에는 Worker 의
  60 초와 앞문의 60 초 뒤였다.
- 배포 직후에는 어떤 runtime manifest 도 패치를 고르지 않는다. 그래서 패치 대상 unit 은 다음 굽기까지 기본판만
  서빙한다. 다음 굽기는 서빙 스냅숏을 기본판 스냅숏으로 읽는다.
  - 그 스냅숏의 feature 색인이 남아 있으면 누적 패치를 처음부터 다시 만든다(내용은 같다).
  - 남아 있지 않으면 전량(새 기본판)으로 간다.
  - 옛 R2 패치 객체는 create-only 라 남는다. 새 발행은 이미 있는 세대 번호를 건너뛴다(`MAX_SKIPPED_GENERATIONS`).
- readdress(같은 바이트를 새 release 주소로)는 새 release 를 고르므로 패치 선택이 빈다. 다음 굽기가 다시 만든다.
- 가드:
  - `spatial_tile_publication/patch.rs`(실제 Postgres): 발행 → URL `/p1/`, 낡은 기대 거부, 바뀐 타일 없는 발행은
    URL 유지, append-only·FK·세대 CHECK 거부.
  - `tile-patches.test.ts`: 주소별 바이트, 기본판 키 공유, 404, 정규 세그먼트, 1년 `immutable`.
  - 웹 `foundation-vector-source-refresh.test.ts`: 같은 release 의 새 패치에 소스를 다시 건다, URL 과 세대가 어긋나면 거부.
  - 막는 사고: 2026-12-11 soak 의 타일 RefreshHit 30%·p95 0.51 초(W139b).
