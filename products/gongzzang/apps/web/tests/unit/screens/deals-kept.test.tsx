/** 적던 의뢰: 새로 고치면 그대로, 창을 닫았으면 이어서 적을지 물어요. 동의와 연락처는 남지 않아요. */

import type { DealRequestDetail } from "@perfectory/platform/member";
import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MyListing } from "@/lib/listings/mutations";
import { SignedInProvider } from "@/lib/session/signed-in";
import { Help } from "@/screens/deals/buy";
import { Agent } from "@/screens/deals/sell";
import { detailOf, NOTICE } from "../../deals";
import { held } from "../../selling";
import { answerPlatform, press, show, words } from "../../show";

const router = vi.hoisted(() => ({ push: vi.fn(), replace: vi.fn() }));
let search = "";
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  usePathname: () => "/listings",
  useSearchParams: () => new URLSearchParams(search),
}));
vi.mock("@/screens/frame/map-board", () => ({
  MapBoard: ({ children }: { children: React.ReactNode }) => children,
  MapArea: () => null,
}));
vi.mock("@/lib/api/edge-document", async () => ({
  edgeDocument: (await import("../../regions")).edgeRegions,
}));

const T = words.deals;
const G = words.sell.go;
const TERMS = {
  terms_id: "t-1",
  title: "합성 제3자 제공",
  effective_from: "2026-12-01",
  body: "합성 전문",
  kind: "third_party",
  major: false,
  recipients: [],
  refusal_right: "합성",
  refusal_consequence: "합성",
};

let member: string;
let mine: MyListing[];
let deals: DealRequestDetail[];
let sent: ReturnType<typeof answerPlatform>;

beforeEach(() => {
  sessionStorage.clear();
  localStorage.clear();
  vi.clearAllMocks();
  search = "";
  member = "m";
  mine = [];
  deals = [];
  sent = answerPlatform((call) => {
    if (call.startsWith("GET /listings?")) {
      return Response.json({ items: mine, next_page_token: null });
    }
    if (call.includes("/consent")) {
      return Response.json({ action: "deal_request", required: [TERMS], offered: [] });
    }
    const said = {
      "GET /me": { member_id: member },
      "GET /listings/one?view=mine": mine[0],
      "GET /deal-notice": { notice: NOTICE },
      "GET /me/deal-requests": { items: [], next_page_token: null },
      "GET /me/deal-requests/r1": deals[0],
      "POST /me/deal-requests": detailOf(),
    }[call];
    return said && Response.json(said);
  });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const see = (ui: React.ReactNode) => show(<SignedInProvider signedIn>{ui}</SignedInProvider>);
const asked = (title: string) => screen.findByRole("heading", { name: title });
/** 같은 창에서 새로 고쳐요. */
const reload = (ui: React.ReactNode) => {
  cleanup();
  see(ui);
};
/** 창을 닫고 새 창에서 열어요. */
const reopen = (ui: React.ReactNode) => {
  cleanup();
  sessionStorage.clear();
  see(ui);
};

/** 확인까지 적어요. */
async function written(note = "") {
  see(<Help />);
  await asked(T.help.why.title);
  fireEvent.click(screen.getByRole("radio", { name: new RegExp(T.purpose.own_use) }));
  press(G.next);
  await asked(T.help.where.title);
  fireEvent.change(screen.getByRole("textbox"), { target: { value: "가람시" } });
  fireEvent.click(await screen.findByRole("button", { name: "가람시" }));
  press(G.next);
  await asked(T.help.what.title);
  press(G.next);
  await asked(T.help.note.title);
  fireEvent.change(screen.getByRole("textbox"), { target: { value: note } });
  press(note ? G.next : G.skip);
  await asked(T.flow.check);
}
const agree = () => screen.getByRole("checkbox", { name: new RegExp(TERMS.title) });

it("새로 고치면 묻지 않고 적던 자리에서 이어지고, 동의는 다시 받아요", async () => {
  await written("크레인이 있어야 해요");
  await waitFor(() => expect(agree()).toBeTruthy());
  fireEvent.click(agree());
  expect((agree() as HTMLInputElement).checked).toBe(true);
  reload(<Help />);
  await asked(T.flow.check);
  expect(screen.getByText("크레인이 있어야 해요")).toBeTruthy();
  await waitFor(() => expect((agree() as HTMLInputElement).checked).toBe(false));
  press(T.flow.send);
  expect(sent("POST /me/deal-requests")).toEqual([]);
});

it("창을 닫았으면 이어서 적을지 묻고, 보내면 남지 않아요", async () => {
  await written();
  reopen(<Help />);
  await asked(T.flow.left.title);
  expect(screen.getByText(T.purpose.own_use)).toBeTruthy();
  press(T.flow.left.go);
  await asked(T.flow.check);
  await waitFor(() => fireEvent.click(agree()));
  press(T.flow.send);
  await waitFor(() => expect(router.push).toHaveBeenCalled());
  reopen(<Help />);
  await asked(T.help.why.title);
});

it("처음부터 새로 적으면 적던 것이 없어져요", async () => {
  await written();
  reopen(<Help />);
  await asked(T.flow.left.title);
  press(T.flow.left.new);
  await asked(T.help.why.title);
  reopen(<Help />);
  await asked(T.help.why.title);
});

it("다른 회원에게는 보이지 않고, 이레가 지나면 지워져요", async () => {
  await written();
  member = "another";
  reopen(<Help />);
  await asked(T.help.why.title);
  member = "m";
  vi.useFakeTimers({ now: Date.now() + 7 * 24 * 60 * 60 * 1000 + 1, toFake: ["Date"] });
  reopen(<Help />);
  await asked(T.help.why.title);
  expect(localStorage.getItem("gongzzang:deal:buy:m:new")).not.toContain("own_use");
});

it.each([
  "010-0000-0000 으로 전화 주세요",
  "연락은 02) 000-0000",
  "+82 10 0000 0000",
  "1500-0000 번이에요",
  "a@example.invalid 로 보내 주세요",
])("연락처가 든 말은 남기지 않고, 그렇다고 말해요: %s", async (note) => {
  await written(note);
  // The kept time is digits too: a phone number's 0000 begins a group, a time's does not.
  for (const storage of [localStorage, sessionStorage]) {
    expect(JSON.stringify({ ...storage })).not.toMatch(/(?<!\d)0000|example/);
  }
  reopen(<Help />);
  await asked(T.flow.left.title);
  expect(screen.getByText(T.flow.note.dropped)).toBeTruthy();
  press(T.flow.left.go);
  await asked(T.help.note.title);
  expect(screen.getByText(T.flow.note.dropped)).toBeTruthy();
  press(G.skip);
  await asked(T.flow.check);
});

it("숫자가 있어도 연락처가 아니면 남아요", async () => {
  await written("1000000000원 안쪽, 2027.03.01 전에, 호이스트 10t");
  reload(<Help />);
  await asked(T.flow.check);
  expect(screen.getByText(/1000000000원 안쪽/)).toBeTruthy();
});

it("고치던 의뢰는 그 의뢰에만 남고, 창을 닫으면 처음 것으로 돌아가요", async () => {
  deals = [detailOf()];
  search = "edit=r1";
  see(<Help />);
  await asked(T.flow.checkEdit);
  fireEvent.click(screen.getByRole("button", { name: new RegExp(T.row.note) }));
  await asked(T.help.note.title);
  fireEvent.change(screen.getByRole("textbox"), { target: { value: "고치던 말" } });
  reload(<Help />);
  await asked(T.help.note.title);
  expect(screen.getByDisplayValue("고치던 말")).toBeTruthy();
  reopen(<Help />);
  await asked(T.flow.checkEdit);
  expect(screen.queryByText("고치던 말")).toBeNull();
});

it("중개 맡기기도 이어지고, 고른 매물이 없어졌으면 다시 물어요", async () => {
  mine = [held({}, { publication: "published", revision: "none" })];
  see(<Agent />);
  await asked(T.agent.which.title);
  fireEvent.click(screen.getAllByRole("radio")[0] as HTMLElement);
  press(G.next);
  await asked(T.agent.note.title);
  press(G.skip);
  await asked(T.flow.check);
  reopen(<Agent />);
  await asked(T.flow.left.title);
  press(T.flow.left.go);
  await asked(T.flow.check);
  mine = [held({ listing_id: "other" }, { publication: "published", revision: "none" })];
  reload(<Agent />);
  await asked(T.agent.which.title);
});

it("매물에서 맡기러 왔으면 할 말을 적었을 때만 이어서 적을지 물어요", async () => {
  mine = [held({}, { publication: "published", revision: "none" })];
  search = "listing=one";
  see(<Agent />);
  await asked(T.flow.check);
  reopen(<Agent />);
  await asked(T.flow.check);
  fireEvent.click(screen.getByRole("button", { name: new RegExp(T.row.note) }));
  await asked(T.agent.note.title);
  fireEvent.change(screen.getByRole("textbox"), { target: { value: "서류는 있어요" } });
  reopen(<Agent />);
  await asked(T.flow.left.title);
  press(T.flow.left.go);
  await asked(T.agent.note.title);
  expect(screen.getByDisplayValue("서류는 있어요")).toBeTruthy();
});
