// @vitest-environment happy-dom
import { I18nProvider } from "@perfectory/ui";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";

import { ApiError, type DawneerClient, type StaffAccount } from "../api/client";
import { undone } from "../lib/staffAccounts";
import { StaffPage } from "./StaffPage";

afterEach(cleanup);

const ROLES = [
  { key: "Admin", display: "관리자" },
  { key: "Operator", display: "운영" },
];
const account = (n: number, more: Partial<StaffAccount> = {}): StaffAccount => ({
  user_id: String(n),
  name: `보기 ${n}`,
  email: `staff${n}@example.com`,
  state: "active",
  roles: [],
  revision: 7,
  last_admin: false,
  ...more,
});

function show(items: StaffAccount[], more: Partial<Record<keyof DawneerClient, unknown>> = {}) {
  const staffAccounts = vi.fn(async () => ({ roles: ROLES, items }));
  render(
    <I18nProvider locale="ko-KR">
      <QueryClientProvider client={new QueryClient()}>
        <StaffPage client={{ staffAccounts, ...more } as unknown as DawneerClient} />
      </QueryClientProvider>
    </I18nProvider>,
  );
  return { user: userEvent.setup({ delay: null }), staffAccounts };
}
const row = async (name: string) => {
  const found = (await screen.findByText(name)).closest("tr");
  if (!found) throw new Error(name);
  return within(found);
};
const dialog = () => within(screen.getByRole("alertdialog"));

it("changes a role only with a reason, on the revision that was seen, keeping the others", async () => {
  const setStaffRoles = vi.fn(async () => account(1));
  const { user, staffAccounts } = show([account(1, { roles: ["Operator"] })], { setStaffRoles });
  await user.click((await row("보기 1")).getByRole("checkbox", { name: "관리자" }));
  await user.click(dialog().getByRole("button", { name: "권한 주기" }));
  expect(setStaffRoles).not.toHaveBeenCalled();
  await user.type(dialog().getByRole("textbox", { name: "이유" }), "새로 맡음");
  await user.click(dialog().getByRole("button", { name: "권한 주기" }));
  expect(setStaffRoles).toHaveBeenCalledExactlyOnceWith("1", { roles: ["Operator", "Admin"], revision: 7, reason: "새로 맡음" });
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  expect(staffAccounts).toHaveBeenCalledTimes(2);
});

it("does not ask to take the last administrator away", async () => {
  const { user } = show([account(1, { roles: ["Admin"], last_admin: true })]);
  const last = await row("보기 1");
  await user.click(last.getByRole("checkbox", { name: "관리자" }));
  expect(screen.queryByRole("alertdialog")).toBeNull();
  expect(last.queryByRole("button", { name: "내보내기" })).toBeNull();
  expect(last.getByText("마지막 관리자")).toBeTruthy();
});

it("stays open on what an invitation left undone, then shows the link once", async () => {
  const answer = (failed: boolean) => ({
    account: account(9, { name: "서보기", state: "invited" }),
    steps: { account: "done", console_access: failed ? "failed" : "done", roles: "done" },
    invite_link: "https://example.com/invite/1",
    invite_expires_at: "2099-01-04T01:20:00Z",
  });
  const inviteStaff = vi.fn().mockResolvedValueOnce(answer(true)).mockResolvedValueOnce(answer(false));
  const { user } = show([], { inviteStaff });
  const open = screen.getByRole("button", { name: "직원 초대" });
  await waitFor(() => expect(open.hasAttribute("disabled")).toBe(false));
  await user.click(open);
  await user.type(dialog().getByRole("textbox", { name: "이름" }), "서보기");
  await user.type(dialog().getByRole("textbox", { name: /이메일/ }), "staff9@example.com");
  await user.click(dialog().getByRole("button", { name: "운영" }));
  await user.type(dialog().getByRole("textbox", { name: "이유" }), "새로 옴");
  await user.click(dialog().getByRole("button", { name: "초대하기" }));
  await dialog().findByText("더니어에 접속할 권한을 주지 못했습니다");
  expect(screen.queryByText("https://example.com/invite/1")).toBeNull();
  await user.click(dialog().getByRole("button", { name: "안 된 것만 다시 하기" }));
  await screen.findByText("https://example.com/invite/1");
  expect(inviteStaff.mock.calls[1]).toEqual(inviteStaff.mock.calls[0]);
  expect(inviteStaff.mock.calls[0]).toEqual([
    { name: "서보기", email: "staff9@example.com", roles: ["Operator"], reason: "새로 옴" },
  ]);
});

it("starts a let-go person's invitation with no role, and says so when no link is needed", async () => {
  const inviteStaff = vi.fn(async () => ({
    account: account(3),
    steps: { account: "done", console_access: "done", roles: "done" },
    invite_link: null,
    invite_expires_at: null,
  }));
  const { user } = show([account(3, { state: "inactive" })], { inviteStaff });
  await user.click((await row("보기 3")).getByRole("button", { name: "다시 초대하기" }));
  await user.type(dialog().getByRole("textbox", { name: "이유" }), "돌아옴");
  await user.click(dialog().getByRole("button", { name: "다시 초대하기" }));
  await screen.findByText("보기 3 직원은 쓰던 비밀번호로 들어오면 됩니다.");
  expect(inviteStaff).toHaveBeenCalledWith({ name: "보기 3", email: "staff3@example.com", roles: [], reason: "돌아옴" });
});

it("tells a let-go that may be half done from a refusal", async () => {
  const deactivateStaff = vi
    .fn()
    .mockRejectedValueOnce(new ApiError(503, "x"))
    .mockRejectedValueOnce(new ApiError(409, "x", "last_admin"));
  const { user } = show([account(2)], { deactivateStaff });
  await user.click((await row("보기 2")).getByRole("button", { name: "내보내기" }));
  await user.type(dialog().getByRole("textbox", { name: "이유" }), "그만둠");
  await user.click(dialog().getByRole("button", { name: "내보내기" }));
  expect((await dialog().findByRole("alert")).textContent).toContain("남은 것만");
  await user.click(dialog().getByRole("button", { name: "내보내기" }));
  await waitFor(() => expect(dialog().getByRole("alert").textContent).toContain("마지막 관리자"));
});

it("names every step an invitation left undone", () => {
  expect(undone({ account: "done", console_access: "done", roles: "done" })).toBeNull();
  expect(undone({ account: "failed", console_access: "failed", roles: "failed" })).toEqual({
    title: "계정을 만들지 못했습니다",
    rest: "다시 누르면 안 된 것만 합니다.",
  });
  expect(undone({ account: "done", console_access: "failed", roles: "failed" })).toEqual({
    title: "더니어에 접속할 권한과 고른 권한을 주지 못했습니다",
    rest: "계정은 됐습니다. 다시 누르면 안 된 것만 합니다.",
  });
});
