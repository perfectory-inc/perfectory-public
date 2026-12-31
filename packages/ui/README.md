---
status: current
owner: 화면-공통
doc_type: README
last_reviewed: 2027-01-01
---

# @perfectory/ui

공짱과 더니어가 함께 쓰는 화면 부품입니다.

- `tokens/*.json`: 색, 글자, 크기, 움직임의 정본. 고친 뒤 `pnpm generate` 로 `generated/` 를 다시 쓰고 같이 커밋합니다.
- `parts/`: 부품마다 CSS 하나와 TSX 하나. 모양은 CSS 에만, 동작은 React Aria Components 에만 있습니다.
- `web/base.css`, `web/phone.css`: 브라우저에만 있는 것과, 좁은 화면(1023px 이하)과 손가락으로 누르는 기기의 모습. `parts/*.css` 는 앱도 받을 수 있는 속성만 씁니다(`stylelint` 가 막습니다).
- `cls.ts`: 부품의 클래스 이름. CSS 에 없는 값을 고르면 타입이 막습니다.
- `news.ts`(`@perfectory/ui/news`): 열린 화면이 대화가 바뀐 것을 듣는 일. 두 웹이 같이 씁니다.
- `talk.ts`(`@perfectory/ui/talk`): 대화 하나의 글을 읽고, 보내고, 지우고, 읽었다고 알리는 일. 두 웹은 회원 서비스에 묻는 길(`TalkWays`)만 각자 넣습니다. 글의 길이나 지울 수 있는 시간 같은 한도는 `TALK_LIMITS` 이고, 회원 서비스의 규격에서 `scripts/ci/generate-declared.sh` 가 씁니다.
- `photo.ts`(`@perfectory/ui/photo`): 고른 사진과 서류를 고른 자리에서 열어 보고, 사진은 줄이고, HEIC 를 바꾸고, 한 번씩만 올리는 일. 처음 받는 자바스크립트가 커지지 않게 `index.ts` 와 따로 내보냅니다.
- `read.tsx`(`@perfectory/ui/read`): 서버에서 읽는 일. `useRead`·`useReads`·`usePages`·`useWhole` 이 `Read<T>` 를 주고, 기다림·못 읽음·읽음을 다 말해야 값이 나옵니다. 판의 곁에 놓는 작은 것은 `useExtra` 로 읽으면 못 읽었을 때 `Panel` 이 머리 아래에 이름을 적습니다(`Panel` 이 놓이는 자리를 `LostReads` 로 감쌉니다). 서버가 미리 읽어 보낸 것은 `GivenReads` 로 넣습니다.
- 화면 파일은 첫 줄에 `/** @jsxImportSource @perfectory/ui */` 를 적습니다. 그러면 `className`, `style`, 날 `<button>` 이 타입 오류가 됩니다.
- 앱의 뿌리에 `@perfectory/ui/styles.css` 와 `<I18nProvider locale="ko-KR">` 를 한 번 둡니다.
- 검증: 이 폴더에서 `pnpm lint && pnpm typecheck && pnpm test`
