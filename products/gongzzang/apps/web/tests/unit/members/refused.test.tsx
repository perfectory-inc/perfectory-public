import { PlatformError } from "@perfectory/platform";
import { render, renderHook } from "@testing-library/react";
import { HTTPError, type NormalizedOptions } from "ky";
import { NextIntlClientProvider } from "next-intl";
import type { ReactNode } from "react";
import { expect, it } from "vitest";
import { refusalDetail } from "@/lib/api/not-done";
import messages from "@/lib/i18n/ko.json";
import { useRefusal } from "@/lib/members/use-refusal";

const NUMBER = "오류 번호 8f1c2ab-ICN";
const refused = (status: number, body?: { code: string }) =>
  new PlatformError(status, body?.code, body, "8f1c2ab-ICN");
const read = (said: ReactNode) => render(said).container.textContent;

/** 회원에게 하는 말: 이유를 모르면 「다시 해 주세요」예요. */
function told(error: unknown) {
  const { result } = renderHook(() => useRefusal(), {
    wrapper: ({ children }) => (
      <NextIntlClientProvider locale="ko" messages={messages}>
        {children}
      </NextIntlClientProvider>
    ),
  });
  return read(result.current(error, "다시 해 주세요"));
}

it.each([
  [422, { code: "unknown_invite", detail: "x" }, messages.organization.refused.unknown_invite],
  [413, { code: "body-too-large", title: "x" }, messages.organization.refused.too_large],
  [408, { code: "body-too-slow", title: "너무 느려요" }, "너무 느려요"],
])("words a platform refusal %i for the member, who can put it right", (status, body, words) => {
  expect(told(refused(status, body))).toBe(words);
});

it.each([
  [503, { code: "unavailable", detail: "x" }, "다시 해 주세요"],
  [502, undefined, "다시 해 주세요"],
  [409, { code: "of_no_word_of_ours", detail: "x" }, "다시 해 주세요"],
  [504, { code: "service-too-slow", title: "지금 답하지 못해요" }, "지금 답하지 못해요"],
])(
  "gives the number of a failure %i that is not the member's to put right",
  (status, body, words) => {
    expect(told(refused(status, body))).toBe(words + NUMBER);
  },
);

it("gives the number of our own route's failure, and none when no answer came", () => {
  const answer = new Response(null, { status: 500, headers: { "x-request-id": "8f1c2ab-ICN" } });
  const broke = new HTTPError(answer, new Request("http://localhost/"), {} as NormalizedOptions);
  expect(told(broke)).toBe(`다시 해 주세요${NUMBER}`);
  expect(told(new TypeError("Failed to fetch"))).toBe("다시 해 주세요");
});

it.each([
  [409, "own_listing", "내 매물은 신고할 수 없습니다.", "내 매물은 신고할 수 없습니다."],
  [500, "internal", "처리하지 못했습니다.", `다시 눌러 주세요${NUMBER}`],
])(
  "says why the listing service refused, or that it failed: %i %s",
  (status, code, detail, words) => {
    const error = new PlatformError(status, code, { code, detail }, "8f1c2ab-ICN");
    expect(read(refusalDetail(error, "다시 눌러 주세요"))).toBe(words);
  },
);
