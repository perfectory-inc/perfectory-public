import { PlatformError } from "@perfectory/platform";
import { renderHook } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { expect, it } from "vitest";
import messages from "@/lib/i18n/ko.json";
import { useRefusal } from "@/lib/members/use-refusal";

it.each([
  [422, { code: "unknown_invite", detail: "x" }, messages.organization.refused.unknown_invite],
  [413, { code: "body-too-large", title: "x" }, messages.organization.refused.too_large],
  [408, { code: "body-too-slow", title: "너무 느려요" }, "너무 느려요"],
  [503, { code: "unavailable", detail: "x" }, "다시 해 주세요"],
  [503, { code: "closed", title: "고치고 있어요." }, "고치고 있어요."],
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
