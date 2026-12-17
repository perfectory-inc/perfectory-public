# AGENTS.md — intelligence-platform

- 제안만 한다. Foundation 데이터를 바꾸는 코드를 만들지 않고, 근거·신뢰도·계보를 갖춘 제안을 Foundation API에 낸다(`docs/architecture.md`).
- OpenAI 호환 경로(`/v1/chat/completions`, `/v1/models`)는 생태계 표준이라 `/intelligence/v1` 아래로 옮기지 않는다(루트 ADR-0001 §6).
- 한국어 답은 정책 주입, 출력 검증, 1회 수정 흐름이 맡는다. 숨은 모델 별칭에 기대지 않는다.
- 기동 거부 게이트(non-loopback 바인드는 identity 모드, workload 토큰 파일 필수 등)를 완화하지 않는다.
- 제품 코드는 모델 런타임(Ollama, Open WebUI)을 직접 부르지 않고 이 플랫폼 API만 쓴다.
- 지식 검색을 바꾸기 전에 영역 ADR-0002~0005를 읽는다. 재순위, 평가 세트, 벡터는 아직 없다.
- 검증: `bash scripts/verify/cargo-verify.sh platforms/intelligence-platform` (루트에서).
