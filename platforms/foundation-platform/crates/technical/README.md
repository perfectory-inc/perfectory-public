---
status: current
owner: foundation-platform
doc_type: README
last_reviewed: 2026-12-18
---

# Foundation 기술 인프라

Foundation의 범용 기술 어댑터를 모아 둔 내부 인프라 경계다. 도메인 정책이나 published 계약을 이
디렉터리에 정의하지 않습니다.

- `outbound-http-infrastructure` — outbound HTTP 재시도·circuit breaker
- `foundation-provider-pace` — 원천에 묻는 속도(AWS 적응형 CUBIC 토큰 버킷)·동시 요청(AIMD)·재시도 backoff, HTTP·I/O 없음
- `foundation-serving-files` — 손님이 읽는 자료 파일의 모양(판·목록·열쇠 차례의 Parquet)과 열쇠로 읽는 길 하나. S3 도 DB 도 모른다
- `foundation-storage-keys` — 서비스가 제 몫의 앞자리에만 쓰는 한 시간짜리 R2 열쇠를 자격 내주는 부품에 묻는다
- `foundation-shapefile` — zip 묶음 shapefile 스트리밍 읽기
- `foundation-disposable-database` — 시험 하나용 일회용 PostgreSQL 데이터베이스
- `foundation-identity-token` — 플랫폼의 Zitadel 토큰 검증기 하나: foundation-api 의 직원·서비스 토큰과 회원 API 의 로그인 토큰
- `service-shell` — HTTP 서비스의 공통 껍데기: 경로마다 부르는 사람(문), 오류 하나, 요청마다 기록 한 줄, 한도와 시작, 밖으로 묻는 길 하나(각 서비스의 `service.json` 이 적은 곳만), DB 접속을 여는 길 하나(`store`)
- `foundation-http-validators` — 공개 API 의 조건부 GET: 200 에 본문 ETag·`no-cache`, 같은 태그로 다시 물으면 본문 없는 304(엣지가 본문을 갖고 재검증)
- `foundation-media-originals` — 받은 이미지의 머리 크기와, 화면이 읽지 않는 래스터(BMP·TIFF)의 무손실 PNG 표시 원본. 표시 크기는 볼 때 엣지에서 만든다
- 검증: `cargo test -p outbound-http-infrastructure`
