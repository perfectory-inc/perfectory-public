---
status: current
owner: repository-maintainers
doc_type: README
last_reviewed: 2026-11-05
---

# perfectory 문서 지도

루트 `docs/`에는 모노레포 전체에 적용되는 규칙과 진입점만 둡니다. 각 플랫폼의 실제 책임 문서는 해당 플랫폼의 `docs/`가 소유합니다.

## 문서 트리

```text
docs/
├── README.md                  이 문서 지도
├── adr/                       전역 설계 결정
├── architecture/             모노레포 전체 구조·경계
├── domain-stories/            서버 작업의 도메인 스토리(지금/바뀐 뒤)와 사장 요약
├── guides/                    전역 개발 안내
├── reference/                 전역 조회용 사실
├── roadmap/                   전역 작업 목록과 기반 목표·지표
├── data-pipeline-map.md       데이터 전수 지도 (자동 생성)
├── glossary.md                전역 용어 정본
├── public-data-catalog.md     공공데이터 문서 입구
└── technology-stack.md        기술·버전·환경 기준
```

## 루트 문서

| 문서 | 책임 |
|---|---|
| [공공데이터 문서 안내](./public-data-catalog.md) | Foundation 공공데이터 문서의 루트 진입점 |
| [데이터 전수 지도](./data-pipeline-map.md) | 원천·정제 표·서빙·화면의 연결과 아직 연결되지 않은 데이터 (자동 생성) |
| [기술 스택](./technology-stack.md) | 전역 기술·버전·환경 기준 |
| [전역 용어집](./glossary.md) | 문서에서 사용하는 한글 용어 정본 |
| [ADR](./adr/README.md) | 모노레포 전역 설계 결정 |
| [도메인 스토리](./domain-stories/README.md) | 서버 작업이 도는 이야기 4개(지금·바뀐 뒤)와 사장 요약 |
| [문서 운영 안내](./guides/documentation-lifecycle.md) | 문서 작성·검토·기록·번역 절차 |
| [전역 레퍼런스](./reference/README.md) | 조회용 사실 — 외부 사례 조사 등 |
| [운영 준비 작업 목록](./roadmap/production-readiness.md) | 전역 출시 준비 **할 일**과 완료 순서 |
| [기반 목표](./roadmap/foundation-goals.md) | **무엇이 참이어야 하는가** — 불변식과 지표 |

## 생성해서 보는 문서

아래 넷은 PR마다 같은 합계 줄을 고쳐 서로 충돌했기 때문에 저장소에 두지 않습니다
([ADR-0176](./adr/0176-generated-docs-do-not-make-unrelated-prs-conflict.md)). 명령으로 출력하거나
`main`의 `docs` 워크플로 실행 요약에서 봅니다.

| 문서 | 명령 | 책임 |
|---|---|---|
| 기반 지표 | `python3 scripts/catalog/render-foundation-baseline.py` | 기반 목표가 판정에 쓰는 수치 |
| 전체 문서 색인 | `python3 scripts/catalog/render-document-catalog.py` | 영역·유형·상태별 문서 목록 |
| 문서 감사 보고서 | `python3 scripts/catalog/audit-documentation.py` | 메타데이터·언어·중복·링크 감사 결과 |
| 전역 ADR 제목 목록 | `python3 scripts/catalog/render-adr-index.py` | 각 ADR 첫 제목과 상태로 만든 목록 |
| 유효한 전역 ADR | `python3 scripts/catalog/render-adr-index.py --effective` | 대체·기각된 ADR 을 뺀 지금 효력 있는 결정 |

## 플랫폼별 문서

| 영역 | 문서 지도 |
|---|---|
| Gongzzang 제품 | [products/gongzzang/docs](../products/gongzzang/docs/README.md) |
| Foundation Platform | [platforms/foundation-platform/docs](../platforms/foundation-platform/docs/README.md) |
| Identity Platform | [platforms/identity-platform/docs](../platforms/identity-platform/docs/README.md) |
| Intelligence Platform | [platforms/intelligence-platform/docs](../platforms/intelligence-platform/docs/README.md) |

## 문서 배치 규칙

- `adr/`: 전역 설계 결정
- `architecture/`: 모노레포 전체 구조와 경계
- `reference/`: 조회용 사실 — 용어·스키마·레지스트리·외부 사례 조사
- 각 플랫폼의 `docs/`: 해당 플랫폼의 계약, 카탈로그, 런북
- 문서 내용은 한 곳만 정의하고 다른 위치에서는 링크만 둡니다.
- 예제·fixture 문서는 코드와 테스트가 참조할 수 있으므로 사용처를 확인하지 않고 삭제하지 않습니다.

상세 규칙은 [ADR 0002](./adr/0002-docs-taxonomy-and-archive.md)와 [ADR 0003](./adr/0003-docs-physical-taxonomy.md)를 따릅니다.
