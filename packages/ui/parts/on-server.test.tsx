// @vitest-environment node
import { renderToString } from "react-dom/server";
import { expect, test } from "vitest";
import { BottomSheet } from "./BottomSheet";
import { NarrowGuess, useNarrow } from "./useNarrow";

const Width = () => (useNarrow() ? "휴대폰" : "넓은 화면");

test("서버는 짐작한 폭으로 그리고, 짐작이 없으면 넓다고 여긴다", () => {
  expect(renderToString(<Width />)).toBe("넓은 화면");
  const guessed = (phone: boolean) =>
    renderToString(
      <NarrowGuess value={phone}>
        <Width />
      </NarrowGuess>,
    );
  expect([guessed(true), guessed(false)]).toEqual(["휴대폰", "넓은 화면"]);
});

test("서버가 그린 끌어올리는 판은 코드가 오기 전에도 멈출 자리의 높이로 서 있다", () => {
  const height = (at: number) => {
    const drawn = renderToString(
      <BottomSheet stops={[236, "52%"]} at={at} onStop={() => {}}>
        목록
      </BottomSheet>,
    );
    expect(drawn).toMatch(
      /^<bottom-sheet [^>]*data-drawn=""[^>]*><template shadowrootmode="open">/,
    );
    return /--sheet-position:([^;"]*)/.exec(drawn)?.[1];
  };
  expect([0, 1, 2].map(height)).toEqual(["236px", "52%", "100%"]);
});
