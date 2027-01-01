import { expect, it } from "vitest";

import { PlatformError } from "@perfectory/platform";
import { daysLeft, dealRefusal, offers, stepText, waited, wanted } from "./deals";

const ANYTHING = {
  regions: [],
  categories: [],
  price_min_krw: null,
  price_max_krw: null,
  land_area_min_m2: null,
  land_area_max_m2: null,
  building_area_min_m2: null,
  building_area_max_m2: null,
  site: null,
  leaseback: null,
  complex: null,
};

it("says a range by the ends that are asked", () => {
  const { price, land, building, categories } = wanted({
    ...ANYTHING,
    price_min_krw: 1_000_000_000,
    price_max_krw: 3_000_000_000,
    land_area_min_m2: 1000,
    building_area_max_m2: 0,
  });
  expect([price, land, building]).toEqual(["10억~30억원", "1,000㎡부터", "0㎡까지"]);
  expect(categories).toBe("공장, 창고, 토지 모두");
  expect(wanted(ANYTHING).price).toBeUndefined();
});

it("says what a seller asked for and nothing they left open", () => {
  const site = { address: "가람시 솔안리 300", category: "factory" as const, place_ids: [], price_krw: 1_500_000_000 };
  const leaseback = { deposit_krw: null, monthly_rent_krw: 12_000_000, leave_on: "2027-12-31" };
  expect(offers({ conditions: { ...ANYTHING, site, leaseback, complex: { inside: "yes", completed_on: null } }, listing: null })).toEqual([
    ["종류", "공장"],
    ["바라는 가격", "15억원"],
    ["바라는 월세", "1,200만원"],
    ["나갈 날", "2027년 12월 31일"],
    ["산업단지", "안에 있음"],
  ]);
  expect(offers({ conditions: ANYTHING, listing: null })).toEqual([]);
});

it("counts the days waited as Seoul does", () => {
  const now = new Date("2026-12-24T16:00:00Z"); // 12월 25일 01시
  expect(waited("2026-12-24T14:59:00Z", now)).toBe("1일");
  expect(waited("2026-12-24T15:01:00Z", now)).toBe("오늘");
});

it("counts the days a contract still runs, its last day among them", () => {
  const now = new Date("2026-12-24T15:30:00Z"); // already the 25th in Seoul
  expect(["2026-12-26", "2026-12-25", "2026-12-24"].map((day) => daysLeft(day, now))).toEqual(["1일", "오늘까지", "지남"]);
});

it("says who did what", () => {
  const name = (id: string) => (id === "1" ? "한보기" : "모르는 직원");
  const step = (kind: string, actor: string, detail: object, listing_id: string | null = null) =>
    stepText({ kind, actor, detail, listing_id, words: null, recorded_at: "" }, name, (id) => `매물 ${id}`);
  expect(step("assigned", "1", { to: "1" })).toBe("한보기 · 맡았습니다");
  expect(step("assigned", "system", { to: "1" })).toBe("자동으로 · 맡은 사람이 바뀌었습니다 · 한보기");
  expect(step("unassigned", "system", { from: "1" })).toBe("자동으로 · 맡은 사람이 없어졌습니다");
  expect(step("answered", "member", { answer: "visit" }, "7")).toBe("회원 · 「보러 가겠습니다」 · 매물 7");
  expect(step("next_contact", "1", { on: "2026-12-28" })).toBe("한보기 · 다음에 연락할 날을 정했습니다 · 2026년 12월 28일");
  expect(step("sale_signed", "1", { signed_on: "2026-12-20", settle_on: "2027-01-15" }, "7")).toBe("한보기 · 매매 계약을 했습니다 · 매물 7 · 잔금 2027년 1월 15일");
  expect(step("contracted", "1", { starts_on: "2026-12-01", ends_on: "2027-02-28" })).toContain("2026년 12월 1일부터 2027년 2월 28일까지");
  expect(step("ended", "member", { reason: "withdrawn" })).toBe("회원 · 의뢰를 끝냈습니다 · 회원이 그만둠");
});

it("says a refusal by the API's code, and by its status when it has none", () => {
  expect(dealRefusal(new PlatformError(409, "called_too_few", undefined))).toContain("세 번 전화");
  expect(dealRefusal(new PlatformError(403, "no_role", undefined))).toContain("의뢰 담당만");
  expect(dealRefusal(new PlatformError(502, undefined, undefined))).toContain("답하지 않았습니다");
  expect(dealRefusal(new TypeError("Failed to fetch"))).toContain("닿지 못했습니다");
});
