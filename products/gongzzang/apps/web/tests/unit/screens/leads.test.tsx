/** 사무소가 받은 매수 의뢰: 목록, 열면 읽음, 제안하기, 활동지역. */

import { Toasts } from "@perfectory/ui";
import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MyListing } from "@/lib/listings/mutations";
import { Areas } from "@/screens/leads/areas";
import { Lead } from "@/screens/leads/lead";
import { Leads } from "@/screens/leads/leads";
import { leadOf, NOTICE, REGION } from "../../deals";
import { held, membership } from "../../selling";
import { answerPlatform, press, refusal, show, words } from "../../show";

const router = vi.hoisted(() => ({ push: vi.fn() }));
let search = "";
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  useParams: () => ({}),
  useSelectedLayoutSegments: () => [],
  useSearchParams: () => new URLSearchParams(search),
}));
vi.mock("@/screens/frame/map-board", () => ({
  MapBoard: ({ children }: { children: React.ReactNode }) => children,
}));
vi.mock("@/lib/api/edge-document", async () => ({
  edgeDocument: (await import("../../regions")).edgeRegions,
}));

const T = words.leads;
const NEWS = [
  { notification_id: "n1", target_kind: "deal_lead", target_id: "l1" },
  { notification_id: "n2", target_kind: "listing", target_id: "other" },
];
const OFFICE = "/organizations/brokerage";
let role: string;
let memberships: () => unknown[];
let leads: Record<string, object>;
let listings: MyListing[];
let areas: { areas: string[]; version: number };
let propose: () => Response;
let sent: ReturnType<typeof answerPlatform>;

beforeEach(() => {
  vi.clearAllMocks();
  search = "";
  role = "broker";
  memberships = () => [membership("brokerage", { role })];
  leads = { "": { items: [leadOf()], next_page_token: null } };
  listings = [];
  areas = { areas: [REGION, "99888"], version: 4 };
  propose = () => Response.json({});
  sent = answerPlatform((call, body) => {
    if (call.startsWith(`GET ${OFFICE}/deal-leads`)) {
      return Response.json(leads[call.split("page_token=")[1] ?? ""]);
    }
    if (call.startsWith("PUT") && call.endsWith("/activity-areas")) {
      areas = { areas: (body as typeof areas).areas, version: areas.version + 1 };
    }
    if (call.startsWith("GET /me/notifications?")) return Response.json(NEWS);
    if (call.endsWith("/proposals")) return propose();
    const said = {
      "GET /me/memberships": memberships(),
      "GET /me/claims": [],
      "GET /deal-notice": { notice: NOTICE },
      [`GET ${OFFICE}/activity-areas`]: areas,
      [`PUT ${OFFICE}/activity-areas`]: areas,
      "GET /listings?view=organization": { items: listings, next_page_token: null },
    }[call];
    return said && Response.json(said);
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("목록", () => {
  it("활동지역이 맨 위에 있고, 의뢰는 조건과 제안한 수를 말해요", async () => {
    leads[""] = {
      items: [
        leadOf({ new: true, told_at: new Date().toISOString() }),
        leadOf({ lead_id: "l2", ended: true }),
        leadOf({
          lead_id: "l3",
          proposals: [
            {
              listing_id: "one",
              address: null,
              category: "factory",
              price_krw: 2_850_000_000,
              proposed_at: "2026-12-22T00:00:00Z",
              state: "sent",
            },
          ],
        }),
      ],
      next_page_token: null,
    };
    show(<Leads>{null}</Leads>);
    expect(await screen.findByText("가람시, 나루군")).toBeTruthy();
    expect(await screen.findByText(T.fresh)).toBeTruthy();
    expect(screen.getByText("의뢰 2개")).toBeTruthy();
    expect(screen.getByText(T.ended)).toBeTruthy();
    expect(screen.getByText("제안 1개")).toBeTruthy();
    expect(screen.getAllByText(/도착/).map((said) => said.textContent)[0]).toContain(T.cameToday);
    fireEvent.click(await screen.findByRole("button", { name: /^가람시 · 공장, 10억.*제안하지/ }));
    expect(router.push).toHaveBeenLastCalledWith("/me/leads/l1");
  });

  it("온 의뢰가 없으면 활동지역을 넓히러 가요", async () => {
    leads[""] = { items: [], next_page_token: null };
    show(<Leads>{null}</Leads>);
    expect(await screen.findByText(T.none)).toBeTruthy();
    press(T.widen);
    expect(router.push).toHaveBeenLastCalledWith("/me/leads/areas");
  });

  it("중개사무소가 아니면 인증하러 가고, 의뢰를 묻지 않아요", async () => {
    memberships = () => [membership("business")];
    show(<Leads>{null}</Leads>);
    expect(await screen.findByText(T.notOffice)).toBeTruthy();
    expect(sent(`GET ${OFFICE}/deal-leads`)).toEqual([]);
  });
});

describe("의뢰 하나", () => {
  it("뒤의 쪽에 있어도 찾아 열고, 열면 그 의뢰의 알림만 읽음이 돼요", async () => {
    leads = {
      "": { items: [leadOf({ lead_id: "l0" })], next_page_token: "next" },
      next: { items: [leadOf({ new: true })], next_page_token: null },
    };
    show(<Lead id="l1" />);
    expect(await screen.findByRole("heading", { name: "가람시 · 공장" })).toBeTruthy();
    await waitFor(() => expect(sent("POST /me/notifications/n1/read")).toHaveLength(1));
    expect(sent("POST /me/notifications/n2/read")).toEqual([]);
    press(T.lead.propose);
    expect(router.push).toHaveBeenLastCalledWith("/me/leads/l1?propose");
  });

  it("없는 의뢰는 없다고 말해요", async () => {
    show(<Lead id="nope" />);
    expect(await screen.findByText(T.lead.gone)).toBeTruthy();
  });

  it("제안한 매물의 매매가를 말하고, 이제 우리 매물이 아니면 말하지 않아요", async () => {
    const proposal = {
      category: "factory",
      proposed_at: "2026-12-22T00:00:00Z",
      state: "sent",
    } as const;
    const proposals = [
      { ...proposal, listing_id: "one", address: "가람시 다다동 12", price_krw: 2_850_000_000 },
      { ...proposal, listing_id: "two", address: "가람시 다다동 13", price_krw: null },
    ];
    leads = { "": { items: [leadOf({ proposals })], next_page_token: null } };
    show(<Lead id="l1" />);
    expect(
      await screen.findByRole("button", { name: /다다동 12.*매매 28억 5,000만/ }),
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: /다다동 13/ }).textContent).not.toContain("매매");
  });

  it("중개보조원은 보기만 해요", async () => {
    role = "assistant";
    show(<Lead id="l1" />);
    expect(await screen.findByText(T.lead.assistant)).toBeTruthy();
    expect(screen.queryByRole("button", { name: T.lead.propose })).toBeNull();
  });
});

describe("제안하기", () => {
  const P = T.propose;
  const ours = (listing_id: string, listing: object = {}, state: object = {}) =>
    held(
      {
        listing_id,
        category: "factory",
        transaction_method: "brokerage",
        sale_price_krw: 2_000_000_000,
        ...listing,
      },
      { publication: "published", revision: "none", organization_id: "brokerage", ...state },
      { address: `가람시 다다동 ${listing_id}` },
    );
  const open = () => {
    search = "propose";
    show(
      <>
        <Lead id="l1" />
        <Toasts />
      </>,
    );
  };

  it("맞는 매물이 먼저이고, 제안할 수 없는 매물은 빼요", async () => {
    listings = [
      ours("11", { sale_price_krw: 9_000_000_000 }),
      ours("12"),
      ours("13", { deal_type: "lease" }),
      ours("14", { visibility: "private" }),
      ours("15", {}, { publication: "unpublished", revision: "draft" }),
      ours("16", { transaction_method: "direct" }),
    ];
    open();
    await screen.findByText(/조건에 맞아요/);
    const text = screen.getAllByRole("radio").map((each) => each.closest("label")?.textContent);
    expect(text).toHaveLength(3);
    expect(text[0]).toContain("다다동 12");
    expect(text[1]).toContain("다다동 11");
    expect(text[1]).toContain("조건과 다른 곳이 있어요");
    expect(text[2]).toContain(P.new);
  });

  it("고르지 않으면 보내지 않고, 고르면 그 매물로 제안해요", async () => {
    listings = [ours("12")];
    open();
    await screen.findByText(/조건에 맞아요/);
    press(P.send);
    expect(await screen.findByText(P.lack)).toBeTruthy();
    expect(sent("POST /listings/12/proposals")).toEqual([]);
    fireEvent.click(screen.getByRole("radio", { name: /다다동 12/ }));
    press(P.send);
    await waitFor(() => expect(sent("POST /listings/12/proposals")).toEqual([{ lead_id: "l1" }]));
    expect(await screen.findByText(P.done)).toBeTruthy();
    expect(router.push).toHaveBeenLastCalledWith("/me/leads/l1");
  });

  it("공동중개가 켜진다고 먼저 말하고, 이미 켜진 매물이면 말하지 않아요", async () => {
    listings = [ours("12", {}, { co_brokerage: false }), ours("13", {}, { co_brokerage: true })];
    open();
    fireEvent.click(await screen.findByRole("radio", { name: /다다동 12/ }));
    expect(screen.getByText(P.agree)).toBeTruthy();
    fireEvent.click(screen.getByRole("radio", { name: /다다동 13/ }));
    expect(screen.queryByText(P.agree)).toBeNull();
  });

  it("거절되면 이유를 말하고 그대로 있어요", async () => {
    listings = [ours("12")];
    propose = () => refusal(409, "request_ended");
    open();
    fireEvent.click(await screen.findByRole("radio", { name: /다다동 12/ }));
    press(P.send);
    expect(await screen.findByText(P.failed)).toBeTruthy();
    expect(router.push).not.toHaveBeenCalled();
  });

  it("아직 올리지 않은 매물은 새로 올리고 이 의뢰로 돌아와요", async () => {
    open();
    fireEvent.click(await screen.findByRole("radio", { name: new RegExp(P.new) }));
    press(P.sendNew);
    expect(router.push).toHaveBeenLastCalledWith("/listings/new?lead=l1");
  });
});

describe("활동지역", () => {
  const A = T.area;
  const put = `PUT ${OFFICE}/activity-areas`;
  const open = () =>
    show(
      <>
        <Areas />
        <Toasts />
      </>,
    );

  it("이름으로 찾아 더하고, 시·도는 전체라고 말해요", async () => {
    open();
    fireEvent.change(await screen.findByRole("textbox", { name: A.add }), {
      target: { value: "가람" },
    });
    // 이미 있는 가람시와 나루군은 찾은 것에 없어요.
    fireEvent.click(await screen.findByRole("button", { name: "가람도 전체" }));
    await waitFor(() => expect(sent(put)).toEqual([{ areas: [REGION, "99888", "99"] }]));
    expect(await screen.findByText("활동지역에 더했어요: 가람도 전체")).toBeTruthy();
  });

  it("하나만 남으면 뺄 수 없어요", async () => {
    open();
    fireEvent.click(await screen.findByRole("button", { name: "나루군 빼기" }));
    await waitFor(() => expect(sent(put)).toEqual([{ areas: [REGION] }]));
    expect(await screen.findByText(A.last)).toBeTruthy();
    expect(screen.queryByRole("button", { name: /빼기$/ })).toBeNull();
  });

  it("중개보조원은 바꾸지 못해요", async () => {
    role = "assistant";
    open();
    expect(await screen.findByText(A.assistant)).toBeTruthy();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.queryByRole("button", { name: /빼기$/ })).toBeNull();
  });
});
