import { describe, expect, it } from "vitest";
import type { Energy } from "./energy";
import { gasConnection } from "./utility";

const month = (use_ym: string, gas_usage: number) => ({
  use_ym,
  electricity_usage: null,
  electricity_rows: 0,
  gas_usage,
  gas_rows: 1,
});
const energy = (months: Energy["months"]): Energy => ({ months, electricity_unit: "kWh" });

describe("gasConnection", () => {
  it("is the newest month with a 가스 사용량 above 0", () => {
    expect(
      gasConnection(energy([month("209906", 1), month("209908", 0), month("209907", 2)])),
    ).toEqual({ latestUseYm: "209907" });
  });

  it("says nothing without a used month: the provider leaves houses and 산업용 out", () => {
    expect(gasConnection(energy([month("209908", 0)]))).toBeNull();
    expect(gasConnection(null)).toBeNull();
    expect(gasConnection(undefined)).toBeNull();
  });
});
