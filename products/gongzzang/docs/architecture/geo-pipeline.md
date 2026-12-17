---
status: current
owner: gongzzang-제품
doc_type: architecture
last_reviewed: 2026-12-18
---

# 공간 데이터 파이프라인

이 문서는 현재 Gongzzang의 공간 데이터 책임을 설명한다.

## 1. 소유권 분리

Foundation Platform 소유:

- parcel geometry
- building/reference spatial layers
- PNU marker anchors
- public/reference vector tile lifecycle
- Catalog raw lineage

Gongzzang 소유:

- listing semantics

매물 검색·필터·지도 표시는 플랫폼 `/v1/listings`가 맡는다(루트 ADR-0658). Gongzzang은 매물 마커 타일·
투영을 더 이상 갖지 않는다.

## 2. Foundation 앵커 사본

```text
Foundation Platform PNU anchor snapshot
  -> Gongzzang parcel_marker_anchor (foundation_anchor import)
```

주요 파일:

- `migrations/20260719000115_parcel_marker_anchor_projection.sql`
- `crates/gongzzang-persistence/src/foundation_anchor.rs`

이 사본을 읽는 Gongzzang 경로는 지금 없다.

## 3. Listing Coordinates

매물 행이 좌표의 정본 소유자가 되어서는 안 된다. 위치는 PNU로만 잇는다.

금지:

- `listing.latitude`
- `listing.longitude`
- product-owned `geom_point` as canonical location

## 4. Internal Spatial Queries

내부 시장 도메인 reader port는 `shared_kernel::spatial_scope::SpatialScope`를 사용한다.

지원하는 scope 형태:

- `PNU`
- `Sido`
- `Sigungu`
- `Eupmyeondong`
- validated slippy-map tile coordinates

목표는 public `bbox`/`bounds` 요청 형태를 다시 만들지 않고 제품 쪽 query 의도를 명시하는 것이다.
`BoundingBox`는 낮은 수준 geometry value object로 남을 수 있지만, 향후 ADR이 다른 계약을 승인하지
않는 한 시장 reader 계약은 `SpatialScope`를 우선한다.

## 5. Static Reference Tiles

Gongzzang은 Foundation Platform 추출 이후의 정적 vector tile ETL을 소유하거나 포함하지 않는다.
원천 수집·build·승격·rollback·R2 layout은 Foundation Platform 책임이다.

## 6. Guardrails

Foundation Platform 의존성 경계를 유지한다. Foundation Platform catalog
경계는 `tools/semgrep/rules/gongzzang-catalog-boundary.yml`(루트 Semgrep 규칙)와 경계 계약
`docs/architecture/foundation-platform-boundary.v1.json`이 CI에서 강제한다.
