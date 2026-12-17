# AGENTS.md

코드와 도구가 알려 주지 못하고, 어기면 사고가 나는 것만 여기 적는다.
나머지 규칙은 검사가 막는다: push 전 `python scripts/ci/verify_change.py`, 그리고 CI. 막히면 그 메시지가 정본이다.
일하는 법은 `.claude/skills`, 결정과 이유는 `python3 scripts/catalog/render-adr-index.py --effective`(대체·기각된 ADR 은 빠진 목록), 할 일은 `docs/roadmap/production-readiness.md`.
영역 안에서는 그 영역의 AGENTS.md가 더해진다.

## 돈과 운영 (되돌릴 수 없다)

- AWS는 091109217099 하나뿐이다. 673325085549(옛 공짱 운영)와 286958704196은 건드리지 않는다.
- AWS 변경은 infra 스택과 CI apply로만 한다. 콘솔이나 CLI로 쓰지 않는다(읽기는 된다).
- AWS 작업 실행은 Dagster 실행뿐이다. ECS 작업을 손으로 띄우지 않는다.
- AWS는 한 달 500달러를 넘지 않는다. 전국 실행, 새 유료 자원, 대량 재계산은 비용을 계산해 사장 승인을 먼저 받는다.
- 확인 실행은 시도 하나와 결과 검사까지다. 전국으로 돌리지 않는다.
- ai-server는 자동 배포 길 말고는 읽기만 한다. sudo, 손 편집, 호스트 비밀 파일 열기는 하지 않는다.
- 제공처가 AWS 주소를 막으면 보고만 한다. 프록시나 지문 위장으로 우회하지 않는다.

## 데이터

- 모든 데이터는 쌓기만 한다(append-only). Bronze가 정본이고 Silver·Gold는 다시 만들 수 있다.
- 공개 저장소다. 시험 자료에 실제 PNU, 주소, 개인정보를 넣지 않는다(합성 99999만).
- 비밀과 키 파일은 열거나 출력하거나 복사하거나 커밋하지 않는다. 자격이 찍힐 수 있는 명령은 돌리지 않는다.

## 만들기 전에

- 같은 일을 하는 것이 이미 있는지 저장소 전체를 찾는다. 같은 개념의 두 번째 구현은 그 자체가 결함이다.
- 사실 하나는 계약 하나에 둔다. 나머지는 거기서 생성하거나 읽는다.
- 잘못된 것을 구조로 불가능하게 만들고, 안 되면 표준 도구(semgrep, ruff, clippy)로 막는다. 새 가드는 마지막 수단이고 이유를 커밋에 쓴다.
- 오픈소스가 먼저다. 계산은 DuckDB(Rust 안), 상태·재시도·파티션·신선도는 Dagster 기본 기능. 쓰기 전에 고정한 버전의 공식 문서와 소스를 읽는다.
- 고칠 때는 같은 원인이 있는 곳을 모두 찾아 공통 부품 하나로 같이 고친다.
- 한 번만 하는 일(이전, 일회 보정)은 저장소에 쌓지 않는다. 사고 기록은 비공개 perfectory-ops 저장소의 postmortems에 둔다.

## 내보내기

- 노트북에서는 cargo test와 여러 크레이트 빌드를 하지 않는다(RAM 20GB 공유). 크레이트 하나 clippy는 빈 RAM 4GB 이상일 때만.
- `w/<작업>` 브랜치에 push하고 영향받는 검사가 통과하면 rebase해서 main에 push한다. 이 일은 `python scripts/ci/ci_wait.py --push --land` 하나로 한다(배경 실행). CI 를 기다리는 손 루프는 짜지 않는다. 결과가 비었거나 한도 오류면 통과가 아니다. `--no-verify`와 손 squash는 하지 않는다.
- 내 push 뒤 main의 ci-compiler-cache-fill이나 foundation-release-build가 빨갛게 되면 다음 일보다 먼저 고친다.
- 커밋 제목과 ADR은 한글로 쓴다. ADR은 `.claude/skills/write-adr`를 따른다.

## 영역

| 영역 | 소유 |
|---|---|
| `platforms/foundation-platform` | 필지·건물·산단 카탈로그, 공공데이터 수집, 레이크하우스 |
| `platforms/identity-platform` | 직원·서비스 인증과 인가 |
| `platforms/intelligence-platform` | 정규화 제안만 (Foundation에 쓰기 권한 없음) |
| `products/gongzzang` | B2C 제품. 매물 의미는 여기, 카탈로그는 계약으로만 소비 |
| `consoles/dawneer` | 직원 콘솔 화면 |

영역끼리는 공개 HTTP 계약과 이벤트로만 잇는다. 다른 영역의 DB를 읽거나 Cargo path로 의존하지 않는다.
