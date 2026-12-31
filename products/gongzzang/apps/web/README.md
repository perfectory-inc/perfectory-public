---
status: current
owner: gongzzang-제품
doc_type: README
last_reviewed: 2026-11-11
---

# 공짱 웹 (`apps/web`)

Gongzzang 웹 클라이언트다.

## 책임 범위

- 프레임워크: Next.js App Router(버전은 `package.json`)
- 역할: 브라우저 화면과 같은 출처의 BFF 프록시
- 사용자 문구: 타입이 있는 다국어 사전(`lib/i18n/`)만 쓴다. 글을 쓰는 파일이 제 글의 파일을 `translationsFrom` 으로 불러, 글은 그 코드와 함께 온다
- 플랫폼의 자료: 생성된 함수(`@perfectory/platform`)로 읽고 쓰고, 화면이 같이 쓰는 셈과 이어진 부름만 `lib/data/` 에 둔다
- 언어 모델·MCP 의존: 실행 경로에서 금지

## 경로

화면 경로의 정본은 `app/` 트리다(`(public)`·`(authenticated)` 그룹). 서버 표면은 셋이다.

- `/api/platform/*`: 플랫폼 서비스로 가는 같은 출처 중계. 규격에 있는 부름만 넘긴다
- `/api/auth/*`: 로그인·콜백·갱신·로그아웃

## 경계

- 업무 규칙은 Rust 도메인 크레이트와 API 서비스에 둔다.
- 매물 표지는 플랫폼의 매물 타일(`/v1/listings/tiles/{z}/{x}/{y}?filter=…`, `lib/map/listing-points.ts`)로 그린다: 목록과 같은 필터를 묻고, 로그인한 회원은 `/api/platform/v1/listings/tiles/…` 로 읽는다.
- PNU/필지 데이터 소유권은 `foundation-platform`에 둔다.
