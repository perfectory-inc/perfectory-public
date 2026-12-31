# platforms/foundation-platform

공공데이터를 모아 필지·건물·산단의 정본을 만들고, 레이크하우스와 API·엣지 경로로 내보내는 영역이다.

## 검증

- `cargo xtask verify foundation` (CI). 노트북에서는 `python scripts/ci/verify_change.py`.
- Dagster 정의: `python -m pytest platforms/foundation-platform/orchestration/tests` (Dagster 가 필요한 시험은 CI 에서 돈다).
- 레인 이동·이름 변경 뒤: 자산 키와 센서·작업 이름이 그대로인지 `DEFS_SAME=1 bash scripts/verify/foundation-dagster-aws.sh` (Linux).

## 규칙

- 이 영역이 가진 것은 루트 [AGENTS.md](../../AGENTS.md) 의 「경계」에 있다. 매물은 `services/foundation-listing-api`, 회원은 `services/foundation-member-api` 다.
- 수집기는 Dagster 자산이다. 상태·재시도·파티션·백필은 Dagster 몫이고 우리 코드에 만들지 않는다.
- 계산은 발행기 안의 DuckDB 가 한다. Airflow·Trino 는 없고 Spark 는 Iceberg 표 유지보수에만 남았으니 새로 붙이지 않는다.
- PNU 가 들어오는 원천은 모두 장소 해석기를 지나고 법정동 코드 변경을 따라간다. 해석기를 건너뛰는 길을 만들지 않는다.
- 처리는 바뀐 것만 다시 한다. 전량은 계약에 이유와 잰 비용을 적은 예외다.
- 메모리는 공통 부품 안에서 시군구 하나나 한 번의 처리 단위로 묶는다. 레인마다 자기 루프를 만들지 않는다.
- 새 센서 이름은 켜진 채로 시작한다. 레인을 옮길 때 자산 키·센서·작업 이름을 바꾸지 않는다.
- Dagster 일은 `dagster:dagster-expert` 스킬부터 본다. Dagster+ 는 쓰지 않는다(OSS 만).
