import { describe, expect, it } from "vitest";
import { against, pricesOf, townsOf } from "./per-area";

const year = (year: number, deal_count: number, land_deal_count: number) => ({
  year,
  deal_count,
  land_deal_count,
  land_price_per_m2_10k_krw: 100,
  building_price_per_m2_10k_krw: 200,
});
const town = { years: [year(2097, 20, 4), year(2098, 20, 10)] };
const sold = (deal_amount_10k_krw: number, land_area_m2: number | null, building: number) => ({
  deal_date: "2098-03-02",
  deal_amount_10k_krw,
  land_area_m2,
  building_area_m2: building,
});

describe("the price of an area", () => {
  it("marks the years whose middle a few deals could move, by the deals that give the area", () => {
    expect(pricesOf(town, "land").map(({ at, faint }) => [at, faint])).toEqual([
      [2097, true],
      [2098, false],
    ]);
    expect(pricesOf(town, "building").some(({ faint }) => faint)).toBe(false);
  });

  it("compares a deal by its land, and a unit without land with nothing", () => {
    expect(against(sold(12_000, 100, 80), town)).toEqual({
      basis: "land",
      value: 120,
      percent: 20,
    });
    expect(against(sold(15_000, null, 100), town)).toEqual({
      basis: "building",
      value: 150,
    });
  });

  it("claims nothing of a building far larger than its land, nor in a year of a few deals", () => {
    expect(against(sold(22_000, 100, 310), town)).toEqual({ basis: "land", value: 220 });
    expect(against({ ...sold(12_000, 100, 80), deal_date: "2097-03-02" }, town)).toEqual({
      basis: "land",
      value: 120,
    });
    expect(against(sold(12_000, null, 0), town)).toBeUndefined();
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
