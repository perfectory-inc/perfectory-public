import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import ky from "ky";
import { NextIntlClientProvider } from "next-intl";
import { expect, it, vi } from "vitest";

const claim = vi.fn();
vi.mock("next/navigation", () => ({ useRouter: () => ({}) }));
vi.mock("@/lib/members/businesses", async (original) => ({
  ...(await original<object>()),
  claimBusiness: () => claim(),
}));

import { BusinessClaim } from "@/components/businesses/business-claim";
import koMessages from "@/lib/i18n/ko.json";

const T = koMessages.business.claim;

async function refusedFor(fields: string[]) {
  const fetch = async () => Response.json({ title: "사유", fields }, { status: 422 });
  claim.mockImplementation(() => ky("https://gongzzang.invalid/me", { fetch, retry: 0 }));
  render(
    <NextIntlClientProvider locale="ko" messages={koMessages}>
      <QueryClientProvider client={new QueryClient()}>
        <BusinessClaim />
      </QueryClientProvider>
    </NextIntlClientProvider>,
  );
  fireEvent.click(screen.getByRole("button", { name: koMessages.business.certificate.byHand }));
  for (const [label, value] of [
    [T.businessNo, "999-99-00001"],
    [T.startDate, "2020-01-01"],
    [T.representativeName, "합성 대표"],
    [T.tradeName, "합성 상회"],
    [T.address, "예시로 99"],
  ] as const) {
    fireEvent.change(screen.getByLabelText(label), { target: { value } });
  }
  fireEvent.click(screen.getByRole("button", { name: T.submit }));
  expect((await screen.findByRole("alert")).textContent).toBe("사유");
  await waitFor(() => expect(document.querySelector("[aria-invalid=true]")).not.toBeNull());
  return [...document.querySelectorAll("[aria-invalid=true]")].map((box) => box.id);
}

it("국세청 기록과 다른 칸만 그 칸 아래에 말해요", async () => {
  expect(await refusedFor(["address"])).toEqual(["business-address"]);
  expect(screen.getAllByText(T.differs)).toHaveLength(1);
  expect(screen.getByText(T.certificateHelps)).toBeTruthy();
});

it("셋 가운데 어느 것인지 모르면 셋을 함께 표시해요", async () => {
  expect(await refusedFor(["business_no", "start_date", "representative_name"])).toEqual([
    "business-no",
    "business-start",
    "business-representative",
  ]);
  expect(screen.getAllByText(T.oneOfThree)).toHaveLength(3);
  expect(screen.queryByText(T.certificateHelps)).toBeNull();
});
