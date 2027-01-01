/** 내 매물: 목록에서 갈라 보는 것, 다음 쪽, 그리고 매물 하나에 할 수 있는 일. */

import { Toasts } from "@perfectory/ui";
import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ListingState, MyListing } from "@/lib/listings/mutations";
import { AnswerAll } from "@/screens/sell/answer-all";
import { HandOver } from "@/screens/sell/hand-over";
import { HeldListing } from "@/screens/sell/held-listing";
import { MyListings } from "@/screens/sell/my-listings";
import { dealOf, NOTICE } from "../../deals";
import { canOf, held, landAnswer, membership, PNU, register, unit } from "../../selling";
import { answerPlatform, InView, press, refusal, show, words } from "../../show";

const router = vi.hoisted(() => ({ push: vi.fn() }));
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  useParams: () => ({}),
  useSelectedLayoutSegment: () => null,
  useSearchParams: () => new URLSearchParams(),
}));
vi.mock("@/screens/frame/map-board", () => ({
  MapBoard: ({ children }: { children: React.ReactNode }) => children,
  MapArea: () => null,
}));

const T = words.sell;

let pages: Record<string, () => Response>;
let newest: MyListing;
let step: () => Response;
let handed: () => Response;
let memberships: unknown[];
let people: unknown[];
let buildings: () => Response;
let deals: unknown[];
let sent: ReturnType<typeof answerPlatform>;

function ofOffice(call: string) {
  if (call.endsWith("/colleagues")) return Response.json(people);
  if (call.endsWith("/listing-counts")) return Response.json([{ member_id: "b", count: 2 }]);
  return handed();
}

beforeEach(() => {
  vi.clearAllMocks();
  vi.stubGlobal("IntersectionObserver", InView);
  memberships = [];
  people = [];
  pages = {};
  deals = [];
  buildings = () => Response.json(register([]));
  step = () => Response.json(newest);
  handed = () => Response.json({ count: 1 });
  sent = answerPlatform((call) => {
    const said = {
      "GET /me/memberships": memberships,
      "GET /me/claims": [],
      "GET /me/deal-requests": { items: deals, next_page_token: null },
      "GET /deal-notice": { notice: NOTICE },
      "GET /listings/one?view=mine": newest,
    }[call];
    if (said) return Response.json(said);
    if (call.includes(" /organizations/")) return ofOffice(call);
    if (call.startsWith("GET /listings?")) return pages[call.replace("GET /listings?", "")]?.();
    if (call.startsWith("POST /listings/one/") || call.startsWith("PUT /listings/one"))
      return step();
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

  it("맡긴 매물은 중개법인이 맡았다고 말해요", async () => {
    const contract = { starts_on: "2026-12-02", ends_on: "2027-03-01" };
    pages["view=mine"] = page([
      factory("one", {}, { publication: "published", revision: "none", contract }),
    ]);
    list();
    expect(await screen.findByText(T.mine.entrusted)).toBeTruthy();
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

  it("아직 안 올린 매물의 사진은 줄인 크기를 내게 온 표로 열어요", async () => {
    const key = `media/listing-photo/sha256/${"a".repeat(64)}.jpg`;
    const pass = `4102444800.${"b".repeat(64)}`;
    const photos = { items: [{ key, pass }], expires_at: "2099-01-01T00:00:00Z" };
    pages["view=mine"] = page([held({}, {}, { photos })]);
    list();
    await screen.findByRole("button", { name: /^토지 매매/ });
    expect(document.querySelector("img")?.src).toContain(
      `/media/sized/width=400,fit=scale-down,format=webp,metadata=none/${pass}/${key}`,
    );
  });

  it("꼭 말할 것이 빠진 중개 매물은 묻기 전에도 목록에서 채울 수 있어요", async () => {
    const missing = [{ field: "spaces[0].facilities.toilet_count", detail: "합성" }];
    const shown = { publication: "published", revision: "none", missing };
    pages["view=mine"] = page([
      factory("office", { transaction_method: "brokerage" }, shown),
      // 직거래 매물은 맡기려 할 때만 채워요.
      factory("own", {}, shown),
    ]);
    list();
    expect(await screen.findByText(new RegExp(T.missing.toilet_count))).toBeTruthy();
    press(T.todo.advertised);
    expect(router.push).toHaveBeenLastCalledWith("/me/listings/office?edit=advertised");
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
    const { failed, reload } = words.frame.waiting;
    expect(await screen.findByText(failed)).toBeTruthy();
    expect(screen.getByRole("button", { name: /^토지 매매/ })).toBeTruthy();
    // 모두 몇 개인지는 아직 몰라요.
    expect(screen.getByRole("radio", { name: T.mine.all })).toBeTruthy();
    press(reload);
    expect(await screen.findByRole("button", { name: /^창고 매매/ })).toBeTruthy();
    expect(screen.queryByText(failed)).toBeNull();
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
      inquiry,
    }: { listing?: object; state?: object; view?: Partial<MyListing>; inquiry?: string } = {},
  ) => {
    newest = held(listing, { publication, revision, ...state }, view);
    show(
      <>
        <HeldListing id="one" />
        <Toasts />
      </>,
      inquiry ? { inquiry } : {},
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

  it("직원이 내린 매물은 그만 내놓은 것이 아니라 무엇 때문에 내렸는지 말해요", async () => {
    const removed = { removed_at: "2026-12-25T01:00:00Z", by_report: false, report_reason: null };
    await open(["closed", "none"], {
      state: { closed_reason: "withdrawn", removed: { ...removed, reason: "합성: 사진이 달라요" } },
    });
    expect(screen.getByText(T.manage.removed.staff)).toBeTruthy();
    expect(screen.getByText("합성: 사진이 달라요")).toBeTruthy();
    expect(screen.queryByText(T.manage.closed.withdrawn)).toBeNull();
    cleanup();
    // 맡긴 매물처럼 읽기만 하는 판에서도 이유는 보여요.
    await open(["closed", "none"], {
      state: { can_edit: false, removed: { ...removed, reason: "합성: 사진이 달라요" } },
    });
    expect(screen.getByText("합성: 사진이 달라요")).toBeTruthy();
    cleanup();
    const reported = { ...removed, by_report: true, reason: null, report_reason: "wrong_price" };
    await open(["closed", "none"], {
      state: { closed_reason: "reported", removed: reported },
      view: { address: "가람시 다다동 12-3" },
      inquiry: "help@example.invalid",
    });
    expect(screen.getByText(/가격이 .*다시 올리거나 고칠 수 없어요/)).toBeTruthy();
    // 직원이 문의함의 제목만 보고 그 매물을 찾아요.
    const object = `${T.manage.removed.object} (help@example.invalid)`;
    const mail = screen.getByRole("link", { name: object }).getAttribute("href");
    expect(decodeURIComponent(mail ?? "")).toBe(
      "mailto:help@example.invalid?subject=내려간 매물 문의: 가람시 다다동 12-3 (one)",
    );
    expect(screen.queryByRole("button", { name: T.act.again })).toBeNull();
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

  it("직원이 짚은 곳은 먼저 따로 보이고, 나머지는 고치지 않아도 된다고 말해요", async () => {
    await open(["unpublished", "rejected"], {
      state: { rejection_reason: "합성", to_mend: ["price", "papers"] },
    });
    expect(screen.getByRole("heading", { name: /^2곳을 고치면/ })).toBeTruthy();
    expect(screen.getAllByText(T.manage.mendHere)).toHaveLength(2);
    expect(screen.getAllByRole("button", { name: /^가격/ })).toHaveLength(1);
    expect(screen.getAllByRole("button", { name: new RegExp(T.manage.papers) })).toHaveLength(1);
    expect(screen.getByText(T.manage.restWhat)).toBeTruthy();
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

  describe("중개법인과 함께", () => {
    const M = T.manage;
    const shown = ["published", "none"] as const;

    it("보이는 직거래 매매는 맡길 수 있고, 이미 맡긴 의뢰가 있으면 그리로 가요", async () => {
      await open(shown);
      fireEvent.click(await screen.findByRole("button", { name: new RegExp(M.entrust.title) }));
      expect(router.push).toHaveBeenLastCalledWith("/me/agent?listing=one");
      cleanup();
      deals = [dealOf({ side: "sell", listing_id: "one", status: "received" })];
      await open(shown);
      fireEvent.click(await screen.findByRole("button", { name: new RegExp(M.entrust.asked) }));
      expect(router.push).toHaveBeenLastCalledWith("/me/contact/deal/r1");
    });

    it("꼭 말할 것이 빠졌으면 맡기기 전에 그것부터 채워요", async () => {
      await open(shown, { state: { missing: [{ field: "move_in_type", detail: "합성" }] } });
      fireEvent.click(await screen.findByRole("button", { name: new RegExp(M.entrust.title) }));
      expect(router.push).toHaveBeenLastCalledWith("/me/listings/one?edit=advertised");
    });

    it("중개 매물은 빠진 것이 있으면 「네」 대신 그것을 채워요", async () => {
      const missing = [{ field: "spaces[0].facilities.directions", detail: "합성" }];
      await open(shown, { ...office, state: { asked_at: "2026-12-24T00:00:00Z", missing } });
      expect(screen.getByText(new RegExp(T.missing.directions))).toBeTruthy();
      expect(screen.queryByRole("button", { name: M.still.yes })).toBeNull();
      press(M.still.fill);
      expect(router.push).toHaveBeenLastCalledWith("/me/listings/one?edit=advertised");
    });

    it("맡긴 동안에는 읽기만 하고, 언제까지인지와 의뢰로 가는 길이 있어요", async () => {
      deals = [dealOf({ side: "sell", listing_id: "one" })];
      const contract = { starts_on: "2026-12-02", ends_on: "2027-03-01" };
      await open(shown, { state: { contract, can_edit: false } });
      expect(screen.getByText(/중개 맡김 · 2026.*2027/)).toBeTruthy();
      expect(screen.queryByRole("button", { name: T.act.close })).toBeNull();
      fireEvent.click(await screen.findByRole("button", { name: M.held.deal }));
      expect(router.push).toHaveBeenLastCalledWith("/me/contact/deal/r1");
    });

    it("사무소의 매매는 공동중개를 켜고 꺼요", async () => {
      const state = { organization_id: "brokerage" };
      memberships = [membership("brokerage", { role: "broker" })];
      await open(shown, { ...office, state });
      await screen.findByText(M.co.helpOff);
      fireEvent.click(screen.getByRole("switch"));
      await waitFor(() =>
        expect(sent("PUT /listings/one/co-brokerage")).toEqual([{ agreed: true }]),
      );
      expect(await screen.findByText(M.co.on)).toBeTruthy();
      cleanup();
      await open(shown, {
        listing: { transaction_method: "brokerage", visibility: "private" },
        state,
      });
      expect(screen.queryByRole("switch")).toBeNull();
    });

    it("중개보조원은 공동중개가 켜졌는지만 보고, 누가 바꾸는지 읽어요", async () => {
      memberships = [membership("brokerage", { role: "assistant" })];
      await open(shown, { ...office, state: { organization_id: "brokerage", co_brokerage: true } });
      expect(await screen.findByText(M.co.others)).toBeTruthy();
      const toggle = screen.getByRole<HTMLInputElement>("switch");
      expect([toggle.checked, toggle.disabled]).toEqual([true, true]);
    });

    it("아직 내놓고 있는지 물으면 답하고, 아니면 내릴지 물어요", async () => {
      await open(shown, { state: { asked_at: "2026-12-24T00:00:00Z" } });
      press(M.still.no);
      expect(screen.getByRole("dialog", { name: T.ask.close.title })).toBeTruthy();
      answer(T.ask.stay);
      step = () => Response.json({ ask_next_on: "2027-01-24", buyer_matched: true });
      press(M.still.yes);
      expect(await screen.findByText(M.still.matched)).toBeTruthy();
      expect(sent("POST /listings/one/still-offered")).toEqual([{}]);
    });
  });

  it("없는 매물은 없다고 말해요", async () => {
    newest = held();
    sent = answerPlatform(() => refusal(404, "no_listing"));
    show(<HeldListing id="one" />);
    expect(await screen.findByText(T.manage.gone)).toBeTruthy();
  });
});

describe("한 번에 답하기", () => {
  const A = T.answerAll;
  const answer = "POST /organizations/brokerage/still-offered";
  const asked = { asked_at: "2026-12-20T00:00:00Z" };
  const theirs = (listing_id: string, state: object) =>
    held(
      { listing_id, transaction_method: "brokerage", sale_price_krw: 100_000_000 },
      { organization_id: "brokerage", publication: "published", revision: "none", ...state },
      { address: `가상도 가상시 가상동 ${listing_id}` },
    );
  beforeEach(() => {
    memberships = [membership("brokerage")];
    people = [{ member_id: "m", name: "합성인", role: "representative", roster: null }];
    const items = [
      theirs("11", asked),
      theirs("12", { hidden: "unanswered" }),
      theirs("13", asked),
      theirs("14", {}),
    ];
    pages["view=mine"] = page(items);
    pages["view=organization"] = page(items);
    handed = () => Response.json({ answered: 2, ask_next_on: "2027-01-25", unfinished: [] });
  });

  it("답할 매물이 여럿이면 목록에서 한 번에 답하러 가고, 하나면 그 매물에서 답해요", async () => {
    show(<MyListings>{null}</MyListings>);
    fireEvent.click(await screen.findByRole("button", { name: A.title }));
    expect(router.push).toHaveBeenLastCalledWith("/me/listings/answer");
    cleanup();
    pages["view=mine"] = page([theirs("11", asked)]);
    show(<MyListings>{null}</MyListings>);
    await screen.findByRole("button", { name: /1억/ });
    expect(screen.queryByRole("button", { name: A.title })).toBeNull();
  });

  it("답할 때가 된 것만 모두 골라진 채로 열리고, 뺀 것은 답하지 않아요", async () => {
    show(
      <>
        <AnswerAll />
        <Toasts />
      </>,
    );
    const boxes = await screen.findAllByRole("checkbox");
    expect(boxes.map((box) => (box as HTMLInputElement).checked)).toEqual([true, true, true]);
    fireEvent.click(screen.getByRole("checkbox", { name: /13/ }));
    press(A.yes);
    await waitFor(() => expect(sent(answer)).toEqual([{ listing_ids: ["11", "12"] }]));
    await waitFor(() => expect(router.push).toHaveBeenLastCalledWith("/me/listings"));
  });

  it("빠진 것이 있어 답을 못 받은 매물은 남아서 열어 볼 수 있어요", async () => {
    const violations = [{ field: "description", detail: "합성" }];
    handed = () =>
      Response.json({
        answered: 2,
        ask_next_on: "2027-01-25",
        unfinished: [{ listing_id: "12", violations }],
      });
    show(<AnswerAll />);
    await screen.findAllByRole("checkbox");
    press(A.yes);
    const row = await screen.findByRole("link", { name: /가상동 12/ });
    expect(row.getAttribute("href")).toBe("/me/listings/12");
    expect(router.push).not.toHaveBeenCalled();
  });

  it("중개 매물이 꼭 말할 것이 빠졌으면 무엇인지 말하고 그 물음으로 가요", async () => {
    const violations = [
      { field: "move_in_type", detail: "합성" },
      { field: "spaces[0].facilities.toilet_count", detail: "합성" },
    ];
    handed = () =>
      Response.json({
        answered: 2,
        ask_next_on: "2027-01-25",
        unfinished: [{ listing_id: "12", violations }],
      });
    show(<AnswerAll />);
    await screen.findAllByRole("checkbox");
    press(A.yes);
    const row = await screen.findByRole("link", { name: /가상동 12/ });
    expect(row.getAttribute("href")).toBe("/me/listings/12?edit=advertised");
    const { move_in_type, toilet_count } = T.missing;
    expect(row.textContent).toContain(`${move_in_type}, ${toilet_count}`);
  });

  it("중개사무소가 아니면 쓸 수 없어요", async () => {
    memberships = [membership("business")];
    show(<AnswerAll />);
    expect(await screen.findByText(A.notOffice)).toBeTruthy();
  });
});

describe("담당자 바꾸기", () => {
  const H = T.handOver;
  const person = (member_id: string, name: string, role: string) => ({
    member_id,
    name,
    role,
    can: canOf("brokerage", role),
    joined_at: "2026-12-01T00:00:00Z",
    roster: null,
  });
  const BOSS = person("m", "가대표", "representative");
  const BROKER = person("b", "나소속", "broker");
  const office = (listing_id: string, owner_member_id = "m", state: object = {}) =>
    held({ listing_id }, { organization_id: "brokerage", owner_member_id, ...state });
  const give = "POST /organizations/brokerage/listing-hand-overs";
  const run = (one?: MyListing) =>
    show(
      <>
        <HandOver {...(one && { held: one })} />
        <Toasts />
      </>,
    );

  beforeEach(() => {
    memberships = [membership("brokerage")];
    people = [BOSS, BROKER, person("a", "다보조", "assistant")];
    pages["view=mine"] = page([]);
    pages["view=organization"] = page(
      [
        office("one"),
        office("two", "b"),
        office("ended", "m", { publication: "closed", revision: "none" }),
      ],
      "next",
    );
    pages["view=organization&page_token=next"] = page([office("three")]);
  });

  it("소속의 매물은 맡은 사람을 말하고, 대표는 거기서 바꾸러 가요", async () => {
    show(<MyListings>{null}</MyListings>);
    fireEvent.click(await screen.findByRole("radio", { name: T.mine.office.brokerage }));
    expect(await screen.findByText("담당 나소속")).toBeTruthy();
    press(T.mine.handOver);
    expect(router.push).toHaveBeenLastCalledWith("/me/listings/hand-over");
  });

  it("대표가 아니어도 누가 맡았는지는 보고, 바꾸지는 못해요", async () => {
    memberships = [membership("brokerage", { role: "broker" })];
    show(<MyListings>{null}</MyListings>);
    fireEvent.click(await screen.findByRole("radio", { name: T.mine.office.brokerage }));
    expect(await screen.findByText("담당 나소속")).toBeTruthy();
    expect(screen.queryByRole("button", { name: T.mine.handOver })).toBeNull();
  });

  it("매물을 맡지 못하는 분은 적은 매물이 있는 사무소의 것부터 봐요", async () => {
    memberships = [membership("brokerage", { role: "assistant" })];
    show(<MyListings>{null}</MyListings>);
    expect(await screen.findByText("담당 나소속")).toBeTruthy();
  });

  it("끝난 매물은 빼고 끝까지 읽고, 실제로 바뀌는 것만 세어 넘겨요", async () => {
    run();
    expect(await screen.findByText("가대표 님이 맡은 매물 2개")).toBeTruthy();
    expect(screen.queryByRole("radio", { name: /다보조/ })).toBeNull();
    // 아무것도 고르지 않았으면 묻는 말 바로 밑에 한 번만 말해요.
    press(H.title);
    expect(await screen.findAllByText(H.whichLack)).toHaveLength(1);
    for (const every of screen.getAllByRole("button", { name: T.pick.every }))
      fireEvent.click(every);
    press("매물 3개의 담당자 바꾸기");
    expect(await screen.findByText(H.whoLack)).toBeTruthy();
    expect(sent(give)).toEqual([]);
    fireEvent.click(screen.getByRole("radio", { name: /나소속/ }));
    // 나소속 님이 이미 맡은 하나는 세지 않아요.
    press("매물 2개의 담당자 바꾸기");
    await waitFor(() => expect(sent(give)).toEqual([{ to: "b", listing_ids: ["one", "three"] }]));
    expect(await screen.findByText("매물 1개의 담당자를 나소속 님으로 바꿨어요")).toBeTruthy();
    expect(router.push).toHaveBeenLastCalledWith("/me/listings");
  });

  it("매물 하나는 지금 맡은 사람을 빼고 고르고, 거절은 플랫폼의 말로 해요", async () => {
    const detail = "받을 분의 이용이 정지되어 있습니다. 다른 분을 골라 주세요.";
    handed = () => Response.json({ code: "taker_suspended", detail }, { status: 409 });
    run(office("one"));
    expect(await screen.findByText("지금은 가대표 님이 맡고 있어요")).toBeTruthy();
    expect(screen.queryByRole("radio", { name: /가대표/ })).toBeNull();
    fireEvent.click(await screen.findByRole("radio", { name: /나소속.*맡은 매물 2개/ }));
    press(H.title);
    expect(await screen.findByText(detail)).toBeTruthy();
    expect(router.push).not.toHaveBeenCalled();
  });

  it("넘길 사람이 없으면 초대하러 가고, 내가 대표가 아닌 매물은 바꾸지 못해요", async () => {
    people = [BOSS];
    run(office("one"));
    fireEvent.click(await screen.findByRole("button", { name: H.invite }));
    expect(router.push).toHaveBeenLastCalledWith("/me/business/brokerage/invite");
    cleanup();
    run(held());
    expect(await screen.findByText(H.notMine)).toBeTruthy();
  });
});
