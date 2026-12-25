/** 내 매물: 목록에서 갈라 보는 것, 다음 쪽, 그리고 매물 하나에 할 수 있는 일. */

import { Toasts } from "@perfectory/ui";
import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ListingState, MyListing } from "@/lib/listings/mutations";
import { HeldListing } from "@/screens/sell/held-listing";
import { MyListings } from "@/screens/sell/my-listings";
import { held, landAnswer, membership, PNU, register, unit } from "../../selling";
import { answerPlatform, press, refusal, show, words } from "../../show";

const router = vi.hoisted(() => ({ push: vi.fn() }));
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  useParams: () => ({}),
  useSearchParams: () => new URLSearchParams(),
}));
vi.mock("@/screens/frame/map-board", () => ({
  MapBoard: ({ children }: { children: React.ReactNode }) => children,
  MapArea: () => null,
}));

const T = words.sell;

/** 목록의 끝이 늘 보이는 화면이에요. */
class InView {
  constructor(private readonly seen: IntersectionObserverCallback) {}
  observe() {
    this.seen(
      [{ isIntersecting: true } as IntersectionObserverEntry],
      this as unknown as IntersectionObserver,
    );
  }
  unobserve() {}
  disconnect() {}
}

let pages: Record<string, () => Response>;
let newest: MyListing;
let step: () => Response;
let memberships: unknown[];
let buildings: () => Response;
let sent: ReturnType<typeof answerPlatform>;

beforeEach(() => {
  vi.clearAllMocks();
  vi.stubGlobal("IntersectionObserver", InView);
  memberships = [];
  pages = {};
  buildings = () => Response.json(register([]));
  step = () => Response.json(newest);
  sent = answerPlatform((call) => {
    if (call === "GET /me/memberships") return Response.json(memberships);
    if (call === "GET /me/claims") return Response.json([]);
    if (call.startsWith("GET /listings?")) return pages[call.replace("GET /listings?", "")]?.();
    if (call === "GET /listings/one?view=mine") return Response.json(newest);
    if (call.startsWith("POST /listings/one/") || call === "PUT /listings/one") return step();
    return landAnswer(call, buildings);
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const page =
  (items: MyListing[], next_page_token: string | null = null) =>
  () =>
    Response.json({ items, next_page_token });

describe("목록", () => {
  const list = () => show(<MyListings>{null}</MyListings>);
  const factory = (listing_id: string, listing: object = {}, state: object = {}) =>
    held({ listing_id, category: "factory", ...listing }, state);

  it("무엇을 어디서 얼마에 내놓았고 지금 어디에 있는지 말해요", async () => {
    const part = [{ pnu: PNU, floors: [{ floor_kind: "above_ground", floor_number: 7 }] }];
    pages["view=mine"] = page([factory("one", { scope: "part", spaces: part })]);
    list();
    const card = await screen.findByRole("button", { name: /^공장 매매 4억 8,000만/ });
    expect(card.getAttribute("aria-label")).toContain(T.standing.draft);
    expect(await screen.findByText(/7층/)).toBeTruthy();
  });

  it("같은 층의 호 둘은 호 번호로 갈라 봐요", async () => {
    const units = [701, 702, 703].map((ho) => unit(ho, 7));
    buildings = () => Response.json(register([], units));
    const of = (id: string, offered: typeof units) =>
      factory(id, {
        scope: "part",
        spaces: offered.map((each) => ({ pnu: PNU, unit_id: each.id })),
      });
    pages["view=mine"] = page([of("one", units.slice(0, 1)), of("two", units.slice(1))]);
    list();
    expect(await screen.findByText(/701호/)).toBeTruthy();
    expect(await screen.findByText(/702호 외 1곳/)).toBeTruthy();
  });

  it("할 일이 있는 매물에 그 단추가 있고, 상태로 골라 봐요", async () => {
    pages["view=mine"] = page([
      held({ listing_id: "back" }, { revision: "rejected", rejection_reason: "합성" }),
      held({ listing_id: "new" }),
      held({ listing_id: "out" }, { publication: "published", revision: "none" }),
    ]);
    list();
    fireEvent.click(await screen.findByRole("button", { name: T.todo.fix }));
    expect(router.push).toHaveBeenLastCalledWith("/me/listings/back");
    // 안 올린 직거래 매물의 할 일은 서류예요.
    press(T.todo.draft);
    expect(router.push).toHaveBeenLastCalledWith("/me/listings/new?papers");
    fireEvent.click(screen.getByRole("radio", { name: /^보임 1/ }));
    await waitFor(() => expect(screen.queryByRole("button", { name: T.todo.fix })).toBeNull());
    expect(screen.getAllByRole("button", { name: /^토지 매매/ })).toHaveLength(1);
  });

  it("다음 쪽을 못 읽어도 앞의 것은 남고, 다시 불러와요", async () => {
    let tried = 0;
    pages["view=mine"] = page([held({ listing_id: "first" })], "second");
    pages["view=mine&page_token=second"] = () => {
      tried += 1;
      return tried === 1
        ? refusal(503, "unavailable")
        : page([held({ listing_id: "older", category: "warehouse" })])();
    };
    list();
    expect(await screen.findByText(T.mine.moreFailed)).toBeTruthy();
    expect(screen.getByRole("button", { name: /^토지 매매/ })).toBeTruthy();
    // 모두 몇 개인지는 아직 몰라요.
    expect(screen.getByRole("radio", { name: T.mine.all })).toBeTruthy();
    press(T.mine.again);
    expect(await screen.findByRole("button", { name: /^창고 매매/ })).toBeTruthy();
    expect(screen.queryByText(T.mine.moreFailed)).toBeNull();
    expect(screen.getByRole("radio", { name: `${T.mine.all} 2` })).toBeTruthy();
  });

  it("사무소가 휴업이면 왜 안 보이는지 말하고, 함께 올린 매물도 봐요", async () => {
    memberships = [membership("brokerage", { standing: "suspended" })];
    pages["view=mine"] = page([]);
    pages["view=organization"] = page([
      held({}, { publication: "published", revision: "none", hidden: "organization_paused" }),
    ]);
    list();
    expect(await screen.findByText(T.mine.none.own)).toBeTruthy();
    fireEvent.click(await screen.findByRole("radio", { name: T.mine.office.brokerage }));
    expect(await screen.findByText(/매물 1개가 안 보여요/)).toBeTruthy();
  });
});

describe("매물 하나", () => {
  type Stands = readonly [ListingState["publication"], ListingState["revision"]];
  const open = async (
    [publication, revision]: Stands,
    {
      listing = {},
      state = {},
      view,
    }: { listing?: object; state?: object; view?: Partial<MyListing> } = {},
  ) => {
    newest = held(listing, { publication, revision, ...state }, view);
    show(
      <>
        <HeldListing id="one" />
        <Toasts />
      </>,
    );
    await screen.findByRole("heading", { name: /4억 8,000만/ });
  };
  const office = { listing: { transaction_method: "brokerage" } };
  const answer = (name: string) =>
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name }));

  it.each([
    [["published", "in_review"], "withdraw", "withdraw"],
    [["unpublished", "in_review"], "withdraw", "withdraw"],
    [["published", "draft"], "revert", "discard"],
    [["published", "rejected"], "revert", "discard"],
    [["closed", "draft"], "discard", "discard"],
    [["unpublished", "rejected"], "discard", "discard"],
    [["unpublished", "draft"], "discard", "discard"],
  ] as const)("%s 인 것의 고친 내용은 한 번 더 묻고 거둬요(%s)", async (stands, name, made) => {
    await open(stands);
    press(T.act[name]);
    expect(screen.getByRole("dialog", { name: T.ask[name].title })).toBeTruthy();
    expect(sent(`POST /listings/one/${made}`)).toEqual([]);
    answer(T.ask[name].yes);
    await waitFor(() => expect(sent(`POST /listings/one/${made}`)).toHaveLength(1));
    const done = name === "revert" ? T.done.revert : T.done[made];
    expect(await screen.findByText(done)).toBeTruthy();
  });

  it.each(["none", "draft", "in_review", "rejected"] as const)(
    "보이는 매물은 고친 것이 %s 여도 이유를 골라 내려요",
    async (revision) => {
      await open(["published", revision]);
      press(T.act.close);
      answer(T.ask.close.sold);
      await waitFor(() => expect(sent("POST /listings/one/close")).toEqual([{ reason: "sold" }]));
    },
  );

  it("그만 내놓는 것은 거래된 것과 다르게 남고, 그대로 두면 아무것도 하지 않아요", async () => {
    await open(["published", "none"]);
    press(T.act.close);
    answer(T.ask.stay);
    // 닫히는 동안에는 눌리지 않아요.
    await waitFor(() => expect(screen.getByRole("dialog").closest("[inert]")).toBeTruthy());
    expect(sent("POST /listings/one/close")).toEqual([]);
    press(T.act.close);
    answer(T.ask.close.withdrawn);
    await waitFor(() =>
      expect(sent("POST /listings/one/close")).toEqual([{ reason: "withdrawn" }]),
    );
  });

  it("신고로 내린 매물은 이유만 보이고 다시 올리거나 고칠 수 없어요", async () => {
    await open(["closed", "none"], { state: { closed_reason: "reported" } });
    expect(screen.getByText(T.manage.closed.reported)).toBeTruthy();
    expect(screen.queryByRole("button", { name: T.act.again })).toBeNull();
    expect(screen.queryByRole("button", { name: /^가격/ })).toBeNull();
  });

  it("주소가 아직 없으면 확인하고 있다고 말해요", async () => {
    await open(["published", "none"], { view: { address: null } });
    expect(await screen.findByText(words.find.card.addressWait)).toBeVisible();
  });

  it("직원이 확인하는 동안에는 고칠 수 없어요", async () => {
    await open(["unpublished", "in_review"]);
    expect(screen.queryByRole("button", { name: /^가격/ })).toBeNull();
  });

  it("돌려보낸 매물은 이유를 보이고, 같은 내용의 새 판을 만들어 다시 보내요", async () => {
    await open(["unpublished", "rejected"], {
      state: { rejection_reason: "합성: 등기부가 흐려요" },
    });
    expect(screen.getByText("합성: 등기부가 흐려요")).toBeTruthy();
    press(T.act.submitAgain);
    await waitFor(() => expect(sent("POST /listings/one/submit")).toHaveLength(1));
    expect(sent("PUT /listings/one")).toHaveLength(1);
  });

  it("빠진 답이 있으면 보내지 않고 그 물음부터 물어요", async () => {
    await open(["unpublished", "draft"], {
      listing: { ...office.listing, category: "factory", scope: "part", spaces: [] },
    });
    press(T.act.publish);
    expect(router.push).toHaveBeenLastCalledWith("/me/listings/one?edit=part");
    expect(sent("POST /listings/one/publish")).toEqual([]);
  });

  it("무엇을 내놓는지 없는 옛 매물은 그 줄을 짚고, 답한 매물과 토지는 짚지 않아요", async () => {
    await open(["published", "none"], { listing: { category: "factory", scope: undefined } });
    expect(screen.getByText(T.manage.scopeUnsaid)).toBeTruthy();
    cleanup();
    await open(["published", "none"]);
    expect(screen.queryByText(T.manage.scopeUnsaid)).toBeNull();
  });

  it("거절된 일은 플랫폼의 말로 이유를 말해요", async () => {
    const detail = "신고를 확인해 내린 매물이라 다시 올릴 수 없어요";
    step = () => Response.json({ code: "taken_down", detail }, { status: 403 });
    await open(["unpublished", "draft"], office);
    press(T.act.publish);
    expect(await screen.findByText(detail)).toBeTruthy();
  });

  it("그사이 새 판이 됐으면 그렇다고 말하고 다시 읽어요", async () => {
    step = () => Response.json({ code: "version_changed", detail: "합성" }, { status: 412 });
    await open(["unpublished", "draft"], office);
    const reads = () => sent("GET /listings/one?view=mine").length;
    const before = reads();
    press(T.act.publish);
    expect(await screen.findByText(T.notSaved.moved)).toBeTruthy();
    await waitFor(() => expect(reads()).toBeGreaterThan(before));
  });

  it("없는 매물은 없다고 말해요", async () => {
    newest = held();
    sent = answerPlatform(() => refusal(404, "no_listing"));
    show(<HeldListing id="one" />);
    expect(await screen.findByText(T.manage.gone)).toBeTruthy();
  });
});
