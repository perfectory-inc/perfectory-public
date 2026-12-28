import { describe, expect, it } from "vitest";
import { floorAreaOf } from "./site";

const buildings = (...areas: (number | null)[]) =>
  areas.map((total_area_m2) => ({ total_area_m2 }));
const masters = (...areas: (string | null)[]) => ({
  records: areas.map((total_floor_area_m2) => ({ total_floor_area_m2 })),
});

describe("the floor area of a parcel", () => {
  it.each([
    ["what the site's record says, its annexes counted once", [1200, 300], ["1200"], 1200],
    ["every site's together", [1200, 300, 500], ["1200", "500.5"], 1700.5],
    ["the buildings added up where no site has a record", [1200, 300], null, 1500],
    ["the buildings added up where the record gives no area", [1200, null, 300], [null, "0"], 1500],
    ["a lone building's own", [700], ["1200"], 700],
  ] as const)("is %s", (_, areas, sites, said) => {
    expect(floorAreaOf({ buildings: buildings(...areas) }, sites && masters(...sites))).toBe(said);
  });

  it.each([
    ["what the document says of the site", { floor_area_m2: 1250.5 }, [1200, 300], 1250.5],
    ["left out where the document leaves it out", { parking_count: 3 }, [1200, 300], undefined],
    ["left out so of a lone building too", {}, [700], undefined],
    ["none where nothing stands", {}, [], 0],
  ])("is %s", (_, site, areas, said) => {
    const standing = { site, buildings: buildings(...areas) };
    expect(floorAreaOf(standing, masters("9999"))).toBe(said);
    expect(floorAreaOf(standing, undefined)).toBe(said);
  });

  it("is not told before both are read", () => {
    expect(floorAreaOf(undefined, null)).toBeUndefined();
    expect(floorAreaOf({ buildings: buildings(1200, 300) }, undefined)).toBeUndefined();
  });
});
