import { fireEvent, screen } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import ReportPanel from "@/screens/find/report-panel";
import { answerPlatform, press, refusal, show } from "@/tests/show";

const ID = "00000000-0000-7000-8000-000000000001";
const { push, truncate, post, signedIn } = vi.hoisted(() => ({
  push: vi.fn(),
  truncate: vi.fn(),
  post: vi.fn(),
  signedIn: vi.fn(() => true),
}));
vi.mock("next/navigation", () => ({ usePathname: () => "/listings" }));
vi.mock("@/lib/panel/use-panel-stack", () => ({
  usePanelStack: () => ({
    stack: { v: 1, entries: [{ kind: "listing" }, { kind: "report" }, { kind: "report" }] },
    push,
    truncate,
  }),
}));
vi.mock("@/lib/session/signed-in", () => ({ useSignedIn: signedIn, isSignedIn: () => false }));
vi.mock("@/lib/http/post-page", () => ({ usePostPage: () => ({ sending: false, post }) }));

const REPORTS = `POST /listings/${ID}/reports`;
const answering = (answer?: Response) =>
  answerPlatform((call) => (call === REPORTS ? answer : refusal(404, "no_such_listing")));

beforeEach(() => {
  vi.clearAllMocks();
  signedIn.mockReturnValue(true);
});

it("goes on with the reason picked, by way of the login for one who is not signed in", () => {
  answering();
  const next = { kind: "report", id: `${ID}-wrong_price`, view: "summary" };
  const { unmount } = show(<ReportPanel id={ID} />);
  press("가격이 달라요");
  expect(push).toHaveBeenLastCalledWith(next);
  expect(post).not.toHaveBeenCalled();
  unmount();
  signedIn.mockReturnValue(false);
  show(<ReportPanel id={ID} />);
  press("가격이 달라요");
  expect(push).toHaveBeenLastCalledWith(next);
  expect(post).toHaveBeenCalledOnce();
});

it("sends the reason alone, and goes back to the listing", async () => {
  const sent = answering(Response.json({ report_id: ID }, { status: 201 }));
  show(<ReportPanel id={`${ID}-wrong_price`} />);
  press("신고하기");
  expect(await screen.findByText("신고했어요")).toBeVisible();
  expect(sent(REPORTS)).toEqual([{ reason: "wrong_price", memo: null }]);
  press("매물로 돌아가기");
  expect(truncate).toHaveBeenCalledWith(1);
});

it("asks for words when the reason is none of those named", async () => {
  const sent = answering(Response.json({ report_id: ID }, { status: 201 }));
  show(<ReportPanel id={`${ID}-other`} />);
  press("신고하기");
  expect(await screen.findByText("무엇이 잘못됐는지 적어 주세요")).toBeVisible();
  expect(sent(REPORTS)).toEqual([]);
  fireEvent.change(screen.getByRole("textbox"), { target: { value: " 합성 이유 " } });
  press("신고하기");
  expect(await screen.findByText("신고했어요")).toBeVisible();
  expect(sent(REPORTS)).toEqual([{ reason: "other", memo: "합성 이유" }]);
});

it.each([
  [403, "own_listing", "내가 올린 매물은 신고할 수 없어요"],
  [409, "report_waits", "이미 신고한 매물이에요"],
  [429, "too_many_reports", "오늘은 더 신고할 수 없어요"],
])("says why it was not taken: %i %s", async (status, code, said) => {
  answering(refusal(status, code));
  show(<ReportPanel id={`${ID}-wrong_price`} />);
  press("신고하기");
  expect(await screen.findByText(said)).toBeVisible();
});

it("keeps what was written when it could not be sent", async () => {
  answering(refusal(503, "unavailable"));
  show(<ReportPanel id={`${ID}-wrong_price`} />);
  fireEvent.change(screen.getByRole("textbox"), { target: { value: "합성 글" } });
  press("신고하기");
  expect(await screen.findByText("신고를 보내지 못했어요")).toBeVisible();
  expect(screen.getByRole("textbox")).toHaveValue("합성 글");
});
