import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react";
import ky from "ky";
import { NextIntlClientProvider } from "next-intl";
import { afterEach, expect, it, vi } from "vitest";

const verify = vi.fn();
const record = vi.fn();
const membership = vi.fn();
vi.mock("next/navigation", () => ({ useRouter: () => ({}) }));
vi.mock("@/lib/members/identity", async (original) => ({
  ...(await original<object>()),
  verifyIdentity: () => verify(),
}));
vi.mock("@/lib/members/membership", () => ({
  recordIdentity: (token: string) => record(token),
  fetchMembership: () => membership(),
}));

import { ClaimRefused } from "@/components/members/claim-refused";
import koMessages from "@/lib/i18n/ko.json";

const AGAIN = { name: "본인인증 다시 하기" };

async function refused(type: string) {
  const fetch = async () =>
    Response.json({ type: `https://gongzzang.invalid/${type}`, title: "사유" }, { status: 422 });
  const error = await ky("https://gongzzang.invalid/me", { fetch, retry: 0 }).catch((e) => e);
  render(
    <NextIntlClientProvider locale="ko" messages={koMessages}>
      <QueryClientProvider client={new QueryClient()}>
        <ClaimRefused error={error} fallback="실패" />
      </QueryClientProvider>
    </NextIntlClientProvider>,
  );
  expect(screen.getByRole("alert").textContent).toBe("사유");
}

afterEach(() => vi.clearAllMocks());

it("이름과 상관없는 거절에는 본인인증을 다시 묻지 않아요", async () => {
  await refused("business-not-found");
  expect(screen.queryByRole("button", AGAIN)).toBeNull();
  expect(membership).not.toHaveBeenCalled();
});

it.each(["identity-name-mismatch", "identity-not-verified"])(
  "%s 이면 그 자리에서 본인인증을 다시 하고 다시 신청하라고 알려요",
  async (type) => {
    verify.mockResolvedValue("handle.1");
    record.mockResolvedValue({ kind: "joined" });
    membership.mockRejectedValue(new Error("읽지 못함"));
    await refused(type);
    fireEvent.click(await screen.findByRole("button", AGAIN));
    expect((await screen.findByRole("status")).textContent).toContain("다시 신청해 주세요");
    expect(record).toHaveBeenCalledWith("handle.1");
  },
);

it("본인인증을 받을 수 없는 동안에는 다시 하기 대신 준비 중이라고 알려요", async () => {
  membership.mockResolvedValue({ terms: { identity_ready: false } });
  await refused("identity-not-verified");
  expect((await screen.findByRole("status")).textContent).toBe(koMessages.identity.notReady);
  expect(screen.queryByRole("button", AGAIN)).toBeNull();
});
