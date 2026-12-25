import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { SignUpForm } from "@/components/members/sign-up-form";
import koMessages from "@/lib/i18n/ko.json";
import type { ConsentAction, ConsentTerms } from "@/lib/members/membership";

const signUpMock = vi.hoisted(() => vi.fn());
const replaceMock = vi.hoisted(() => vi.fn());

vi.mock("next/navigation", () => ({
  useRouter: () => ({ replace: replaceMock, refresh: vi.fn() }),
}));
vi.mock("@/lib/members/identity", () => ({
  verifyIdentity: () => Promise.resolve("verification"),
  identityToken: async (verification: Promise<string | null>) => (await verification) ?? "",
  identityRefusal: () => null,
}));
vi.mock("@/lib/members/membership", async (original) => ({
  ...(await original<typeof import("@/lib/members/membership")>()),
  signUp: signUpMock,
}));

const version = (terms_id: string, kind: ConsentTerms["kind"], title: string): ConsentTerms => ({
  terms_id,
  kind,
  title,
  effective_from: "2027-01-01",
  major: true,
  body: `${title} 본문`,
  recipients: [],
  refusal_right: "동의하지 않을 수 있어요.",
  refusal_consequence: "동의하지 않아도 가입할 수 있어요.",
});

const membership = (published: boolean): ConsentAction => ({
  action: "membership",
  published,
  required: published
    ? [
        version("tos-1", "terms_of_service", "이용약관"),
        version("privacy-1", "privacy_policy", "개인정보 처리방침"),
      ]
    : [],
  offered: published ? [version("marketing-1", "marketing", "마케팅 정보 받기")] : [],
  identity_ready: true,
});

function renderForm(terms: ConsentAction): void {
  const client = new QueryClient({ defaultOptions: { mutations: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <NextIntlClientProvider locale="ko" messages={koMessages} onError={() => {}}>
        <SignUpForm terms={terms} />
      </NextIntlClientProvider>
    </QueryClientProvider>,
  );
}

const box = (name: RegExp) => screen.getByRole("checkbox", { name }) as HTMLInputElement;
const submit = () =>
  screen.getByRole("button", { name: "동의하고 본인인증하기" }) as HTMLButtonElement;

describe("sign-up form", () => {
  beforeEach(() => {
    signUpMock.mockReset();
    replaceMock.mockReset();
  });

  it("is closed with a notice and no button while no terms are published", () => {
    renderForm(membership(false));
    expect(screen.getByRole("status").textContent).toBe(koMessages.membership.signUp.unpublished);
    expect(screen.queryByRole("button")).toBeNull();
    expect(screen.queryByRole("checkbox")).toBeNull();
  });

  it("asks the required terms together and the marketing choice apart, unchecked, and signs up with what was chosen", async () => {
    signUpMock.mockResolvedValue({ kind: "joined" });
    renderForm(membership(true));
    expect(box(/\[선택\] 마케팅 정보 받기/).checked).toBe(false);
    expect(screen.getByText(koMessages.membership.terms.offered)).toBeTruthy();
    expect(submit().disabled).toBe(true);

    fireEvent.click(box(/\[필수\] 이용약관/));
    expect(submit().disabled).toBe(true);
    fireEvent.click(box(new RegExp(koMessages.membership.terms.allRequired)));
    expect(box(/\[필수\] 개인정보 처리방침/).checked).toBe(true);
    expect(box(/\[선택\] 마케팅 정보 받기/).checked).toBe(false);
    expect(submit().disabled).toBe(false);

    fireEvent.click(submit());
    await waitFor(() =>
      expect(signUpMock).toHaveBeenCalledWith(["tos-1", "privacy-1"], "verification"),
    );
    await waitFor(() => expect(replaceMock).toHaveBeenCalledWith("/listings"));
  });

  it("sends the marketing choice only when it is chosen", async () => {
    signUpMock.mockResolvedValue({ kind: "joined" });
    renderForm(membership(true));
    fireEvent.click(box(new RegExp(koMessages.membership.terms.allRequired)));
    fireEvent.click(box(/\[선택\] 마케팅 정보 받기/));
    fireEvent.click(submit());
    await waitFor(() =>
      expect(signUpMock).toHaveBeenCalledWith(
        ["tos-1", "privacy-1", "marketing-1"],
        "verification",
      ),
    );
  });

  it("asks again with the new version when the terms changed in between", async () => {
    const changed: ConsentAction = {
      ...membership(true),
      required: [version("tos-2", "terms_of_service", "이용약관 (개정)")],
    };
    signUpMock.mockResolvedValue({ kind: "consentRequired", terms: changed });
    renderForm(membership(true));
    fireEvent.click(box(new RegExp(koMessages.membership.terms.allRequired)));
    fireEvent.click(submit());
    expect(await screen.findByRole("alert")).toHaveProperty(
      "textContent",
      koMessages.membership.signUp.termsChanged,
    );
    expect(box(/\[필수\] 이용약관 \(개정\)/).checked).toBe(false);
    expect(submit().disabled).toBe(true);
    expect(replaceMock).not.toHaveBeenCalled();
  });
});
