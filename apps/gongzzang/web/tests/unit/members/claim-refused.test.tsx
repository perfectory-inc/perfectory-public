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
import { useRefusal } from "@/components/members/refused";
import koMessages from "@/lib/i18n/ko.json";
import { needsIdentity } from "@/lib/members/identity";

const AGAIN = { name: "본인인증 다시 하기" };

function Refused({ error }: { readonly error: unknown }) {
  const refusal = useRefusal();
  return <ClaimRefused words={refusal(error, "실패")} verifyAgain={needsIdentity(error)} />;
}

async function refused(problem: Record<string, string>): Promise<string | null> {
  const fetch = async () => Response.json(problem, { status: 422 });
  const error = await ky("https://gongzzang.invalid/me", { fetch, retry: 0 }).catch((e) => e);
  render(
    <NextIntlClientProvider locale="ko" messages={koMessages}>
      <QueryClientProvider client={new QueryClient()}>
        <Refused error={error} />
      </QueryClientProvider>
    </NextIntlClientProvider>,
  );
  return screen.getByRole("alert").textContent;
}

afterEach(() => vi.clearAllMocks());

it("플랫폼의 거절은 우리 말로, 모르는 거절은 정해 둔 말로, 공짱 API 의 거절은 그 제목으로 알려요", async () => {
  const { too_many_failures } = koMessages.organization.refused;
  expect(await refused({ code: "too_many_failures", title: "플랫폼의 말" })).toBe(
    too_many_failures,
  );
  document.body.replaceChildren();
  expect(await refused({ code: "nobody_knows", title: "플랫폼의 말" })).toBe("실패");
  document.body.replaceChildren();
  expect(await refused({ title: "공짱의 말" })).toBe("공짱의 말");
  // 이름과 상관없는 거절에는 본인인증을 다시 묻지 않아요.
  expect(screen.queryByRole("button", AGAIN)).toBeNull();
  expect(membership).not.toHaveBeenCalled();
});

it.each(["name_differs", "not_verified"])(
  "%s 이면 그 자리에서 본인인증을 다시 하고 다시 신청하라고 알려요",
  async (code) => {
    verify.mockResolvedValue("handle.1");
    record.mockResolvedValue({ kind: "joined" });
    membership.mockRejectedValue(new Error("읽지 못함"));
    await refused({ code });
    fireEvent.click(await screen.findByRole("button", AGAIN));
    expect((await screen.findByRole("status")).textContent).toContain("다시 신청해 주세요");
    expect(record).toHaveBeenCalledWith("handle.1");
  },
);

it("본인인증을 받을 수 없는 동안에는 다시 하기 대신 준비 중이라고 알려요", async () => {
  membership.mockResolvedValue({ terms: { identity_ready: false } });
  await refused({ code: "not_verified" });
  expect((await screen.findByRole("status")).textContent).toBe(koMessages.identity.notReady);
  expect(screen.queryByRole("button", AGAIN)).toBeNull();
});
