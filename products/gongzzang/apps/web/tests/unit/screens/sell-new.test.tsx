/** 매물 올리기: 누가 올릴 수 있는지, 답을 다 하면 무엇을 보내고 어디로 가는지, 못 보냈을 때 무엇이 남는지. */

import { Toasts } from "@perfectory/ui";
import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BLANK } from "@/lib/listings/answers";
import { NewListing, newDraft } from "@/screens/sell/new-listing";
import { ADDRESS, landAnswer, membership, PNU } from "../../selling";
import {
  answerPlatform,
  choose,
  notPhoto,
  openPhotos,
  press,
  refusal,
  show,
  words,
} from "../../show";

const router = vi.hoisted(() => ({ push: vi.fn() }));
let search = "";
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  useSearchParams: () => new URLSearchParams(search),
}));
vi.mock("@/screens/frame/map-board", () => ({
  MapBoard: ({ children }: { children: React.ReactNode }) => children,
  MapArea: () => null,
}));
const upload = vi.hoisted(() => vi.fn());
vi.mock("@/lib/listings/photos", () => ({ uploadPhoto: upload }));

const T = words.sell;
const NEW_DRAFT = newDraft("m");
const TERMS = {
  terms_id: "t-1",
  title: "합성 제3자 제공",
  effective_from: "2026-12-01",
  body: "합성 전문",
  kind: "third_party",
  major: false,
  recipients: [],
  refusal_right: "합성: 고르지 않아도 돼요",
  refusal_consequence: "합성: 그대로 올라가요",
};
const LAND = {
  answers: {
    ...BLANK,
    category: "land",
    deal_type: "sale",
    places: [{ pnu: PNU, utilities: {}, spaces: [] }],
    sale_price_krw: 480_000_000,
  },
  step: "check",
  fixing: false,
};
const FACTORY = {
  ...LAND,
  answers: {
    ...LAND.answers,
    category: "factory",
    scope: "all",
    places: [{ pnu: PNU, utilities: {}, spaces: [{ pnu: PNU, building_register_key: "99999-1" }] }],
  },
};
const MADE = { listing: { listing_id: "made", version: 1 } };

let memberships: unknown[];
let unread: boolean;
let offered: unknown[];
let restricted: Record<string, { restricted_until: string; reasons: string[]; told: string[] }>;
let make: () => Response;
let keys: (string | null)[];
let sent: ReturnType<typeof answerPlatform>;

const restriction = (call: string) => {
  const [, organization] = /^GET \/organizations\/(.+)\/posting-restriction$/.exec(call) ?? [];
  if (!organization) return undefined;
  return Response.json(
    restricted[organization] ?? { restricted_until: null, reasons: [], told: [] },
  );
};

/** 동네 이름을 못 읽는 날. */
const noDong = (call: string) =>
  unread && call.includes("regions:lookup") ? refusal(503, "unavailable") : undefined;

beforeEach(() => {
  vi.clearAllMocks();
  sessionStorage.clear();
  localStorage.clear();
  search = "";
  memberships = [membership("business")];
  offered = [];
  unread = false;
  restricted = {};
  make = () => Response.json(MADE, { status: 201 });
  keys = [];
  sent = answerPlatform((call) => {
    if (call === "GET /me/memberships") return Response.json(memberships);
    if (call === "GET /me/claims") return Response.json([]);
    if (call.includes("/consent")) {
      if (call.startsWith("GET")) {
        return Response.json({ action: "direct_listing", required: [], offered });
      }
      return undefined;
    }
    if (call.startsWith("POST /listings?")) return make();
    if (call === "POST /listings/made/publish") return Response.json(MADE);
    return restriction(call) ?? noDong(call) ?? landAnswer(call);
  });
  // 열쇠는 머리글에 실려요.
  const answered = globalThis.fetch;
  vi.stubGlobal("fetch", (address: string, init: RequestInit = {}) => {
    const key = new Headers(init.headers).get("idempotency-key");
    if (key) keys.push(key);
    return answered(address, init);
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const begin = (draft?: object) => {
  if (draft) sessionStorage.setItem(NEW_DRAFT, JSON.stringify(draft));
  return show(<NewListing />);
};
const asked = (title: string) => screen.findByRole("heading", { name: title });
const pick = (name: string) =>
  fireEvent.click(screen.getByRole("radio", { name: new RegExp(`^${name}`) }));
const posts = (office = "business") => sent(`POST /listings?organization_id=${office}`);

describe("올릴 수 없을 때", () => {
  it("소속이 없으면 사업자 인증으로 보내요", async () => {
    memberships = [];
    begin();
    expect(await asked(T.why.none)).toBeTruthy();
    press(T.why.verify);
    expect(router.push).toHaveBeenCalledWith("/me/business");
  });

  it.each([
    [membership("brokerage", { standing: "paused" }), T.why.paused],
    [membership("business", { standing: "closed" }), T.why.closed],
  ])("%# 이유를 말하고 물음은 보이지 않아요", async (office, why) => {
    memberships = [office];
    begin();
    expect(await asked(why)).toBeTruthy();
    expect(screen.queryByRole("button", { name: T.go.next })).toBeNull();
  });
});

it("중개보조원도 사무소의 매물을 올려요", async () => {
  memberships = [membership("brokerage", { role: "assistant" })];
  begin();
  expect(await asked(T.step.kind)).toBeTruthy();
});

describe("신고로 막혔을 때", () => {
  const until = {
    restricted_until: "2099-01-10T00:00:00Z",
    reasons: ["fake_listing", "other"],
    told: ["사진이 다른 곳입니다"],
  };
  it("묻기 전에 언제까지인지 말해요", async () => {
    restricted = { business: until };
    begin();
    expect(await screen.findByText(/^2099년 1월 10일까지/)).toBeTruthy();
    expect(screen.getByText(/막은 이유: 없는 매물·미끼 매물, 사진이 다른 곳입니다$/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: T.why.verify })).toBeNull();
  });

  it("가장 먼저 풀리는 곳을 말하고, 「기타」는 사유로 말하지 않아요", async () => {
    memberships = [membership("brokerage"), membership("business")];
    restricted = {
      brokerage: { restricted_until: "2099-03-01T00:00:00Z", reasons: ["wrong_price"], told: [] },
      business: { ...until, reasons: ["other"], told: [] },
    };
    begin();
    expect(await screen.findByText(/^2099년 1월 10일까지/)).toBeTruthy();
    expect(screen.getByText(T.why.restrictedWhat)).toBeTruthy();
  });

  it("막히지 않은 곳이 있으면 그곳으로 물어요", async () => {
    memberships = [membership("brokerage"), membership("business")];
    restricted = { brokerage: until };
    begin(LAND);
    expect(await asked(T.step.check)).toBeTruthy();
    press(T.go.submit);
    await waitFor(() => expect(posts()).toHaveLength(1));
  });
});

describe("적다가 창을 닫았을 때", () => {
  const DAY = 24 * 60 * 60 * 1000;
  const closed = (days: number, of = NEW_DRAFT) =>
    localStorage.setItem(of, JSON.stringify({ ...LAND, at: Date.now() - days * DAY }));

  it("이어서 올릴지 묻고, 적던 물음에서 이어져요", async () => {
    closed(1);
    begin();
    expect(await asked(T.left.title)).toBeTruthy();
    press(T.left.go);
    expect(await asked(T.step.check)).toBeTruthy();
  });

  it("올라가던 사진은 남지 않았다고, 다시 고를 때까지 말해요", async () => {
    const step = { ...LAND, step: "photo", uploading: 2, at: Date.now() };
    localStorage.setItem(NEW_DRAFT, JSON.stringify(step));
    begin();
    expect(await screen.findByText(T.photo.lost)).toBeTruthy();
    press(T.left.go);
    await asked(T.step.photo);
    expect(screen.getByText(T.photo.lost)).toBeTruthy();
    openPhotos();
    upload.mockResolvedValue("a");
    fireEvent.change(document.querySelector('input[type="file"]') as Element, {
      target: { files: [new File(["photo"], "a.jpg", { type: "image/jpeg" })] },
    });
    await screen.findByRole("button", { name: /^대표 사진/ });
    expect(screen.queryByText(T.photo.lost)).toBeNull();
    await waitFor(() =>
      expect(JSON.parse(localStorage.getItem(NEW_DRAFT) ?? "{}").uploading).toBe(0),
    );
  });

  it("동네 이름을 못 읽어도 고를 때의 주소로 말해요", async () => {
    unread = true;
    const [place] = LAND.answers.places;
    const places = [{ ...place, label: "합성시 가상동 12-3" }];
    const left = { ...LAND, answers: { ...LAND.answers, places }, at: Date.now() };
    localStorage.setItem(NEW_DRAFT, JSON.stringify(left));
    begin();
    await asked(T.left.title);
    expect(await screen.findByText("합성시 가상동 12-3")).toBeTruthy();
  });

  it("처음부터 새로 올리면 적던 것이 없어져요", async () => {
    closed(1);
    const first = begin();
    await asked(T.left.title);
    press(T.left.new);
    await asked(T.step.kind);
    first.unmount();
    sessionStorage.clear();
    begin();
    expect(await asked(T.step.kind)).toBeTruthy();
  });

  it.each([
    ["오래된 것", 8, NEW_DRAFT],
    ["다른 회원의 것", 1, newDraft("other")],
  ])("%s은 묻지 않아요", async (_, days, of) => {
    closed(days, of);
    begin();
    expect(await asked(T.step.kind)).toBeTruthy();
  });
});

describe("묻는 차례", () => {
  it("답하지 않으면 넘어가지 않고, 다 답하면 그대로 보내고 소유 확인으로 가요", async () => {
    offered = [TERMS];
    begin();
    await asked(T.step.kind);
    press(T.go.next);
    expect(await screen.findByText(T.lacks.category)).toBeTruthy();
    pick("공장");
    pick("임대");
    press(T.go.next);

    await asked(T.step.address);
    fireEvent.change(await screen.findByRole("textbox", { name: T.address.find }), {
      target: { value: "가상로 1" },
    });
    fireEvent.click(await screen.findByRole("button", { name: "가상로 1" }));
    await screen.findByText(ADDRESS);
    press(T.go.next);

    await asked(T.step.scope.lease);
    pick(T.scope.lease.all);
    press(T.go.next);

    await asked(T.step.price.lease);
    const amount = (name: string, value: string) =>
      fireEvent.change(screen.getByRole("textbox", { name: new RegExp(`^${name}`) }), {
        target: { value },
      });
    amount("보증금", "0");
    amount("월세", "0");
    press(T.go.next);
    expect(await screen.findByText(T.lacks.lease_free)).toBeTruthy();
    amount("월세", "5000000");
    press(T.go.next);

    // 없어도 되는 물음은 건너뛰어요.
    await asked(T.step.photo);
    press(T.go.skip);
    await asked(T.step.text);
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "합성 설명" } });
    press(T.go.next);
    await asked(T.step.open);
    pick("인증 사업자");
    press(T.go.next);
    await asked(T.step.facility);
    press(T.go.skip);

    await asked(T.step.check);
    // 동의는 고르지 않은 채로 묻고, 고르지 않아도 올라가요.
    const agree = await screen.findByRole("checkbox", { name: new RegExp(TERMS.title) });
    expect(agree).toHaveProperty("checked", false);
    fireEvent.click(agree);
    press(T.go.submit);
    await waitFor(() => expect(router.push).toHaveBeenCalledWith("/me/listings/made?papers"));
    expect(posts()).toEqual([
      expect.objectContaining({
        category: "factory",
        deal_type: "lease",
        scope: "all",
        deposit_krw: 0,
        monthly_rent_krw: 5_000_000,
        visibility: "verified_business",
        parcels: [{ pnu: PNU }],
        spaces: [{ pnu: PNU, building_register_key: "99999-1" }],
      }),
    ]);
    expect(sent("POST /me/consents")).toEqual([{ terms_id: "t-1", given: true }]);
    // 올린 답은 다음 매물에 남지 않아요.
    expect(sessionStorage.getItem(NEW_DRAFT)).toBeNull();
    expect(localStorage.getItem(NEW_DRAFT)).toBeNull();
  });

  it("적은 줄을 누르면 그 물음만 고치고 돌아와요", async () => {
    begin(LAND);
    await asked(T.step.check);
    press(/^가격/);
    await asked(T.step.price.sale);
    fireEvent.change(screen.getByRole("textbox", { name: /^매매가/ }), {
      target: { value: "500000000" },
    });
    press(T.go.fixed);
    await asked(T.step.check);
    expect(screen.getAllByText(/5억/).length).toBeGreaterThan(0);
  });
});

describe("사무소의 매물", () => {
  beforeEach(() => {
    memberships = [membership("brokerage")];
  });

  it("검토 없이 바로 올리고, 제3자 제공은 묻지 않아요", async () => {
    offered = [TERMS];
    begin(LAND);
    expect(await screen.findByText("합성 중개 이름으로 올려요")).toBeTruthy();
    expect(screen.queryByRole("checkbox")).toBeNull();
    press(T.go.submit);
    await waitFor(() => expect(router.push).toHaveBeenCalledWith("/me/listings"));
    expect(sent("POST /listings/made/publish")).toHaveLength(1);
  });

  it("매매는 공동중개를 고를 수 있고, 의뢰에 제안하러 왔으면 그 의뢰로 돌아가요", async () => {
    search = "lead=l1";
    begin({ ...LAND, step: "open", fixing: true });
    fireEvent.click(await screen.findByRole("checkbox", { name: /공동중개를 해요/ }));
    press(T.go.fixed);
    await asked(T.step.check);
    press(T.go.submit);
    await waitFor(() => expect(router.push).toHaveBeenCalledWith("/me/leads/l1?propose"));
    expect(sent("PUT /listings/made/co-brokerage")).toEqual([{ agreed: true }]);
  });

  const F = words.listings;
  const toilets = (value: string) =>
    fireEvent.change(screen.getByRole("textbox", { name: /^화장실/ }), { target: { value } });

  it("건물이면 입주와 출입구 방향, 화장실 수를 다 적어야 넘어가고, 비어 있으면 입주는 채워져요", async () => {
    begin({ ...FACTORY, step: "price" });
    await asked(T.step.price.sale);
    press(T.go.next);
    await asked(T.step.advertised);
    press(T.go.next);
    for (const lack of ["move_in", "directions", "toilet_count"] as const) {
      expect(await screen.findByText(T.lacks[lack])).toBeTruthy();
    }
    choose(T.terms.user, F.values.OccupancyKind.vacant);
    await waitFor(() => expect(screen.queryByText(T.lacks.move_in)).toBeNull());
    choose(F.fields.directions, F.values.directions.south);
    toilets("0");
    fireEvent.click(screen.getByRole("checkbox", { name: T.advertised.violation }));
    press(T.go.next);
    await asked(T.step.photo);
    cleanup();

    begin({ ...JSON.parse(sessionStorage.getItem(NEW_DRAFT) ?? ""), step: "check" });
    await asked(T.step.check);
    press(T.go.submit);
    await waitFor(() => expect(posts("brokerage")).toHaveLength(1));
    const [body] = posts("brokerage");
    expect(body).toMatchObject({
      occupancy: { kind: "vacant" },
      move_in_type: "immediate",
      spaces: [
        {
          facilities: { directions: ["south"], toilet_count: 0 },
          violation_on_register: true,
        },
      ],
    });
    expect(body).not.toHaveProperty("advertises");
  });

  it("마지막에 사무소의 이름으로 바꾸면 빠진 것부터 묻고 돌아와요", async () => {
    memberships = [membership("business"), membership("brokerage")];
    begin(FACTORY);
    await asked(T.step.check);
    expect(screen.queryByText(T.check.advertised)).toBeNull();
    pick("합성 중개");
    expect(await screen.findByText(T.check.advertised)).toBeTruthy();
    press(T.go.next);
    await asked(T.step.advertised);
    choose(T.terms.moveIn, F.values.MoveInType.immediate);
    choose(F.fields.directions, F.values.directions.east);
    toilets("2");
    press(T.go.fixed);
    await asked(T.step.check);
    press(T.go.submit);
    await waitFor(() => expect(posts("brokerage")).toHaveLength(1));
    expect(sent("POST /listings/made/publish")).toHaveLength(1);
  });

  it("임대나 비공개 매물에는 공동중개가 없고, 중개보조원에게는 묻지 않아요", async () => {
    begin({ ...LAND, answers: { ...LAND.answers, visibility: "private" }, step: "open" });
    await asked(T.step.open);
    expect(screen.queryByRole("checkbox", { name: /공동중개를 해요/ })).toBeNull();
    cleanup();
    memberships = [membership("brokerage", { role: "assistant" })];
    begin({ ...LAND, step: "open" });
    await asked(T.step.open);
    expect(screen.queryByRole("checkbox", { name: /공동중개를 해요/ })).toBeNull();
  });

  it("소속이 둘이면 고른 이름으로 올려요", async () => {
    memberships = [membership("brokerage"), membership("business")];
    begin(LAND);
    await asked(T.step.check);
    pick("합성 상회");
    expect(await screen.findByText("합성 상회 이름으로 올려요")).toBeTruthy();
    press(T.go.submit);
    await waitFor(() => expect(posts("business")).toHaveLength(1));
  });
});

describe("못 보냈을 때", () => {
  it("같은 것은 같은 열쇠로 다시 보내고, 고친 것은 새 열쇠로 보내요", async () => {
    make = () => refusal(503, "unavailable");
    begin(LAND);
    await asked(T.step.check);
    press(T.go.submit);
    expect(await screen.findByText(T.notSaved.failed)).toBeTruthy();
    press(T.go.submit);
    await waitFor(() => expect(keys).toHaveLength(2));
    expect(keys[1]).toBe(keys[0]);
    await waitFor(() => screen.getByRole("button", { name: T.go.submit }));
    press(/^가격/);
    fireEvent.click(await screen.findByRole("checkbox", { name: T.negotiable }));
    press(T.go.fixed);
    await asked(T.step.check);
    press(T.go.submit);
    await waitFor(() => expect(keys).toHaveLength(3));
    expect(keys[2]).not.toBe(keys[0]);
  });

  it("서버가 옛 양식이라 거절하면 새로 고쳐 달라고 하고, 새로 고친 뒤 적던 것이 그대로 나와요", async () => {
    const reload = vi.fn();
    vi.stubGlobal("location", { ...window.location, reload });
    make = () => Response.json({ code: "bad_fields", detail: "합성: 모르는 칸" }, { status: 422 });
    const { unmount } = begin(LAND);
    await asked(T.step.check);
    press(T.go.submit);
    expect(await screen.findByText(T.notSaved.older)).toBeTruthy();
    press(T.notSaved.renew);
    expect(reload).toHaveBeenCalled();
    unmount();

    begin();
    await asked(T.step.check);
    expect(screen.getAllByText(/4억 8,000만/).length).toBeGreaterThan(0);
    // 새 화면도 거절되면 다시 새로 고치라고 하지 않고 서버의 말을 보여요.
    press(T.go.submit);
    expect(await screen.findByText("합성: 모르는 칸")).toBeTruthy();
    expect(screen.queryByRole("button", { name: T.notSaved.renew })).toBeNull();
  });
});

it("적다가 화면이 멈춰도, 다시 열면 적던 것이 그대로 나와요", async () => {
  const { unmount } = begin({ ...LAND, step: "price" });
  await asked(T.step.price.sale);
  fireEvent.change(screen.getByRole("textbox", { name: /^매매가/ }), {
    target: { value: "510000000" },
  });
  // 오류 화면이 이 화면의 자리에 서고, 「다시 열기」는 화면을 통째로 다시 받아요.
  unmount();

  begin();
  await asked(T.step.price.sale);
  expect(screen.getByRole("textbox", { name: /^매매가/ })).toHaveProperty("value", "510,000,000");
});

it("사진은 고른 차례대로 올라가고, 열리지 않는 것은 올리지 않고 바로 말해요", async () => {
  openPhotos();
  const answers = [Promise.withResolvers<string>(), Promise.withResolvers<string>()];
  for (const { promise } of answers) upload.mockReturnValueOnce(promise);
  begin({ ...LAND, step: "photo" });
  show(<Toasts />);
  await asked(T.step.photo);
  const file = (name: string) => new File([`photo ${name}`], name, { type: "image/jpeg" });
  fireEvent.change(document.querySelector('input[type="file"]') as Element, {
    target: { files: [file("a.jpg"), notPhoto("broken.jpg"), file("c.jpg")] },
  });
  // 앞 사진이 아직 올라가는 중이어도 말해요.
  expect(await screen.findByText(/^broken\.jpg 파일은 사진으로 열리지 않아요/)).toBeTruthy();
  answers[0]?.resolve("a");
  await waitFor(() => expect(upload).toHaveBeenCalledTimes(2));
  answers[1]?.reject(new Error("503"));
  expect(await screen.findByText(/^c\.jpg: 올리지 못했어요/)).toBeTruthy();
  expect(upload.mock.calls.map(([sent]) => sent.name)).toEqual(["a.jpg", "c.jpg"]);
  await waitFor(() => {
    const kept = JSON.parse(sessionStorage.getItem(NEW_DRAFT) ?? "{}").answers.photos;
    expect(kept).toEqual([{ key: "a", src: expect.stringMatching(/^data:/) }]);
  });
});
