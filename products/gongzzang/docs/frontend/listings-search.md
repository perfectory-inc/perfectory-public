---
status: current
owner: gongzzang-제품
doc_type: documentation
last_reviewed: 2026-12-18
---

# 매물 검색 런타임 안내

## 현재 런타임 형태

`/listings`는 매물 화면이다. 목록·지도·필지 패널은 플랫폼 매물 API 하나에 같은 질의를 묻는다(루트 ADR-0658 조각 5).

```text
/login -> /listings
          -> 필터 막대: 매물 계약(x-listing.filter)에서 생성한 lib/listings/listing-filters.json
          -> 목록:   GET {platform}/v1/listings?filter=<CQL2-JSON>&limit&after
          -> 지도:   GET {platform}/v1/listings?filter=<CQL2-JSON>&bbox=w,s,e,n&f=geojson
          -> 필지 패널: GET {platform}/v1/listings?filter={"op":"=","args":[{"property":"primary_pnu"},<PNU>]}
```

지도는 파운데이션의 벡터 타일 매니페스트(`/catalog/v1/vector-tiles/runtime-manifest`)와 매물 GeoJSON 을
소비하고 PNU 나 매물 id 로 필지·매물 패널을 연다. 매물 점은 매물 장소의 필지 경계 중심점이고, 장소가 아직
해석되지 않았거나 필지 경계의 현재 표가 없으면 그 매물은 점이 없다(geometry null).
필지 기준점(PNU 앵커) 표식 층은 지금 지도에 없다 — 파운데이션의 앵커 타일 파이프라인은 은퇴했고 나중에
타일 굽기의 클러스터 단위로 돌아온다([루트 ADR-0413](../../../../docs/adr/0413-the-parcel-anchor-marker-tile-pipeline-retires-and-returns-as-a-cluster-unit-of-the-tile-bake.md)).

지도는 지도가 멈출 때마다 그 상자의 모든 쪽을 읽는다. 매물이 늘면 플랫폼이 같은 필터로 타일을 내고
(계약은 그대로) 지도는 타일 원천으로 바뀐다.

## 환경

```text
NEXT_PUBLIC_NAVER_MAPS_CLIENT_ID=<NCP Maps Client ID>
NEXT_PUBLIC_FOUNDATION_PLATFORM_BASE_URL=<foundation-platform origin>
```

## 자주 확인하는 항목

| 증상 | 예상 원인 | 확인 |
|---|---|---|
| 지도가 비어 있다 | Naver 클라이언트 ID 가 없거나 SDK 가 막혔다 | 브라우저 콘솔의 Naver SDK 로드 오류 |
| 필지 기준점 표식이 없다 | 예상된 상태. 기준점 표식 층은 지도에 없다 (루트 ADR-0413; `listing-points.ts` 는 층 식별자 상수만 둔다) | — |
| 지도에 매물 점이 없다 | 매물의 장소가 아직 해석되지 않았거나 필지 경계의 현재 표가 아직 없다 (지물의 geometry 가 null) | 네트워크의 `/v1/listings?f=geojson` 응답 |
| 매물 수가 0 이다 | 게시된 매물이 없거나 필터가 너무 좁다 | `/v1/listings` 응답의 `number_matched` |
| 필터가 안 먹는다 | CQL2 필터가 400 으로 거절됐다 | 네트워크 요청의 `filter` 와 응답 본문 |

## 데이터 원천

- 매물 카드·표식: 플랫폼 매물 API (`/v1/listings`, 루트 ADR-0658). 필터는 매물 계약의 `x-listing.filter` 에서 생성한 `lib/listings/listing-filters.json` 이 그리고 CQL2-JSON 으로 보낸다
- 표식 위치: 매물 장소의 필지 경계 중심점 (같은 목록의 `f=geojson`)
- 필지 식별: PNU.
- 사진: 매물 사진 표 연동

## 주요 파일

| 파일 | 역할 |
|---|---|
| `apps/web/components/listings/listing-map.tsx` | Naver 지도 실행, 지도 상자의 매물 GeoJSON 읽기 |
| `apps/web/lib/map/vector-tile-manifest.ts` | 파운데이션 벡터 타일 매니페스트 클라이언트 |
| `apps/web/lib/map/listing-points.ts` | 매물 표식의 GeoJSON 원천과 층 |
| `apps/web/lib/listings/filters.ts` | 필터 상태와 CQL2-JSON |
| `apps/web/lib/listings/filter-panel.ts` | 계약의 필터에서 그린 필터 막대 조작 |
| `apps/web/lib/listings/use-listings-query.ts` | 매물 카드 질의 훅 |
| `apps/web/stores/listings.ts` | 매물 필터와 선택된 매물 상태 |

## 디버그 명령

```bash
psql "$DATABASE_URL" -c "SELECT count(*) FROM listing WHERE status='active'"

curl -H "Authorization: Bearer <jwt>" \
  "http://localhost:8080/listings?pnu=9999900101100070000&page=0&size=5" | jq

cargo run -p gongzzang-api
pnpm --filter @gongzzang/web dev
```

## 정본 규칙

매물 카드 데이터는 표식 좌표를 담으면 안 된다. 제품의 표식 위치는 매물 표식 PBF 타일(PNU 기준점)로 해석하고,
고른 뒤에 상세 매물 JSON 을 가져온다.
