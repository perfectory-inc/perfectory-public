---
status: current
owner: gongzzang-제품
doc_type: README
last_reviewed: 2026-11-05
---

# @gongzzang/ui

Gongzzang 웹에서 공유하는 UI 컴포넌트와 디자인 토큰 패키지입니다. 제품별 화면 조합은
`apps/web`이 소유합니다. 공개 진입점은 `package.json` `exports`가 정본입니다
(`.`, `./primitives`, `./tokens`, `./tokens/map`, `./lib/utils`). 색·크기·글꼴의 값은 `tokens/theme.css` 한 파일,
지도에 칠하는 색은 `tokens/map.ts` 한 파일에만 있습니다.

- 검증: `pnpm --filter @gongzzang/ui typecheck`
