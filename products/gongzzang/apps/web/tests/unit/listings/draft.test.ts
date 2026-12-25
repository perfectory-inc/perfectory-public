/** 적던 답은 창에 남고, 화면이 바뀌어도 맞는 칸은 살아요. */

import { act, renderHook } from "@testing-library/react";
import { beforeEach, expect, it } from "vitest";
import { BLANK } from "@/lib/listings/answers";
import { type Draft, readDraft, useDraft } from "@/lib/listings/draft";
import { PNU } from "../../selling";

const written: Draft = {
  answers: {
    ...BLANK,
    category: "land",
    deal_type: "sale",
    places: [{ pnu: PNU, utilities: { water_available: true }, spaces: [], label: "가상로 1" }],
    sale_price_krw: 480_000_000,
    photos: [{ key: "a", src: "data:," }],
    description: "합성 설명",
    visibility: "verified_business",
  },
  step: "open",
  fixing: false,
  sent: { what: "w", key: "k" },
};

beforeEach(() => sessionStorage.clear());

it("새로 고친 뒤 적던 것이 그대로 나와요", () => {
  const first = renderHook(() => useDraft("one", () => written));
  act(() => first.result.current.setDraft((now) => ({ ...now, step: "text" })));
  first.unmount();
  const again = renderHook(() =>
    useDraft("one", () => {
      throw new Error("처음부터 다시 적지 않아요");
    }),
  );
  expect(again.result.current.draft).toMatchObject({ ...written, step: "text" });
  act(() => {
    again.result.current.setDraft((now) => ({ ...now, step: "check" }));
    again.result.current.forget();
  });
  expect(readDraft(sessionStorage.getItem("one"))).toBeNull();
});

it("모양이 다른 칸은 버리고 맞는 칸은 살려요", () => {
  const { answers, ...rest } = written;
  const other = {
    ...rest,
    step: "a step of another screen",
    answers: { ...answers, category: "farm", sale_price_krw: "4억", photos: "none", added: 1 },
  };
  const read = readDraft(JSON.stringify(other));
  expect(read?.answers).toEqual({
    ...answers,
    category: null,
    sale_price_krw: null,
    photos: [],
    places: [{ ...answers.places[0], before: undefined }],
  });
  // 모르는 물음이면 아직 답하지 않은 첫 물음부터예요.
  expect(read?.step).toBe("kind");
});

it("답하지 않은 물음을 지나친 자리로는 열리지 않아요", () => {
  const { answers } = written;
  const at = (change: object) =>
    readDraft(JSON.stringify({ ...written, step: "check", answers: { ...answers, ...change } }))
      ?.step;
  expect(at({})).toBe("check");
  expect(at({ sale_price_krw: null })).toBe("price");
  expect(at({ places: [] })).toBe("address");
});

it("읽을 수 없는 것은 없는 것이에요", () => {
  for (const text of [null, "", "{", "[]", "3"]) expect(readDraft(text)).toBeNull();
});
