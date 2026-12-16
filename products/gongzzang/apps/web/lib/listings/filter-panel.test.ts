// @vitest-environment node
import { describe, expect, it } from "vitest";
import {
  filterControls,
  positionsFromRange,
  rangeFromPositions,
  type SliderSpec,
  sliderPosition,
  sliderValue,
} from "./filter-panel";

const price: SliderSpec = { scale: "log", min: 10_000_000, max: 100_000_000_000, steps: 100 };
const area: SliderSpec = { scale: "linear", min: 0, max: 10_000, steps: 100 };

describe("filterControls", () => {
  it("draws the catalog: chips for in, one slider per gte/lte pair, a select for eq, nothing for prefix", () => {
    const controls = filterControls();
    expect(
      controls.map((c) => (c.kind === "range" ? `range:${c.column}` : `${c.kind}:${c.name}`)),
    ).toEqual([
      "in:types",
      "in:transactions",
      "range:area_m2",
      "range:price_krw",
      "eq:land_use_type",
    ]);
    const priceControl = controls.find((c) => c.kind === "range" && c.column === "price_krw");
    expect(priceControl).toMatchObject({
      min: "min_price_krw",
      max: "max_price_krw",
      integer: true,
    });
  });

  it("refuses a slider whose pair has no lte half", () => {
    const schema = {
      properties: {
        min_x: { type: "number", "x-filter": { op: "gte", column: "x", slider: area } },
      },
    };
    expect(() => filterControls(schema)).toThrow(/lte/);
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

  it("position and value round-trip at every stop", () => {
    for (const spec of [price, area])
      for (let p = 0; p <= spec.steps; p++)
        expect(sliderPosition(spec, sliderValue(spec, p))).toBe(p);
  });

  it("the ends mean unbounded", () => {
    expect(rangeFromPositions(price, [0, 100])).toEqual([undefined, undefined]);
    expect(rangeFromPositions(area, [10, 50])).toEqual([1_000, 5_000]);
    expect(positionsFromRange(area, [undefined, 5_000])).toEqual([0, 50]);
  });
});
