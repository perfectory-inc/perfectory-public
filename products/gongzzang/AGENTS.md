# products/gongzzang

B2C 산업용 부동산 제품의 웹이다. 무엇을 누가 가지는지는 루트 [AGENTS.md](../../AGENTS.md) 의 「경계」에 있다.

## 검증

- `pnpm lint && pnpm typecheck && pnpm test` (이 폴더에서).

## 규칙

- 플랫폼의 것은 공개 계약으로만 읽고 쓴다. 경로마다 누구 것인지는 `contracts/foundation-platform-boundary.v1.json` 에 있다.
- 매물이 가리키는 땅은 장소 ID(`place_id`)다. 지번(PNU)은 보이는 이름이다.
- 사용자에게 보이는 글을 LLM 이 만들지 않는다. 제품 코드는 MCP 나 LLM SDK 를 직접 부르지 않는다.
- 도메인 용어는 루트 [GLOSSARY.md](../../GLOSSARY.md) 의 영어 식별자를 쓴다.
