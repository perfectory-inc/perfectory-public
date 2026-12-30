import { PlatformError } from "@perfectory/platform";
import { renderHook } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { expect, it } from "vitest";
import { refusalDetail } from "@/lib/api/refusal";
import messages from "@/lib/i18n/ko.json";
import { useRefusal } from "@/lib/members/use-refusal";

it.each([
  [422, { code: "unknown_invite", detail: "x" }, messages.organization.refused.unknown_invite],
  [413, { code: "body-too-large", title: "x" }, messages.organization.refused.too_large],
  [408, { code: "body-too-slow", title: "너무 느려요" }, "너무 느려요"],
  [503, { code: "unavailable", detail: "x" }, "다시 해 주세요"],
  [502, undefined, "다시 해 주세요"],
])("words a platform refusal %i for the member", (status, body, words) => {
  const { result } = renderHook(() => useRefusal(), {
    wrapper: ({ children }) => (
      <NextIntlClientProvider locale="ko" messages={messages}>
        {children}
      </NextIntlClientProvider>
    ),
  });
  expect(result.current(new PlatformError(status, body?.code, body), "다시 해 주세요")).toBe(words);
});

it.each([
  ["own_listing", "내 매물은 신고할 수 없습니다.", "내 매물은 신고할 수 없습니다."],
  ["internal", "처리하지 못했습니다.", "다시 눌러 주세요"],
])("says what to do when the listing service itself failed: %s", (code, detail, words) => {
  const error = new PlatformError(500, code, { code, detail });
  expect(refusalDetail(error, "다시 눌러 주세요")).toBe(words);
});
