import type { ConsentAction } from "@perfectory/platform/member";
import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { HTTPError } from "ky";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import ErrorPage from "@/app/error";
import { SOCIAL_LOGOS } from "@/parts/social-button";
import { AccountScreen } from "@/screens/gate/account";
import { Invited } from "@/screens/gate/invite";
import { Login } from "@/screens/gate/login";
import { Renew } from "@/screens/gate/renew";
import { SignUp } from "@/screens/gate/sign-up";
import { ComeBack, VerifyOnce } from "@/screens/gate/verify-once";
import { LeavePanel } from "@/screens/me/leave-panel";
import { answerPlatform, press, refusal, show, words } from "../../show";

const router = vi.hoisted(() => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }));
const account = vi.hoisted(() => ({ findAccount: vi.fn(), setSignIn: vi.fn(), leave: vi.fn() }));
vi.mock("next/navigation", () => ({ useRouter: () => router, usePathname: () => "/login" }));
vi.mock("@/lib/auth/account", () => ({ ...account, startAccountIdentity: vi.fn() }));
vi.mock("@/lib/members/identity", async (original) => ({
  ...(await original<object>()),
  verifyIdentity: () => Promise.resolve("a-verification"),
}));

const T = words.gate;
const refused = words.organization.refused;
const version = (terms_id: string, kind: string, title: string) => ({
  terms_id,
  kind,
  title,
  effective_from: "2027-01-01",
  major: true,
  body: "본문",
  recipients: [],
  refusal_right: "",
  refusal_consequence: "",
});
const TERMS = {
  action: "membership",
  published: true,
  identity_ready: true,
  required: [
    version("tos-1", "terms_of_service", "이용약관"),
    version("pp-1", "privacy", "개인정보 처리방침"),
  ],
  offered: [version("mk-1", "marketing", "혜택과 소식 받기")],
} as unknown as ConsentAction;

const NUMBER = "오류 번호 8f1c2ab-ICN";
function failed(status: number, code: string): HTTPError {
  const error = new HTTPError(
    new Response(null, { status, headers: { "x-request-id": "8f1c2ab-ICN" } }),
    new Request("http://localhost/"),
    {} as never,
  );
  error.data = { code };
  return error;
}
const fill = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
const all = () => fireEvent.click(screen.getByRole("checkbox", { name: T.terms.all }));

beforeEach(() => vi.clearAllMocks());
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("로그인할 이메일과 비밀번호", () => {
  const open = (joining: boolean) =>
    show(<AccountScreen terms={TERMS} joining={joining} returnTo="/listings" />);

  it("이미 회원이면 가입한 이메일을 보이고, 그 증거로 둘을 정해요", async () => {
    account.findAccount.mockResolvedValue({ email: "me@example.com", proof: "a-proof" });
    account.setSignIn.mockResolvedValue(undefined);
    open(false);
    press(T.account.verify);
    expect(await screen.findByText(T.account.found.title)).toBeTruthy();
    expect(account.findAccount).toHaveBeenCalledWith("a-verification", undefined);
    fill(T.account.newPassword, "synthetic1");
    press(T.account.submit);
    expect(await screen.findByText(T.account.done.title)).toBeTruthy();
    expect(account.setSignIn).toHaveBeenCalledWith("a-proof", "me@example.com", "synthetic1");
  });

  it("가입은 필수 약관에 동의해야 시작하고, 남의 이메일이면 할 일을 말해요", async () => {
    account.findAccount.mockResolvedValue({ email: null, proof: "a-proof" });
    account.setSignIn.mockRejectedValue(failed(409, "email_taken"));
    open(true);
    press(T.account.join.submit);
    expect((await screen.findAllByText(T.terms.check)).length).toBeGreaterThan(0);
    expect(account.findAccount).not.toHaveBeenCalled();
    all();
    press(T.account.join.submit);
    await screen.findByText(T.account.fresh.title);
    // 선택 약관은 고르지 않으면 보내지 않아요.
    expect(account.findAccount).toHaveBeenCalledWith("a-verification", ["tos-1", "pp-1"]);
    fill(T.account.email, " other@example.com ");
    fill(T.account.password, "synthetic1");
    press(T.account.submit);
    expect(await screen.findByText(T.account.taken.title)).toBeTruthy();
    expect(account.setSignIn).toHaveBeenCalledWith("a-proof", "other@example.com", "synthetic1");
    expect(screen.getByLabelText(T.account.email).getAttribute("aria-invalid")).toBe("true");
  });

  it("비밀번호의 규칙을 처음부터 말하고, 받지 않은 이유는 그 칸 아래에 있어요", async () => {
    account.findAccount.mockResolvedValue({ email: "me@example.com", proof: "a-proof" });
    account.setSignIn.mockRejectedValue(failed(422, "password_common"));
    open(false);
    press(T.account.verify);
    expect(await screen.findByText(T.account.rule)).toBeTruthy();
    fill(T.account.newPassword, "qwer1234");
    press(T.account.submit);
    const why = await screen.findByText(refused.password_common);
    const field = screen.getByLabelText(T.account.newPassword);
    expect(field.getAttribute("aria-describedby")).toContain(
      why.closest("[id]")?.id ?? "없는 이름",
    );
    expect(screen.queryByText(NUMBER)).toBeNull();

    // 우리가 모르는 이유면 그 칸이 아니라 단추 위에서, 물을 때 말할 번호와 함께 말해요.
    account.setSignIn.mockRejectedValue(failed(422, "password_of_no_word_of_ours"));
    fill(T.account.newPassword, "synthetic2");
    press(T.account.submit);
    expect(await screen.findByText(NUMBER)).toBeTruthy();
    expect(screen.getByText(T.account.failed)).toBeTruthy();
    expect(field.getAttribute("aria-invalid")).not.toBe("true");
  });

  it("증거가 끝났으면 다시 본인인증하고, 회원이 아니면 가입으로 보내요", async () => {
    account.findAccount.mockResolvedValueOnce({ email: "me@example.com", proof: "a-proof" });
    account.setSignIn.mockRejectedValue(failed(422, "identity_refused"));
    open(false);
    press(T.account.verify);
    await screen.findByText(T.account.found.title);
    fill(T.account.newPassword, "synthetic1");
    press(T.account.submit);
    expect(await screen.findByText(refused.identity_refused)).toBeTruthy();
    account.findAccount.mockRejectedValueOnce(failed(404, "not_a_member"));
    press(T.account.verify);
    expect(await screen.findByText(refused.not_a_member)).toBeTruthy();
    expect(screen.getByRole("link", { name: T.account.join.link }).getAttribute("href")).toBe(
      "/login/join?returnTo=%2Flistings",
    );
    expect(router.refresh).not.toHaveBeenCalled();
    account.findAccount.mockRejectedValueOnce(failed(403, "consent_required"));
    press(T.account.verify);
    await waitFor(() => expect(router.refresh).toHaveBeenCalled());
  });
});

describe("가입", () => {
  it("약관이 올라오기 전에는 이유를 말하고 단추가 없어요", () => {
    show(<SignUp terms={{ ...TERMS, published: false }} next="/listings" />);
    expect(screen.getByText(T.unpublished.title)).toBeTruthy();
    expect(screen.queryByRole("button", { name: T.signUp.submit })).toBeNull();
  });

  it("선택 약관은 고를 때만 보내고, 판이 바뀌면 다시 읽어 물어요", async () => {
    const sent = answerPlatform(() => refusal(403, "consent_required"));
    show(<SignUp terms={TERMS} next="/me/business" />);
    all();
    fireEvent.click(screen.getByRole("checkbox", { name: /혜택과 소식 받기/ }));
    press(T.signUp.submit);
    await waitFor(() => expect(router.refresh).toHaveBeenCalled());
    expect(sent("POST /me")).toEqual([
      { kind: "person", consents: ["tos-1", "pp-1", "mk-1"], identity_token: "a-verification" },
    ]);
    expect(router.replace).not.toHaveBeenCalled();
  });

  it("가입하면 하던 자리로 가고, 이미 쓰던 계정이 있으면 다시 로그인이에요", async () => {
    answerPlatform(() => Response.json({}, { status: 201 }));
    show(<SignUp terms={TERMS} next="/me/business" />);
    all();
    press(T.signUp.submit);
    await waitFor(() => expect(router.replace).toHaveBeenCalledWith("/me/business"));
    cleanup();
    answerPlatform(() => refusal(409, "linked"));
    show(<SignUp terms={TERMS} next="/me/business" />);
    all();
    press(T.signUp.submit);
    expect(await screen.findByText(T.linked.title)).toBeTruthy();
  });
});

it.each([
  [
    "바뀐 약관에 동의하지 않아도",
    <Renew key="terms" terms={TERMS} days={20} next="/me" />,
    /20일 안에 다시 로그인해 본인인증하면 이 계정으로 돌아올 수 있어요/,
  ],
  [
    "본인인증하지 않아도",
    <VerifyOnce key="identity" days="none" next="/me" />,
    /탈퇴하면 이 계정으로 돌아올 수 없어요/,
  ],
])("%s 그 자리에서 탈퇴할 수 있고, 돌아올 수 있는지를 먼저 말해요", async (_who, gate, back) => {
  const assign = vi.fn();
  vi.stubGlobal("location", { ...window.location, assign });
  account.leave.mockRejectedValueOnce(failed(502, "auth/withdraw-failed"));
  account.leave.mockResolvedValueOnce("/signed-out");
  show(gate);
  const { title, failed: notTaken } = words.me.leave;
  press(title);
  const ask = within(await screen.findByRole("alertdialog"));
  expect(ask.getByText(back)).toBeTruthy();
  const leave = () => fireEvent.click(ask.getByRole("button", { name: title }));
  leave();
  expect(await ask.findByText(notTaken)).toBeTruthy();
  expect(ask.getByText(NUMBER)).toBeTruthy();
  expect(assign).not.toHaveBeenCalled();
  leave();
  await waitFor(() => expect(assign).toHaveBeenCalledWith("/signed-out"));
});

it("「내 정보」의 탈퇴도 돌아올 수 있는 날수를 서버가 준 대로 말하고, 본인인증이 없으면 그렇다고 말해요", () => {
  const member = { identity_verified: true, return_within_days: 20 };
  show(<LeavePanel />, { member });
  expect(screen.getByText("20일 안에 돌아오면 다시 보이고, 그 뒤에는 내려가요")).toBeTruthy();
  expect(screen.getByText(/^20일 안에 다시 로그인해 .* 20일이 지나면/)).toBeTruthy();
  cleanup();
  show(<LeavePanel />, { member: { ...member, identity_verified: false } });
  expect(screen.getByText(/탈퇴하면 이 계정으로 돌아올 수 없어요/)).toBeTruthy();
  expect(screen.queryByText(/20일/)).toBeNull();
});

it.each([
  ["identity_mismatch", T.comeBack.other.title],
  ["erasing", T.comeBack.erasing.title],
])("탈퇴한 계정으로 돌아오지 못한 이유(%s)를 그 화면으로 말해요", async (code, title) => {
  answerPlatform(() => refusal(code === "erasing" ? 409 : 422, code));
  show(<ComeBack until="2027년 1월 24일" next="/listings" />);
  expect(screen.getByText(/1월 24일까지 돌아올 수 있어요/)).toBeTruthy();
  press(T.comeBack.submit);
  expect(await screen.findByText(title)).toBeTruthy();
});

it("다른 회사의 계정은 로고가 있는 것만 단추가 있고, 한글 이름을 모르면 준 이름 그대로예요", () => {
  const idps = ["Kakao", "Naver", "Google"].map((name) => ({ id: name, name }));
  const login = <Login authRequest="r" returnTo="/listings" failure={null} idps={idps} />;
  const buttons = () =>
    screen.queryAllByRole("button", { name: /로 계속하기$/ }).map((one) => one.textContent);
  SOCIAL_LOGOS.clear();
  show(login);
  expect(buttons()).toEqual([]);
  expect(screen.queryByText(T.login.orEmail)).toBeNull();
  cleanup();
  for (const name of ["kakao", "google"]) SOCIAL_LOGOS.set(name, <svg aria-hidden="true" />);
  show(login);
  expect(buttons()).toEqual([`${T.login.korean.kakao}로 계속하기`, "Google로 계속하기"]);
  expect(screen.getByText(T.login.orEmail)).toBeTruthy();
});

it("틀린 비밀번호는 그 칸 아래에 말하고, 끝난 로그인은 처음부터 다시 하게 해요", () => {
  const login = { authRequest: "r", returnTo: "/listings", idps: [] };
  show(<Login {...login} failure="wrong" />);
  expect(screen.getByLabelText(T.login.password).getAttribute("aria-invalid")).toBe("true");
  expect(screen.getByText(T.login.wrong)).toBeTruthy();
  cleanup();
  show(<Login {...login} failure="gone" />);
  expect(screen.getByText(T.login.failed.gone.title)).toBeTruthy();
  expect(screen.queryByLabelText(T.login.password)).toBeNull();
  expect(screen.getByRole("button", { name: T.login.again })).toBeTruthy();
});

describe("초대", () => {
  const TO = { name: "합성 공인중개사사무소", registration_number: "9", sigungu_code: "99999" };

  it("어느 사무소인지 보이고 본인인증한 이름으로 들어가요", async () => {
    const sent = answerPlatform((call) => {
      if (call.startsWith("GET")) return Response.json(TO);
      const organization = { ...TO, organization_id: "o", kind: "brokerage", standing: "open" };
      return Response.json({ member_id: "m", role: "assistant", organization });
    });
    show(<Invited code="K7QM2XRD" name="합성회원" />);
    await screen.findByText(/합성 공인중개사사무소/);
    press(T.invite.submit);
    expect(await screen.findByText(/중개보조원\(으\)로 들어왔어요/)).toBeTruthy();
    expect(sent("GET /me/invites/K7QM2XRD").length + sent("GET /invites/K7QM2XRD").length).toBe(1);
  });

  it.each([
    ["unknown_invite", 422, "unknown"],
    ["too_many_failures", 429, "many"],
  ] as const)("쓸 수 없는 링크(%s)는 한 번만 묻고 이유를 말해요", async (code, status, stopped) => {
    let asked = 0;
    answerPlatform(() => {
      asked += 1;
      return refusal(status, code);
    });
    show(<Invited code="K7QM2XRD" name="합성회원" />);
    expect(await screen.findByText(T.invite[stopped].title)).toBeTruthy();
    expect(asked).toBe(1);
  });
});

it("오류 화면은 화면을 통째로 다시 받아요", () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const reload = vi.fn();
  vi.stubGlobal("location", { ...window.location, reload });
  show(<ErrorPage error={new Error("503")} />);
  press(T.broken.again);
  expect(reload).toHaveBeenCalled();
});
