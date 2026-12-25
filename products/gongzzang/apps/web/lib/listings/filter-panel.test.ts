// @vitest-environment node
import { describe, expect, it } from "vitest";
import {
  filterControls,
  LISTING_FILTERS,
  positionsFromRange,
  rangeFromPositions,
  type SliderSpec,
  sliderEnd,
  sliderPosition,
  sliderValue,
} from "./filter-panel";

const price: SliderSpec = { scale: "log", min: 10_000_000, max: 100_000_000_000, steps: 100 };
const area: SliderSpec = { scale: "linear", min: 0, max: 10_000, steps: 100 };

describe("filterControls", () => {
  it("draws the contract: chips for in, a slider for range, a select for eq over values, nothing for a bare eq", () => {
    const controls = filterControls();
    expect(controls.map((c) => `${c.kind}:${c.name}`)).toEqual([
      "in:category",
      "in:transaction_method",
      "in:deal_type",
      "range:sale_price_krw",
      "range:deposit_krw",
      "range:monthly_rent_krw",
      "eq:price_negotiable",
      "in:form",
      "range:floor_area_m2",
      "in:jimok",
      "range:area_m2",
      "range:price_per_m2",
      "eq:has_building",
    ]);
    // A place attribute's values carry the source's names.
    expect(filterControls(LISTING_FILTERS).find((c) => c.name === "jimok")).toMatchObject({
      labels: { "08": "대" },
    });
    expect(controls.find((c) => c.name === "deal_type")).toMatchObject({ valueSchema: "DealType" });
    expect(controls.find((c) => c.name === "sale_price_krw")).toMatchObject({ integer: true });
  });
});

describe("slider scale", () => {
  it("a log slider spans its decades in equal steps of round numbers", () => {
    expect(sliderValue(price, 0)).toBe(10_000_000);
    expect(sliderValue(price, 25)).toBe(100_000_000);
    expect(sliderValue(price, 100)).toBe(100_000_000_000);
    expect(sliderValue(price, 1)).toBe(11_000_000);
  });

  it("a linear slider steps evenly", () => {
    expect(sliderValue(area, 37)).toBe(3_700);
  });

  it("position and value round-trip at every stop of each slider the contract declares", () => {
    const declared = LISTING_FILTERS.flatMap(({ slider }) => slider ?? []);
    expect(declared.length).toBeGreaterThan(0);
    for (const spec of [area, ...declared])
      for (let p = 0; p <= sliderEnd(spec); p++)
        expect(sliderPosition(spec, sliderValue(spec, p))).toBe(p);
  });

  it("a slider with stops stands at those amounts alone", () => {
    const deal: SliderSpec = { stops: [0, 100_000_000, 1_000_000_000, 20_000_000_000] };
    expect(sliderEnd(deal)).toBe(3);
    expect(rangeFromPositions(deal, [1, 2])).toEqual([100_000_000, 1_000_000_000]);
    expect(rangeFromPositions(deal, [0, 3])).toEqual([undefined, undefined]);
    // A bound typed into the address stands at the nearest stop.
    expect(positionsFromRange(deal, [900_000_000, undefined])).toEqual([2, 3]);
  });

  it("the ends mean unbounded", () => {
    expect(rangeFromPositions(price, [0, 100])).toEqual([undefined, undefined]);
    expect(rangeFromPositions(area, [10, 50])).toEqual([1_000, 5_000]);
    expect(positionsFromRange(area, [undefined, 5_000])).toEqual([0, 50]);
  });
});
