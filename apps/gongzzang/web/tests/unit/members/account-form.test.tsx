import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { HTTPError } from "ky";
import { NextIntlClientProvider } from "next-intl";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { AccountForm } from "@/components/members/account-form";
import koMessages from "@/lib/i18n/ko.json";
import type { ConsentAction } from "@/lib/members/membership";

const { findAccount, setSignIn, refresh } = vi.hoisted(() => ({
  findAccount: vi.fn(),
  setSignIn: vi.fn(),
  refresh: vi.fn(),
}));
vi.mock("next/navigation", () => ({ useRouter: () => ({ refresh }) }));
vi.mock("@/lib/auth/account", () => ({ findAccount, setSignIn, startAccountIdentity: vi.fn() }));
vi.mock("@/lib/members/identity", async (original) => ({
  ...(await original<typeof import("@/lib/members/identity")>()),
  verifyIdentity: () => Promise.resolve("a-verification"),
}));

const words = koMessages.account;
const refused = koMessages.organization.refused;

const TERMS: ConsentAction = {
  action: "membership",
  published: true,
  required: [
    {
      terms_id: "tos-1",
      kind: "terms_of_service",
      title: "이용약관",
      effective_from: "2027-01-01",
      major: true,
      body: "본문",
      recipients: [],
      refusal_right: "",
      refusal_consequence: "",
    },
  ],
  offered: [],
  identity_ready: true,
};

function show(terms: ConsentAction | null): void {
  render(
    <QueryClientProvider client={new QueryClient()}>
      <NextIntlClientProvider locale="ko" messages={koMessages}>
        <AccountForm terms={terms} />
      </NextIntlClientProvider>
    </QueryClientProvider>,
  );
}

function refusal(status: number, code: string): HTTPError {
  const error = new HTTPError(
    new Response(null, { status }),
    new Request("http://localhost/"),
    {} as never,
  );
  error.data = { code };
  return error;
}

const press = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });

describe("account form", () => {
  beforeEach(() => vi.resetAllMocks());

  it("shows who verified the e-mail they joined with, and sets the two they sign in by", async () => {
    findAccount.mockResolvedValue({ email: "me@example.com", proof: "a-proof" });
    setSignIn.mockResolvedValue(undefined);
    show(null);
    press(words.find.submit);

    expect(await screen.findByText(/me@example\.com/)).toBeTruthy();
    expect(findAccount).toHaveBeenCalledWith("a-verification", undefined);
    type(words.password, "synthetic");
    press(words.submit);
    expect(await screen.findByText(words.done)).toBeTruthy();
    expect(setSignIn).toHaveBeenCalledWith("a-proof", "me@example.com", "synthetic");
  });

  it("joins with the terms agreed to, and says what to do when the e-mail is another's", async () => {
    findAccount.mockResolvedValue({ email: null, proof: "a-proof" });
    setSignIn.mockRejectedValue(refusal(409, "email_taken"));
    show(TERMS);
    const join = screen.getByRole("button", { name: words.join.submit }) as HTMLButtonElement;
    expect(join.disabled).toBe(true);
    fireEvent.click(screen.getByRole("checkbox", { name: /\[필수\] 이용약관/ }));
    press(words.join.submit);

    await screen.findByText(words.none);
    expect(findAccount).toHaveBeenCalledWith("a-verification", ["tos-1"]);
    type(words.email, " other@example.com ");
    type(words.password, "synthetic");
    press(words.submit);
    expect((await screen.findByRole("alert")).textContent).toBe(refused.email_taken);
    // Another e-mail goes with the same proof.
    expect(screen.getByLabelText(words.email)).toBeTruthy();
  });

  it("says the password's rule from the start, and under the field why one is refused", async () => {
    findAccount.mockResolvedValue({ email: "me@example.com", proof: "a-proof" });
    setSignIn.mockRejectedValue(refusal(422, "password_common"));
    show(null);
    press(words.find.submit);
    expect(await screen.findByText(words.rule)).toBeTruthy();
    type(words.password, "qwer1234");
    press(words.submit);
    const why = await screen.findByText(refused.password_common);
    const field = screen.getByLabelText(words.password);
    expect(field.getAttribute("aria-describedby")).toBe(why.id);
    expect(document.activeElement).toBe(field);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("verifies again once the proof is over", async () => {
    findAccount.mockResolvedValue({ email: "me@example.com", proof: "a-proof" });
    setSignIn.mockRejectedValue(refusal(422, "identity_refused"));
    show(null);
    press(words.find.submit);
    await screen.findByText(/me@example\.com/);
    type(words.password, "synthetic");
    press(words.submit);
    expect(await screen.findByRole("button", { name: words.find.submit })).toBeTruthy();
    expect(screen.getByRole("alert").textContent).toBe(refused.identity_refused);
  });

  it("sends who is no member to join, and reads the terms again when they changed", async () => {
    findAccount.mockRejectedValueOnce(refusal(404, "not_a_member"));
    show(null);
    press(words.find.submit);
    expect((await screen.findByRole("alert")).textContent).toBe(refused.not_a_member);
    expect(screen.getByRole("link", { name: words.join.link }).getAttribute("href")).toBe(
      "/login/join",
    );
    expect(refresh).not.toHaveBeenCalled();
    findAccount.mockRejectedValueOnce(refusal(403, "consent_required"));
    press(words.find.submit);
    await waitFor(() => expect(refresh).toHaveBeenCalled());
  });
});
