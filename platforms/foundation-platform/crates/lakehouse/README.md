---
status: current
owner: foundation-platform
doc_type: README
last_reviewed: 2026-11-05
---

# Foundation lakehouse

Bronze 이후 Silver/Gold 데이터 처리의 도메인·애플리케이션·인프라 경계입니다(`lakehouse-domain`·
`lakehouse-application`·`lakehouse-infrastructure`). 표 계약 파일은 `contracts/lakehouse`,
그 계약을 읽는 Python 검사는 `scripts/lakehouse`에 있고 이 crate는 계약과 조합을 담당합니다.

- 설계 문서: FP-ADR-0006
- 검증: `cargo test -p lakehouse-domain`
