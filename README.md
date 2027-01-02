---
status: current
owner: repository-maintainers
doc_type: README
last_reviewed: 2026-12-25
---

# perfectory

산업용 부동산 제품과 수평 플랫폼을 한 저장소에서 함께 관리하는 모노레포입니다.
이 파일은 전체 지도를 제공하고, 상세 내용은 소유 영역의 README와 문서 정본으로 연결합니다.

## 책임 트리

```text
perfectory/
├── apps/            실행되는 것
│   ├── foundation-*     플랫폼의 API(카탈로그·데이터·매물·회원)와 자료 파이프라인의 실행 파일
│   ├── edge/            Cloudflare Worker 서빙 관문 (by-pnu·map-edit·profile·tile)
│   ├── document-text/   산단 고시 첨부에서 쪽 글자와 사실을 뽑는 작업
│   ├── identity/        직원·서비스 인증과 인가 정책
│   ├── gongzzang/       B2C 산업용 부동산 제품
│   └── dawneer/         직원 통합 콘솔
├── crates/          플랫폼의 Rust 라이브러리
├── packages/        웹들이 같이 쓰는 부품
├── orchestration/   Dagster 정의
├── datasets/ · jobs/ · contracts/ · config/   사람이 고치는 계약: 자료·작업·표 모양·설정
├── generated/       위에서 만들어 낸 것
├── migrations/      플랫폼 DB
├── infra/           AWS·Cloudflare
├── platforms/intelligence-platform/   AI 노드 설정
├── e2e/             출시할 이미지로 처음부터 끝까지 도는 시험
├── docs/            기술 스택 기준표·공공데이터 카탈로그
├── scripts/ · tools/ · .github/   검증·생성기·버전 핀·CI
```

## 시작 순서

1. [AGENTS.md](./AGENTS.md) — 지킬 것과 검증 명령
2. [ARCHITECTURE.md](./ARCHITECTURE.md) — 영역과 데이터의 길
3. 작업 영역의 `README.md` 와 `AGENTS.md`

## 영역 진입점

- [Gongzzang](./apps/gongzzang/README.md)
- [플랫폼의 Rust 라이브러리](./crates/README.md)
- [Identity](./apps/identity/README.md)
- [AI 노드](./platforms/intelligence-platform/README.md)
- [Dawneer](./apps/dawneer/README.md)

## 로컬 개발

Rust 버전은 `tools/technology-versions.contract.json` 의 `rust_toolchain` 이 정본이고 `rust-toolchain.toml` 하나가 자동으로
적용된다. Docker Desktop 이 필요하다.

```bash
cp .env.example .env   # placeholder 를 로컬 시크릿으로 교체
```

시험이 쓰는 데이터베이스는 `cargo xtask integration foundation` 이 스스로 띄운다. 서비스 전체를 운영과 같은 이미지·역할·권한으로
띄우는 것은 [`e2e/run.sh`](./e2e/run.sh) 하나다. 이미지를 굽는 정의는 `docker-bake.json` 이다.

`apps/edge` 의 Worker 들은 pnpm 작업공간 하나이고 어느 Worker 폴더에서 `pnpm install` 을 해도 전부 설치된다.

## 공통 기준

- [TECH.md](./TECH.md) · [기술 스택 기준표](./docs/technology-stack.md)
- [GLOSSARY.md](./GLOSSARY.md) — 용어
- [공공데이터 카탈로그](./docs/public-data-catalog.md)
- [기여 안내](./CONTRIBUTING.md) · [보안 신고](./SECURITY.md)
- Rust 검증: `cargo xtask verify <영역>`

## License

이 저장소는 공개 열람 가능한 **독점 소프트웨어**이며 오픈소스가 아닙니다.
GitHub 서비스 안의 열람·fork에 필요한 권리는 GitHub 이용약관을 따르며, 그 범위를
넘는 사용·수정·배포 권리는 별도 서면 계약 없이는 부여되지 않습니다.
전체 조건은 [LICENSE](./LICENSE), 제3자 고지는
[THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md)를 확인하세요.
