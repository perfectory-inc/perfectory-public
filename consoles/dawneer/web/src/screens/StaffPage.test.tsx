// @vitest-environment happy-dom
import { I18nProvider } from "@perfectory/ui";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";

import { ApiError, type DawneerClient, type StaffAccount, type StaffInvited } from "../api/client";
import { undone } from "../lib/staffAccounts";
import { StaffPage } from "./StaffPage";

afterEach(cleanup);

const ROLES = [
  { key: "Admin", display: "관리자" },
  { key: "Operator", display: "운영" },
  { key: "DealAgent", display: "의뢰 담당" },
];
const account = (n: number, more: Partial<StaffAccount> = {}): StaffAccount => ({
  user_id: String(n),
  name: `보기 ${n}`,
  email: `staff${n}@example.com`,
  state: "active",
  roles: [],
  revision: "on:Operator",
  last_admin: false,
  ...more,
});

function show(items: StaffAccount[], more: Partial<Record<keyof DawneerClient, unknown>> = {}) {
  const staffAccounts = vi.fn(async () => ({ roles: ROLES, items }));
  render(
    <I18nProvider locale="ko-KR">
      <QueryClientProvider client={new QueryClient()}>
        <StaffPage client={{ staffAccounts, dealAssignees: async () => [], releaseDeals: async () => ({ released: 0 }), ...more } as unknown as DawneerClient} />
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
  expect(setStaffRoles).toHaveBeenCalledExactlyOnceWith("1", { roles: ["Operator", "Admin"], revision: "on:Operator", reason: "새로 맡음" });
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  expect(staffAccounts).toHaveBeenCalledTimes(2);
});

it("locks the last administrator, and says why before anything is pressed", async () => {
  show([account(1, { roles: ["Admin"], last_admin: true })]);
  const last = await row("보기 1");
  expect(last.getByRole<HTMLInputElement>("checkbox", { name: "관리자" }).disabled).toBe(true);
  expect(last.getByRole<HTMLInputElement>("checkbox", { name: "운영" }).disabled).toBe(false);
  expect(last.queryByRole("button", { name: "내보내기" })).toBeNull();
  expect(last.getByText(/다른 관리자를 먼저 더하세요/)).toBeTruthy();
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
  await dialog().findByText("일부만 됐습니다");
  expect(dialog().getByText("안 됨").closest("div")?.textContent).toContain("더니어 접속");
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

it("gives a person another name, once it is another", async () => {
  const renameStaff = vi.fn(async () => account(2, { name: "보기 둘" }));
  const { user } = show([account(2)], { renameStaff });
  await user.click((await row("보기 2")).getByRole("button", { name: "고치기" }));
  await user.type(dialog().getByRole("textbox", { name: "이유" }), "잘못 적음");
  await user.click(dialog().getByRole("button", { name: "저장하기" }));
  expect(renameStaff).not.toHaveBeenCalled();
  const name = dialog().getByRole("textbox", { name: "이름" });
  await user.clear(name);
  await user.type(name, "보기 둘");
  await user.click(dialog().getByRole("button", { name: "저장하기" }));
  expect(renameStaff).toHaveBeenCalledExactlyOnceWith("2", "보기 둘", "잘못 적음");
});

it("calls a person without a name by their address until one is written", async () => {
  const renameStaff = vi.fn(async () => account(2));
  const inviteStaff = vi.fn(async () => new Promise(() => {}));
  const nameless = { name: null };
  const { user } = show([account(2, nameless), account(3, { ...nameless, state: "inactive" })], { renameStaff, inviteStaff });
  const line = await row("staff2@example.com");
  await user.click(line.getByRole("button", { name: "이름 적기" }));
  expect(dialog().getByText("staff2@example.com 직원의 이름을 적습니까?")).toBeTruthy();
  await user.type(dialog().getByRole("textbox", { name: "이름" }), "보기 둘");
  await user.type(dialog().getByRole("textbox", { name: "이유" }), "처음 적음");
  await user.click(dialog().getByRole("button", { name: "저장하기" }));
  expect(renameStaff).toHaveBeenCalledExactlyOnceWith("2", "보기 둘", "처음 적음");
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());

  await user.click((await row("staff3@example.com")).getByRole("button", { name: "다시 초대하기" }));
  await user.type(dialog().getByRole("textbox", { name: "이름" }), "보기 셋");
  await user.type(dialog().getByRole("textbox", { name: "이유" }), "돌아옴");
  await user.click(dialog().getByRole("button", { name: "다시 초대하기" }));
  expect(inviteStaff).toHaveBeenCalledExactlyOnceWith({ name: "보기 셋", email: "staff3@example.com", roles: [], reason: "돌아옴" });
});

it("says who may make a link when an administrator may not", async () => {
  const staffPasswordLink = vi.fn().mockRejectedValue(new ApiError(403, "x"));
  const { user } = show([account(2)], { staffPasswordLink });
  await user.click((await row("보기 2")).getByRole("button", { name: "비밀번호 다시 정하기" }));
  await user.type(dialog().getByRole("textbox", { name: "이유" }), "잊음");
  await user.click(dialog().getByRole("button", { name: "링크 만들기" }));
  expect((await dialog().findByRole("alert")).textContent).toContain("데이터를 고치는 권한도 있는 직원");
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

it("leaves the requests of who goes to no one, after they are let go", async () => {
  const said: string[] = [];
  const deactivateStaff = vi.fn(async () => said.push("gone"));
  const releaseDeals = vi.fn(async () => {
    said.push("released");
    return { released: 3 };
  });
  const dealAssignees = async () => (said.includes("released") ? [] : [{ staff_id: "2", open: 3 }]);
  const { user } = show([account(2, { roles: ["DealAgent"] })], { deactivateStaff, releaseDeals, dealAssignees });
  expect(await (await row("보기 2")).findByText("3건")).toBeTruthy();
  expect((await row("보기 2")).queryByRole("button", { name: "돌려놓기" })).toBeNull();
  await user.click((await row("보기 2")).getByRole("button", { name: "내보내기" }));
  expect(dialog().getByText("맡은 의뢰 3건은 「맡은 사람 없음」으로 돌아갑니다.")).toBeTruthy();
  await user.type(dialog().getByRole("textbox", { name: "이유" }), "그만둠");
  await user.click(dialog().getByRole("button", { name: "내보내기" }));
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  expect(said).toEqual(["gone", "released"]);
  expect(releaseDeals).toHaveBeenCalledExactlyOnceWith("2");
  expect(await (await row("보기 2")).findByText("없음")).toBeTruthy();
});

it("keeps the requests of who is no longer an agent in sight, with a button for them", async () => {
  let open = 2;
  const releaseDeals = vi
    .fn()
    .mockRejectedValueOnce(new ApiError(503, "x"))
    .mockImplementation(async () => {
      open = 0;
      return { released: 2 };
    });
  const dealAssignees = async () => (open ? [{ staff_id: "2", open }] : []);
  let roles = ["DealAgent"];
  const setStaffRoles = vi.fn(async () => (roles = []));
  const staffAccounts = async () => ({ roles: ROLES, items: [account(2, { roles })] });
  const { user } = show([], { staffAccounts, setStaffRoles, releaseDeals, dealAssignees });
  await user.click((await row("보기 2")).getByRole("checkbox", { name: "의뢰 담당" }));
  await user.type(dialog().getByRole("textbox", { name: "이유" }), "다른 일을 맡음");
  await user.click(dialog().getByRole("button", { name: "권한 빼기" }));
  // The right is gone though the requests are not yet: the dialog does not say that it failed.
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  expect(setStaffRoles).toHaveBeenCalledOnce();
  await user.click(await (await row("보기 2")).findByRole("button", { name: "돌려놓기" }));
  await user.click(dialog().getByRole("button", { name: "돌려놓기" }));
  expect(await (await row("보기 2")).findByText("없음")).toBeTruthy();
  expect(releaseDeals).toHaveBeenCalledTimes(2);
});

it("names every step an invitation left undone", () => {
  const invited = (steps: StaffInvited["steps"], state: StaffAccount["state"] = "invited", invite_link: string | null = null) =>
    undone({ account: account(1, { state }), steps, invite_link });
  const done = { account: "done", console_access: "done", roles: "done" } as const;
  expect(invited(done, "invited", "https://example.com/invite/1")).toBeNull();
  expect(invited(done, "active")).toBeNull();
  const parts = (console_access: boolean, roles: boolean) => [["계정", true], ["더니어 접속", console_access], ["권한", roles]];
  expect(invited(done)).toEqual([...parts(true, true), ["초대 링크", false]]);
  expect(invited({ account: "done", console_access: "failed", roles: "failed" })).toEqual(parts(false, false));
});
