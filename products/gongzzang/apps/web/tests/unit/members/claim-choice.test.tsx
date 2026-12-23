import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { expect, it } from "vitest";

import { ClaimChoice } from "@/components/members/claim-choice";
import koMessages from "@/lib/i18n/ko.json";

it("shows the chosen claim alone and keeps what was typed in the other", () => {
  render(
    <NextIntlClientProvider locale="ko" messages={koMessages}>
      <QueryClientProvider client={new QueryClient()}>
        <ClaimChoice />
      </QueryClientProvider>
    </NextIntlClientProvider>,
  );
  const office = () => screen.queryByRole("textbox", { name: "중개사무소 등록번호" });
  const certificate = () => screen.queryByRole("button", { name: "사진이 없으면 직접 적기" });
  expect([office(), certificate()]).toEqual([null, null]);

  fireEvent.click(screen.getByRole("radio", { name: "중개사무소예요" }));
  expect(certificate()).toBeNull();
  fireEvent.change(office() as HTMLElement, { target: { value: "99999-2026-00001" } });

  fireEvent.click(screen.getByRole("radio", { name: "사업자예요 (직거래)" }));
  expect(office()).toBeNull();
  expect(certificate()).not.toBeNull();

  fireEvent.click(screen.getByRole("radio", { name: "중개사무소예요" }));
  expect((office() as HTMLInputElement).value).toBe("99999-2026-00001");
});
