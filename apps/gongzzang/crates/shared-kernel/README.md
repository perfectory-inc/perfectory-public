---
status: current
owner: gongzzang-제품
doc_type: README
last_reviewed: 2026-11-05
---

# shared-kernel

공짱 크레이트들이 함께 쓰는 회원 값(`MemberId`, `UserRole`)이에요. 모듈 목록 정본은 `src/lib.rs`.
DB·HTTP·외부 API에 의존하지 않아요.

## 추가/변경 흐름

1. 계약 변경이면 현행 ADR 또는 도메인 문서에 결정 기록
2. 이 crate에 *실패 테스트* 추가
3. 최소 구현 + clippy 통과
4. 다른 crate가 import

## 테스트 커버리지

CI 커버리지 게이트는 없어요.
