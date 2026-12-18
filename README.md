---
status: current
owner: repository-maintainers
doc_type: README
last_reviewed: 2026-11-05
---

# perfectory

산업용 부동산 제품과 수평 플랫폼을 한 저장소에서 함께 관리하는 모노레포입니다.
이 파일은 전체 지도를 제공하고, 상세 내용은 소유 영역의 README와 문서 정본으로 연결합니다.

## 책임 트리

```text
perfectory/
├── products/gongzzang/                 B2C 산업용 부동산 제품
├── platforms/foundation-platform/      공공데이터·카탈로그·레이크하우스 SSOT
├── platforms/identity-platform/        직원·서비스 인증과 인가 정책
├── platforms/intelligence-platform/    LLM 정규화 제안 엔진
├── consoles/dawneer/                   직원 통합 콘솔
├── docs/                               기술 스택 기준표·공공데이터 카탈로그
├── scripts/                            검증·가드·생성기
├── tools/                              버전 핀·CI 계약·xtask
└── .github/                            전역 CI/CD
```

## 시작 순서

1. [AGENTS.md](./AGENTS.md) — 지킬 것과 검증 명령
2. [ARCHITECTURE.md](./ARCHITECTURE.md) — 영역과 데이터의 길
3. 작업 영역의 `README.md` 와 `AGENTS.md`

## 영역 진입점

- [Gongzzang](./products/gongzzang/README.md)
- [Foundation](./platforms/foundation-platform/README.md)
- [Identity](./platforms/identity-platform/README.md)
- [Intelligence](./platforms/intelligence-platform/README.md)
- [Dawneer](./consoles/dawneer/README.md)

## 공통 기준

- [TECH.md](./TECH.md) · [기술 스택 기준표](./docs/technology-stack.md)
- [GLOSSARY.md](./GLOSSARY.md) — 용어
- [공공데이터 카탈로그](./docs/public-data-catalog.md)
- [기여 안내](./CONTRIBUTING.md) · [보안 신고](./SECURITY.md)
- Rust 검증: `bash scripts/verify/cargo-verify.sh <area-dir>` (Docker 필요)

## License

이 저장소는 공개 열람 가능한 **독점 소프트웨어**이며 오픈소스가 아닙니다.
GitHub 서비스 안의 열람·fork에 필요한 권리는 GitHub 이용약관을 따르며, 그 범위를
넘는 사용·수정·배포 권리는 별도 서면 계약 없이는 부여되지 않습니다.
전체 조건은 [LICENSE](./LICENSE), 제3자 고지는
[THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md)를 확인하세요.
