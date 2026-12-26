import { describe, expect, it } from "vitest";
import type { DealKind } from "@/lib/search/data-api";
import { cases } from "./deal-price-cases.json";
import { against, countsOf, pricedOf, pricesOf, townsOf } from "./per-area";

const year = (year: number, land: number, median: number | null = 100) => {
  const overLand = { basis: "land", deal_count: land, median_10k_krw_per_m2: median } as const;
  const overBuilding = { basis: "building", deal_count: 20, median_10k_krw_per_m2: 200 } as const;
  return {
    year,
    deal_count: 20,
    whole_price: overLand,
    whole_price_by_building: overBuilding,
    unit_price: overBuilding,
    // Whole buildings and units together: not read.
    land_price: { ...overLand, deal_count: 99 },
    building_price: { ...overBuilding, deal_count: 99 },
  };
};
const town = { years: [year(2097, 4, null), year(2098, 10)] };
const sold = (deal_amount_10k_krw: number, land_area_m2: number | null, building: number) => ({
  deal_date: "2098-03-02",
  building_type: land_area_m2 === null ? "집합" : "일반",
  deal_amount_10k_krw,
  land_area_m2,
  building_area_m2: building,
});

describe("the price of an area", () => {
  it("gives no middle of a year of a few deals, and still counts them by the area they give", () => {
    expect(pricesOf(town, "land")).toEqual([{ at: 2098, value: 100 }]);
    expect(countsOf(town, "land")).toEqual([
      { at: 2097, value: 4 },
      { at: 2098, value: 10 },
    ]);
    expect(pricesOf(town, "building")).toHaveLength(2);
    expect(pricesOf(town, "whole")).toHaveLength(2);
    expect(countsOf({ years: [year(2097, 0)] }, "land")).toEqual([]);
  });

  it.each(cases)("is the server's own: $case", ({ sold, price_basis, ...deal }) => {
    const { price_10k_krw_per_m2: price } = deal;
    const priced = pricedOf(deal, deal.kind as DealKind);
    expect(priced).toMatchObject({ sold, ...(price_basis && { basis: price_basis }) });
    if (price === null) expect(priced.value).toBeUndefined();
    else expect(priced.value).toBeCloseTo(price, 1);
  });

  it("compares neither land nor a shop: a road or a floor makes them several times apart", () => {
    const over = { basis: "land", value: 120 };
    expect(against(sold(12_000, 100, 80), "land", town)).toEqual(over);
    expect(against(sold(12_000, 100, 80), "commercial", town)).toEqual({
      ...over,
      byBuilding: 150,
    });
  });

  it("compares a deal by its land, and a unit without land with nothing", () => {
    expect(against(sold(12_000, 100, 80), "factory", town)).toEqual({
      basis: "land",
      value: 120,
      byBuilding: 150,
      percent: 20,
    });
    expect(against(sold(15_000, null, 100), "factory", town)).toEqual({
      basis: "building",
      value: 150,
    });
  });

  it("compares no share, which no middle counts", () => {
    const share = { ...sold(12_000, 100, 80), share_dealing_type: "지분" };
    expect(against(share, "factory", town)).not.toHaveProperty("percent");
  });

  it("claims nothing of a building far larger than its land, nor in a year of a few deals", () => {
    const early = { ...sold(12_000, 100, 80), deal_date: "2097-03-02" };
    for (const deal of [sold(22_000, 100, 310), early])
      expect(against(deal, "factory", town)).not.toHaveProperty("percent");
    expect(against(sold(12_000, null, 0), "factory", town)).toBeUndefined();
  });

  it("names up to three 법정동 whole, and says of what kind they are", () => {
    const of = (...names: string[]) =>
      townsOf({
        regions: names.map((name) => ({ legal_dong_code: name, name, chosen_by: "boundary" })),
      });
    expect(of("가람시 가동", "가람시 나동", "가람시 다동")).toMatchObject({ many: false });
    expect(of("가동", "나동", "다동", "라동")).toMatchObject({ many: true, kind: "dong" });
    expect(of("가동", "나면")).toEqual({ names: ["가동", "나면"], kind: "mixed", many: false });
  });
});
