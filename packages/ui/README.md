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
- `fonts/`: 두 웹의 글꼴. `PerfectorySans.woff2` 는 Pretendard 1.3.9 의 가변 글꼴을 굵기 400~800 으로 좁히고 이름을 바꾼 것입니다(OFL 은 고친 글꼴이 본래 이름을 쓰지 못하게 합니다). `build.mjs` 가 웹을 지을 때마다 그 웹의 글에 나오는 글자를 첫 조각에 모으고 나머지를 `slices.txt` 대로 나눕니다. 나온 조각은 커밋하지 않습니다.
- `cls.ts`: 부품의 클래스 이름. CSS 에 없는 값을 고르면 타입이 막습니다.
- `news.ts`(`@perfectory/ui/news`): 열린 화면이 대화가 바뀐 것을 듣는 일. 두 웹이 같이 씁니다.
- `talk.ts`(`@perfectory/ui/talk`): 대화 하나의 글을 읽고, 보내고, 읽었다고 알리는 일. 두 웹은 회원 서비스에 묻는 길(`TalkWays`)만 각자 넣습니다. 글의 길이나 지울 수 있는 시간 같은 한도는 `TALK_LIMITS` 이고, 회원 서비스의 규격에서 `scripts/ci/generate-declared.sh` 가 씁니다.
- `photo.ts`(`@perfectory/ui/photo`): 고른 사진과 서류를 고른 자리에서 열어 보고, 사진은 줄이고, HEIC 를 바꾸고, 한 번씩만 올리는 일. 처음 받는 자바스크립트가 커지지 않게 `index.ts` 와 따로 내보냅니다.
- `client.ts`(`@perfectory/ui/client`): 두 웹의 `QueryClient`. 언제 한 번 더 묻는지를 여기서만 정합니다.
- `broken.tsx`(`@perfectory/ui/broken`): 멈춘 화면을 대신하는 화면이 하는 일(기록, 오류 번호, 통째로 다시 열기)과, 겉까지 멈췄을 때의 화면.
- `read.tsx`(`@perfectory/ui/read`): 서버에서 읽는 일. `useRead`·`useReads`·`useWhole` 이 `Read<T>` 를 주고, 기다림·못 읽음·읽음을 다 말해야 값이 나옵니다. 묻지 않을 때는 `null` 을 넣습니다. 서버가 미리 읽어 보낸 것은 `GivenReads` 로 넣습니다.
- `send.ts`(`@perfectory/ui/send`): 서버에 보내는 일. `useSend` 에 누른 값이 먼저 보일 자리(`shownIn`)나 되돌릴 수 없는 일이라는 뜻의 `"after"` 를 꼭 적습니다. 못 하면 되돌리고, 두 번 누른 것은 한 번만 보냅니다. 못 한 까닭을 말하는 부품은 웹마다 이것을 감싸 하나 둡니다(공짱은 `lib/send.tsx`, 더니어는 `src/lib/send.tsx`).
  - 한 쪽씩 읽는 목록은 `usePages` 가 `Read<Pages>` 를 줍니다. 다 읽음·더 있음·다음 쪽을 못 읽음을 다 말해야 쪽이 나오고, 다음 쪽을 못 읽어도 받은 쪽은 남습니다.
  - 판의 곁에 놓는 작은 것은 `useExtra` 로 읽습니다. 못 읽으면 `Panel` 이 머리 아래에 그 이름을 적습니다. `Panel` 이 놓이는 자리는 `LostReads` 로 감싸고, 그 안에 또 있는 `LostReads` 는 바깥의 것을 같이 씁니다(`apart` 면 따로 모읍니다).
  - 묻는 일까지 가진 부품(`useTalk`)의 답은 `readOf` 로 바꿉니다.
- 화면 파일은 첫 줄에 `/** @jsxImportSource @perfectory/ui */` 를 적습니다. 그러면 `className`, `style`, 날 `<button>` 이 타입 오류가 됩니다.
- 앱의 뿌리에 `@perfectory/ui/styles.css` 와 `<I18nProvider locale="ko-KR">` 를 한 번 둡니다.
- 검증: 이 폴더에서 `pnpm lint && pnpm typecheck && pnpm test`
