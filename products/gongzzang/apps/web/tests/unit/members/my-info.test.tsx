import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { expect, it, vi } from "vitest";
import { Leave, MyInfo } from "@/components/members/my-info";
import koMessages from "@/lib/i18n/ko.json";

const { contact, leave } = vi.hoisted(() => ({
  contact: vi.fn(),
  leave: vi.fn(),
}));
vi.mock("@/lib/members/my-info", () => ({
  MY_CONTACT_KEY: ["contact"],
  fetchMyContact: contact,
  leave,
}));

const { change, leave: leaveWords } = koMessages.myInfo;

function show(children: React.ReactNode): void {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  render(
    <QueryClientProvider client={client}>
      <NextIntlClientProvider locale="ko" messages={koMessages}>
        {children}
      </NextIntlClientProvider>
    </QueryClientProvider>,
  );
}

it("이메일은 본인인증하고 바꾸는 화면으로 가요", async () => {
  contact.mockResolvedValue({ name: "합성 회원", phone: "01000000000", email: "me@example.com" });
  show(<MyInfo />);
  expect(await screen.findByText("me@example.com")).toBeTruthy();
  expect(screen.getByRole("link", { name: change }).getAttribute("href")).toBe("/login/password");
});

it("탈퇴는 한 번 더 묻고, 접수되지 않으면 그 자리에서 말해요", async () => {
  leave.mockRejectedValue(new Error("502"));
  show(<Leave />);
  fireEvent.click(screen.getByRole("button", { name: leaveWords.open }));
  expect(leave).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: leaveWords.submit }));
  await waitFor(() => expect(screen.getByRole("alert").textContent).toBe(leaveWords.error));
});
