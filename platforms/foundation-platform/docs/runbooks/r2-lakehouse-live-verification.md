---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-12-03
---

# R2와 레이크하우스 실제 연결 확인

이 확인 절차는 원격 Cloudflare R2와 R2 Data Catalog에 실제로 연결하는 선택 실행 절차다.

2026-12-03부터 개발용 대상은 없다: `foundation-platform-lakehouse-dev`의 R2 Data Catalog는 꺼졌고, 그 버킷은 Lakekeeper 업그레이드 카나리의 창고다(root ADR-0633). 이 확인은 `ci:ci` 또는 승인된 `production:developer`만 받으며, Basin(운영 R2 Data Catalog)이 꺼질 때 함께 은퇴한다. MinIO, LocalStack, 파일 저장소를 대신 사용하지 않는다. 파일 저장소는 단위 테스트 전용이다.

## 확인되는 것

1. Foundation 런타임이 관리된 R2 버킷을 가리키는지 확인한다.
2. 전용 임시 객체를 R2에 쓰고, 읽고, 삭제한다.
3. R2 객체 목록 조회가 실제로 되는지 확인한다.
4. R2 Data Catalog에서 지정된 Iceberg 표의 현재 스냅샷을 읽는다.

이 절차의 통과는 Spark가 Silver/Gold 표를 쓰고 Trino가 조회했다는 뜻이 아니다. 그 쓰기·읽기 왕복은 별도 증명 단계다. 또한 운영·스테이징 자격 증명으로 실행하지 않는다.

## 필요한 값

```text
FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET=
FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT=              # 또는 ACCOUNT_ID
FOUNDATION_PLATFORM_R2_LAKEHOUSE_ACCOUNT_ID=
FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_ACCESS_KEY_ID=
FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_SECRET_ACCESS_KEY=
FOUNDATION_PLATFORM_RUNTIME_ENV=ci                     # 또는 승인된 production
FOUNDATION_PLATFORM_EXECUTION_CONTEXT=ci               # production 이면 developer
FOUNDATION_PLATFORM_R2_LIVE_SMOKE_BUCKET=               # 버킷 이름과 같게
FOUNDATION_PLATFORM_R2_LIVE_WRITE_CONFIRM=1
FOUNDATION_PLATFORM_R2_LIVE_ALLOW_PRODUCTION=0
FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_PROVIDER=r2_data_catalog
FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_URI=
FOUNDATION_PLATFORM_LAKEHOUSE_WAREHOUSE=foundation-platform
FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_WRITER_TOKEN=
```

`FOUNDATION_PLATFORM_R2_LIVE_SMOKE_BUCKET`은 실수로 다른 버킷에 쓰지 않도록 실제 버킷 이름과 같아야 한다. 엔드포인트와 계정 ID 중 하나는 반드시 있어야 한다. `cargo xtask live r2-lakehouse`는 기본적으로 `ci:ci`만 허용하고(`local:developer`는 카탈로그가 없어 거부한다), 운영 버킷은 별도 승인값이 있을 때만 허용한다. 값이 빠졌으면 성공으로 처리하지 않는다.

명령은 기본적으로 `platforms/foundation-platform/.env.local`을 실행하지 않고 파싱만 해서 읽는다. 다른 파일을 쓰려면 `FOUNDATION_PLATFORM_R2_LIVE_ENV_FILE`에 경로를 지정한다. 이미 셸에 같은 변수가 있으면 셸 값이 우선된다. `production + developer` 프로필은 기본 거부되며, 사전 출시 공유 운영 버킷을 직접 검증할 때만 셸에서 `FOUNDATION_PLATFORM_R2_LIVE_ALLOW_PRODUCTION=1`과 기존 `FOUNDATION_PLATFORM_PRELAUNCH_SHARED=1`을 함께 명시한다. 운영 버킷 검증은 임시 객체를 쓰고 읽고 삭제하므로, 이 승인값은 일회성 실행에만 설정한다.

## 실행

저장소 루트에서 실행한다.

```bash
cargo xtask live r2-lakehouse
```

자격 증명이 없을 때는 이름이 표시된 오류와 종료 코드 1이 나와야 한다. 엔드포인트·자격 증명·카탈로그 공급자 누락과
운영 승인 없는 production 을 모두 실패로 판정하는지는 네트워크 없이 `tools/xtask/src/live.rs` 의 단위 시험이 확인한다
(`cargo test --manifest-path tools/xtask/Cargo.toml live`).

## 증거 해석

- `PASS (Cloudflare R2 and R2 Data Catalog)`: R2 쓰기/읽기/삭제, 목록 조회, 카탈로그 스냅샷 읽기가 모두 성공했다.
- `tools/xtask/src/live.rs` 단위 시험 통과: 설정이 빠진 실행이 건너뛰지 않고 거부되는지만 증명한다.
- 어느 결과도 전국 수집 완료, Postgres 원장 전체 일치, Silver/Gold 승격, 운영 전환을 승인하지 않는다.

실제 자격 증명은 저장소나 로그에 기록하지 않는다. CI에서 실행할 경우 보호된 비운영 환경의 시크릿만 주입하고, 운영 버킷 이름은 사용하지 않는다.
