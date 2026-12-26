import { describe, expect, it } from "vitest";
import {
  type DealsOnMap,
  type DealWords,
  hasVillages,
  parcelSpots,
  regionSpots,
  unplacedKinds,
} from "@/lib/deals/on-map";
import type { DealCell, DealRegions } from "@/lib/search/data-api";

const WORDS: DealWords = {
  kind: (kind) => ({ factory: "공장", land: "토지", commercial: "상가" })[kind],
  sold: (sold) => ({ whole: "", unit: "호실", share: "지분", unknown: "모름" })[sold],
  count: (count) => `${count}건`,
  zone: (zone) => (zone === "planned_management" ? "계획관리" : zone),
  land: "땅",
  perArea: "3.3㎡당",
  lastYear: "최근 1년",
  guessed: "추정",
};
const ON: DealsOnMap = { kinds: ["factory"], per: "total", since: "all" };
const [ONE, TWO] = ["9999900501100010000", "9999900501100020000"];

/** 땅 하나에 셋, 다른 땅에 하나. */
const CELL: DealCell = {
  parcels: { pnu: [ONE, TWO], lat: [36.123, 36.123], lon: [127.123, 127.1234], deal_count: [3, 1] },
  deals: {
    kind: ["commercial", "factory", "factory", "factory"],
    sold: ["unit", "share", "whole", "unit"],
    deal_date: ["2098-12-01", "2098-03-02", "2090-01-05", "2099-02-01"],
    amount_10k_krw: [20_000, 30_000, 250_000, 28_000],
    price_10k_krw_per_m2: [500, null, 300, 400],
    price_basis: ["building", null, "land", "building"],
    estimated: [false, false, true, false],
  },
  left_out_deal_count: 0,
};
const near = (asked: Partial<DealsOnMap> = {}) =>
  parcelSpots([CELL], { ...ON, ...asked }, WORDS, 2099).map(({ id, tag }) => [id, tag()]);

describe("the prices of parcels", () => {
  it("writes the newest deal of the chosen kinds on each, the newest of all first", () => {
    expect(near()).toEqual([
      [TWO, { what: "호실", value: "2.8억", below: "99.02", guessed: false, age: 0 }],
      [ONE, { what: "지분", value: "3억", below: "98.03 · 2건", guessed: false, age: 0 }],
    ]);
  });

  it("says the kind where more than one is on", () => {
    expect(near({ kinds: ["factory", "commercial"] })[1]).toEqual([
      ONE,
      expect.objectContaining({ what: "상가 호실", value: "2억", below: "98.12 · 3건" }),
    ]);
  });

  it("passes over a deal with no price for its area, and says a worked-out place is one", () => {
    expect(near({ per: "area" })[1]).toEqual([
      ONE,
      expect.objectContaining({ what: "땅", below: "90.01 추정 · 2건", guessed: true, age: 1 }),
    ]);
  });

  it("leaves out a parcel with no deal since then", () => {
    expect(near({ since: "1" }).map(([id]) => id)).toEqual([TWO]);
    expect(near({ kinds: ["land"] })).toEqual([]);
  });
});

const price = (deal_count: number, median?: number) => ({
  basis: "land" as const,
  deal_count,
  ...(median && { median_10k_krw_per_m2: median }),
});
const region = (code: string, deals: number, changes = {}) => ({
  code,
  name: "가상동",
  lat: 36.123,
  lon: 127.123,
  deal_count: deals,
  placed_deal_count: 1,
  whole_price: price(deals, 300),
  whole_price_by_building: { ...price(0), basis: "building" as const },
  unit_price: { ...price(0), basis: "building" as const },
  ...changes,
});
const answer = (kind: DealRegions["kind"], regions: DealRegions["regions"]): DealRegions => ({
  kind,
  level: "legal_dong",
  from: "2098-03-01",
  to: "2099-02-28",
  regions,
});

describe("the prices of regions", () => {
  it("puts the one with the most deals first, and says no price where too few sold", () => {
    const few = region("99999006", 3, { whole_price: price(3) });
    const spots = regionSpots([answer("factory", [few, region("99999005", 9)])], WORDS);
    expect(spots.map(({ id, tag }) => [id, tag()])).toEqual([
      ["99999005", expect.objectContaining({ what: "가상동", below: "땅 3.3㎡당 · 9건" })],
      ["99999006", { what: "가상동", value: "3건", below: "최근 1년", age: 0 }],
    ]);
  });

  it("says the price is of units where more of those sold", () => {
    const units = { ...price(20, 500), basis: "building" as const };
    const [spot] = regionSpots(
      [
        answer("factory", [
          region("99999005", 29, { whole_price: price(9, 300), unit_price: units }),
        ]),
      ],
      WORDS,
    );
    expect(spot?.tag()).toMatchObject({ below: "호실 3.3㎡당 · 29건" });
  });

  it("gives each kind its own line, never one price for both", () => {
    const [spot] = regionSpots(
      [answer("factory", [region("99999005", 9)]), answer("land", [region("99999005", 20)])],
      WORDS,
    );
    expect(spot?.tag()).toMatchObject({
      name: "가상동 · 3.3㎡당",
      rows: [
        ["공장 땅", expect.any(String), "9건"],
        ["토지", "", "20건"],
      ],
    });
  });

  it("says the price of land with the one zoning it is of, and counts its deals alone", () => {
    const zoned = { whole_price: price(14, 300), zone: "planned_management" };
    const [spot] = regionSpots([answer("land", [region("99999005", 40, zoned)])], WORDS);
    expect(spot?.tag()).toMatchObject({ what: "가상동", below: "계획관리 땅 3.3㎡당 · 14건" });
    // Without its zoning a price of land says nothing.
    const [plain] = regionSpots([answer("land", [region("99999005", 40)])], WORDS);
    expect(plain?.tag()).toEqual({ what: "가상동", value: "40건", below: "최근 1년", age: 0 });
  });

  it("leaves out one it cannot place on the map", () => {
    expect(regionSpots([answer("factory", [region("99999005", 9, { lat: null })])], WORDS)).toEqual(
      [],
    );
  });
});

it("names a kind whose deals have no parcel yet, and none that sold nowhere", () => {
  const none = region("99999005", 9, { placed_deal_count: 0 });
  expect(
    unplacedKinds([
      answer("land", [none]),
      answer("factory", [region("99999005", 9)]),
      answer("commercial", []),
    ]),
  ).toEqual(["land"]);
});

it("tells a 읍 or a 면 from a 동", () => {
  expect(["가상읍", "가상면", "가상동", undefined].map(hasVillages)).toEqual([
    true,
    true,
    false,
    false,
  ]);
});
