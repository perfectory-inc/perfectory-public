---
status: current
owner: 화면-공통
doc_type: README
last_reviewed: 2027-01-01
---

# @perfectory/korean

날짜, 금액, 면적, 번호를 화면에 적는 모양입니다. 공짱과 더니어가 함께 쓰고, 화면은 `toLocaleString` 이나 `Intl` 을 직접 부르지 않습니다(semgrep 규칙 `dates-and-numbers-through-korean` 이 막습니다).

- `dates.ts`: 서울의 날짜와 때. 보는 사람의 컴퓨터 시간대와 상관없이 같습니다. 공공 자료가 글자로 적은 날은 `formatSourceDay` 입니다.
- `amounts.ts`: 수, 금액, 면적(㎡·평), 거리.
- `description.ts`: 매물 설명의 글.
- `identifiers.ts`: 사업자번호, 필지 번호.
- 검증: 이 폴더에서 `pnpm lint && pnpm typecheck && pnpm test`
