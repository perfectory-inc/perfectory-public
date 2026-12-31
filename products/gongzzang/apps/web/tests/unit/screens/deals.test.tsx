/** 의뢰: 찾기와 팔기를 맡기기, 의뢰 하나에서 답하고 그만두기, 직거래 매물 하나를 맡기기. */

import type { DealNotice, DealRequestDetail } from "@perfectory/platform/member";
import { Toasts } from "@perfectory/ui";
import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MyListing } from "@/lib/listings/mutations";
import { SignedInProvider } from "@/lib/session/signed-in";
import { Help } from "@/screens/deals/buy";
import { Deal } from "@/screens/deals/deal";
import EntrustPanel from "@/screens/deals/entrust-panel";
import { Agent } from "@/screens/deals/sell";
import { useTold } from "@/stores/told";
import { detailOf, NOTICE, noticeAt, REGION, sentListing } from "../../deals";
import { held } from "../../selling";
import { answerPlatform, press, refusal, show, words } from "../../show";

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
const TERMS = {
  terms_id: "t-1",
  title: "합성 제3자 제공",
  effective_from: "2026-12-01",
  body: "합성 전문",
  kind: "third_party",
  major: false,
  recipients: [],
  refusal_right: "합성: 고르지 않아도 돼요",
  refusal_consequence: "합성: 의뢰할 수 없어요",
};

let notice: () => Response;
let deals: DealRequestDetail[];
let mine: MyListing[];
let required: unknown[];
let photos: MyListing["photos"];
let make: () => Response | Promise<Response>;
let sent: ReturnType<typeof answerPlatform>;

beforeEach(() => {
  sessionStorage.clear();
  localStorage.clear();
  vi.clearAllMocks();
  search = "";
  useTold.setState({ deal: null } as never);
  notice = () => Response.json({ notice: NOTICE });
  deals = [];
  mine = [];
  required = [];
  photos = null;
  make = () => Response.json(detailOf(), { status: 201 });
  sent = answerPlatform((call) => {
    if (call.startsWith("GET /deal-notice")) return notice();
    if (/^POST .me.deal-requests/.test(call)) return make();
    if (/^(GET|PUT) .me.deal-requests./.test(call)) return Response.json(deals[0]);
    if (call.startsWith("GET /listings?")) {
      return Response.json({ items: mine, next_page_token: null });
    }
    if (call.startsWith("GET /me/consent") || call.startsWith("GET /consent")) {
      return Response.json({ action: "deal_request", required, offered: [] });
    }
    const said = {
      "GET /me": { member_id: "m" },
      "GET /me/deal-requests": { items: deals.map((each) => each.request), next_page_token: null },
      "GET /listings/one?view=mine": mine[0],
      "GET /listings/one": held({ category: "factory" }, {}, { state: undefined as never, photos }),
    }[call];
    return said && Response.json(said);
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const see = (ui: React.ReactNode) =>
  show(
    <SignedInProvider signedIn>
      {ui}
      <Toasts />
    </SignedInProvider>,
  );
const asked = (title: string) => screen.findByRole("heading", { name: title });
const G = words.sell.go;

describe("공장 찾기 도움받기", () => {
  const answered = async () => {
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
    press(G.skip);
    await asked(T.flow.check);
  };

  it("찾고 있는 의뢰가 있으면 그리로 가지만, 하나 더 하러 왔으면 그것을 읽어 두었어도 물어요", async () => {
    deals = [detailOf()];
    const Visits = () => {
      const [at, go] = useState("");
      search = at;
      return (
        <>
          <Help key={at} />
          <button type="button" onClick={() => go("more")}>
            하나 더
          </button>
        </>
      );
    };
    see(<Visits />);
    await waitFor(() => expect(router.replace).toHaveBeenCalledTimes(1));
    press("하나 더");
    await asked(T.help.why.title);
    expect(router.replace).toHaveBeenCalledTimes(1);
  });

  it("답하지 않으면 넘어가지 않고, 다 답하면 본 요율의 판과 함께 보내고 지도로 가요", async () => {
    see(<Help />);
    await asked(T.help.why.title);
    press(G.next);
    expect(await screen.findByText(T.help.why.lack)).toBeTruthy();
    await answered();
    expect(screen.getAllByText(/매매가의 0.9%/).length).toBeGreaterThan(0);
    press(T.flow.send);
    await waitFor(() =>
      expect(sent("POST /me/deal-requests")).toEqual([
        {
          purpose: "own_use",
          conditions: {
            regions: [REGION],
            categories: [],
            price_min_krw: null,
            price_max_krw: null,
            land_area_min_m2: null,
            land_area_max_m2: null,
            building_area_min_m2: null,
            building_area_max_m2: null,
          },
          note: null,
          notice_version: 7,
        },
      ]),
    );
    await waitFor(() => expect(useTold.getState().deal).toBe("r1"));
    expect(router.push).toHaveBeenLastCalledWith(expect.stringMatching(/^\/listings/));
  });

  it("동의할 것이 있으면 동의한 뒤에만 보내요", async () => {
    required = [TERMS];
    see(<Help />);
    await answered();
    press(T.flow.send);
    expect(sent("POST /me/deal-requests")).toEqual([]);
    fireEvent.click(screen.getByRole("checkbox", { name: new RegExp(TERMS.title) }));
    press(T.flow.send);
    await waitFor(() => expect(sent("POST /me/deal-requests")).toHaveLength(1));
  });

  it("요율이 그사이 바뀌었으면 다시 보고 보내요", async () => {
    make = () => refusal(409, "notice_changed");
    see(<Help />);
    await answered();
    notice = () => Response.json({ notice: noticeAt(0.8, 8) });
    press(T.flow.send);
    expect(await screen.findByText(T.refused.notice_changed)).toBeTruthy();
    expect((await screen.findAllByText(/매매가의 0.8%/)).length).toBeGreaterThan(0);
    make = () => Response.json(detailOf());
    press(T.flow.send);
    await waitFor(() =>
      expect(sent("POST /me/deal-requests").at(-1)).toMatchObject({ notice_version: 8 }),
    );
  });

  it("찾는 의뢰가 이미 있으면 그 의뢰로 가고, 의뢰를 받지 않으면 묻기 전에 말해요", async () => {
    deals = [detailOf()];
    see(<Help />);
    await waitFor(() => expect(router.replace).toHaveBeenCalledWith("/me/contact/deal/r1"));
    cleanup();
    deals = [];
    notice = () => Response.json({ notice: null });
    see(<Help />);
    expect(await screen.findByText(T.closed.title)).toBeTruthy();
  });
});

describe("의뢰 고치기", () => {
  beforeEach(() => {
    search = "edit=r1";
  });
  // 동의할 것을 읽는 동안에는 누를 수 없어요.
  const change = async () => {
    await asked(T.flow.checkEdit);
    await waitFor(() => {
      press(T.flow.sendEdit);
      expect(sent("PUT /me/deal-requests/r1")).toHaveLength(1);
    });
    await waitFor(() => expect(router.push).toHaveBeenCalledWith("/me/contact/deal/r1"));
  };

  it("찾는 의뢰를 고치면 고쳤다고 하고 그 의뢰로 돌아가요", async () => {
    deals = [detailOf()];
    see(<Help />);
    await change();
  });

  it("파는 의뢰를 고치면 고쳤다고 하고 그 의뢰로 돌아가요", async () => {
    deals = [detailOf({ side: "sell", listing_id: "one", contract: null })];
    mine = [held({}, { publication: "published", revision: "none" })];
    see(<Agent />);
    await change();
  });
});

describe("의뢰 하나", () => {
  const D = T.deal;
  const got = (listings: DealRequestDetail["listings"], request = {}) => {
    deals = [detailOf(request, listings)];
    make = () => Response.json(deals[0]);
    see(<Deal id="r1" />);
  };
  const DIRECT = sentListing("one", {
    card: { ...sentListing("one").card, handled_by: "direct" } as never,
  });

  it("받은 매물에 답하고, 볼 수 없게 된 매물은 그렇다고 말해요", async () => {
    got([sentListing("one"), sentListing("gone", { card: null })]);
    expect(await screen.findByText("받은 매물 1개")).toBeTruthy();
    expect(screen.getByText(D.got.gone)).toBeTruthy();
    press(D.got.visit);
    await waitFor(() =>
      expect(sent("POST /me/deal-requests/r1/answers")).toEqual([
        { listing_id: "one", answer: "visit" },
      ]),
    );
  });

  it("누른 답은 서비스가 답하기 전에 보이고, 거절되면 되돌아가며 이유를 말해요", async () => {
    got([sentListing("one")]);
    let refuse = () => {};
    make = () =>
      new Promise((answer) => {
        refuse = () => answer(refusal(500, "internal"));
      });
    fireEvent.click(await screen.findByRole("button", { name: D.got.no }));
    expect(await screen.findByText(D.got.said.no)).toBeTruthy();
    refuse();
    expect(await screen.findByText(T.refused.other)).toBeTruthy();
    expect(screen.queryByText(D.got.said.no)).toBeNull();
  });

  it("모두에게 보이지 않는 매물도 받은 손님에게는 사진이 보여요", async () => {
    const key = `media/listing-photo/sha256/${"a".repeat(64)}.jpg`;
    const pass = `4102444800.${"b".repeat(64)}`;
    photos = { items: [{ key, pass }], expires_at: "" };
    const card = { ...sentListing("one").card, not_public: true } as never;
    got([sentListing("one", { card })]);
    await waitFor(() =>
      expect(document.querySelector("img")?.src).toContain(`,metadata=none/${pass}/${key}`),
    );
  });

  it("직거래 매물은 누가 얼마를 내는지 보고 나서 맡겨요", async () => {
    got([DIRECT]);
    fireEvent.click(await screen.findByRole("button", { name: D.got.contact }));
    const ask = await screen.findByRole("dialog", { name: T.how.title });
    expect(within(ask).getByText("사는 분만 매매가의 0.9%")).toBeTruthy();
    fireEvent.click(within(ask).getByRole("button", { name: /^중개 맡기기/ }));
    await waitFor(() =>
      expect(sent("POST /me/deal-requests/r1/answers")).toEqual([
        { listing_id: "one", answer: "broker", notice_version: 7 },
      ]),
    );
  });

  it("그만 찾을지는 한 번 더 물어요", async () => {
    got([]);
    fireEvent.click(await screen.findByRole("button", { name: D.stop.buy }));
    const ask = await screen.findByRole("dialog", { name: D.stop.askBuy });
    expect(sent("POST /me/deal-requests/r1/end")).toEqual([]);
    fireEvent.click(within(ask).getByRole("button", { name: D.stop.buy }));
    await waitFor(() => expect(sent("POST /me/deal-requests/r1/end")).toHaveLength(1));
  });

  it("아직 찾는지 물었으면 답할 수 있어요", async () => {
    got([], { asked_at: "2026-12-24T00:00:00Z" });
    fireEvent.click(await screen.findByRole("button", { name: D.still.yes }));
    await waitFor(() => expect(sent("POST /me/deal-requests/r1/still-looking")).toHaveLength(1));
  });

  it("끝난 의뢰에는 답할 것이 없고 다시 찾기만 있어요", async () => {
    got([DIRECT], { status: "ended", end_reason: "withdrawn", ended_at: "2026-12-24T00:00:00Z" });
    fireEvent.click(await screen.findByRole("button", { name: D.retry.buy }));
    expect(router.push).toHaveBeenLastCalledWith("/me/help?like=r1");
    expect(screen.queryByRole("button", { name: D.stop.buy })).toBeNull();
  });
});

describe("직거래 매물 하나를 맡기기", () => {
  const one = () => see(<EntrustPanel id="one" />);

  it("찾는 의뢰가 없으면 그 매물의 지역과 종류로 새 의뢰를 만들어요", async () => {
    one();
    expect(await screen.findByText(NOTICE.words.one.points[0]?.text ?? "")).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: T.flow.send }));
    await waitFor(() =>
      expect(sent("POST /me/deal-requests")).toEqual([
        {
          listing_id: "one",
          notice_version: 7,
          purpose: "undecided",
          conditions: { regions: [REGION], categories: ["factory"] },
        },
      ]),
    );
  });

  it("동의할 것이 있으면 동의한 뒤에만 보내요", async () => {
    required = [TERMS];
    one();
    const agree = await screen.findByRole("checkbox", { name: new RegExp(TERMS.title) });
    press(T.flow.send);
    expect(sent("POST /me/deal-requests")).toEqual([]);
    fireEvent.click(agree);
    press(T.flow.send);
    await waitFor(() => expect(sent("POST /me/deal-requests")).toHaveLength(1));
  });

  it("파는 분이 중개법인의 연락을 받지 않으면 맡길 수 없고 직접 연락해요", async () => {
    notice = () => Response.json({ notice: { ...NOTICE, direct_only: true } satisfies DealNotice });
    one();
    fireEvent.click(await screen.findByRole("button", { name: T.entrust.talk }));
    expect(router.push).toHaveBeenLastCalledWith("/me/contact/new?listing=one");
    expect(screen.queryByRole("button", { name: T.flow.send })).toBeNull();
  });
});

describe("중개 맡기기", () => {
  it("동의할 것이 있으면 동의한 뒤에만 맡겨요", async () => {
    required = [TERMS];
    mine = [held({}, { publication: "published", revision: "none" })];
    see(<Agent />);
    await asked(T.agent.which.title);
    fireEvent.click(screen.getAllByRole("radio")[0] as HTMLElement);
    press(G.next);
    await asked(T.agent.note.title);
    press(G.skip);
    await asked(T.flow.check);
    press(T.flow.send);
    expect(sent("POST /me/deal-requests")).toEqual([]);
    fireEvent.click(screen.getByRole("checkbox", { name: new RegExp(TERMS.title) }));
    press(T.flow.send);
    await waitFor(() => expect(sent("POST /me/deal-requests")).toHaveLength(1));
  });

  it("보이는 내 직거래 매매를 골라 맡겨요", async () => {
    mine = [
      held({}, { publication: "published", revision: "none" }),
      held({ listing_id: "wait" }, { revision: "in_review" }),
    ];
    see(<Agent />);
    await asked(T.agent.which.title);
    expect(screen.getAllByRole("radio")).toHaveLength(2);
    fireEvent.click(screen.getAllByRole("radio")[0] as HTMLElement);
    press(G.next);
    await asked(T.agent.note.title);
    press(G.skip);
    await asked(T.flow.check);
    press(T.flow.send);
    await waitFor(() =>
      expect(sent("POST /me/deal-requests")).toEqual([
        { listing_id: "one", purpose: "plain", conditions: {}, note: null, notice_version: 7 },
      ]),
    );
  });

  it("꼭 말할 것이 빠진 매물은 그것부터 채우러 가요", async () => {
    const missing = [{ field: "move_in_type", detail: "합성" }];
    mine = [held({}, { publication: "published", revision: "none", missing })];
    see(<Agent />);
    await asked(T.agent.which.title);
    fireEvent.click(screen.getAllByRole("radio")[0] as HTMLElement);
    press(G.next);
    expect(router.push).toHaveBeenLastCalledWith("/me/listings/one?edit=advertised");
    expect(sent("POST /me/deal-requests")).toEqual([]);
  });

  it("맡긴 매물에 고치던 것이 있으면 무엇을 해야 담당자가 맡는지 말해요", async () => {
    deals = [detailOf({ side: "sell", listing_id: "one", contract: null })];
    mine = [held({}, { publication: "published", revision: "draft" })];
    see(<Deal id="d-1" />);
    expect(await screen.findByText(T.deal.mine.left.draft)).toBeTruthy();
  });
});
