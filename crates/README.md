---
status: current
owner: foundation-platform
doc_type: README
last_reviewed: 2026-12-25
---

# 플랫폼의 Rust 라이브러리

이름 앞의 맥락이 맡은 일을 말한다. `-domain` 은 I/O 를 모르고, 목록의 정본은 뿌리 [`Cargo.toml`](../Cargo.toml) 의
`[workspace].members` 다.

- `collection-*` · `collect` — 공공데이터 수집·Bronze
- `catalog-*` — 카탈로그 원장·계약
- `lakehouse-{domain,application,infrastructure}` — Silver/Gold 처리 경계
- `stewardship-*` — 자동 도출이 못 정한 검토 항목의 steward 결정
- `foundation-normalization-domain` — 건축물대장 층·호실 표기 규칙
- `foundation-publisher-*` — 자료 파이프라인 레인의 라이브러리
- `lakehouse` · `lane` · `object-store` — 레인들이 같이 딛는 바탕: Iceberg 표 읽고 쓰기, 레인 명령이 보고하고 읽는 것, R2 와 물건 열쇠. 방향은 왼쪽에서
  오른쪽으로만이다

어느 맥락에도 속하지 않는 기술 부품. 도메인 정책이나 공개 계약을 여기에 정의하지 않는다.

- `outbound-http-infrastructure` — outbound HTTP 재시도·circuit breaker
- `foundation-provider-pace` — 원천에 묻는 속도(AWS 적응형 CUBIC 토큰 버킷)·동시 요청(AIMD)·재시도 backoff, HTTP·I/O 없음
- `foundation-serving-files` — 손님이 읽는 자료 파일의 모양(판·목록·열쇠 차례의 Parquet)과 열쇠로 읽는 길 하나. S3 도 DB 도 모른다
- `foundation-shapefile` — zip 묶음 shapefile 스트리밍 읽기
- `foundation-disposable-database` — 시험 하나용 일회용 PostgreSQL 데이터베이스
- `foundation-identity-token` — 플랫폼의 Zitadel 토큰 검증기 하나: foundation-api 의 직원·서비스 토큰과 회원 API 의 로그인 토큰
- `service-shell` — HTTP 서비스의 공통 껍데기: 경로마다 부르는 사람(문), 오류 하나, 요청마다 기록 한 줄, 한도와 시작
- `foundation-http-validators` — 공개 API 의 조건부 GET: 200 에 본문 ETag·`no-cache`, 같은 태그로 다시 물으면 본문 없는 304(엣지가 본문을 갖고 재검증)
- `foundation-media-originals` — 받은 이미지의 머리 크기와, 화면이 읽지 않는 래스터(BMP·TIFF)의 무손실 PNG 표시 원본. 표시 크기는 볼 때 엣지에서 만든다
- 검증: `cargo test -p outbound-http-infrastructure`
