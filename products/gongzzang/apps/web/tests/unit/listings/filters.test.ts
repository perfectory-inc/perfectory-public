// @vitest-environment node
import { describe, expect, it } from "vitest";
import {
  applyFiltersPatch,
  DEFAULT_LISTING_FILTERS,
  type ListingFilters,
  parseFiltersFromSearchParams,
  toSearchParams,
} from "@/lib/listings/filters";

describe("parseFiltersFromSearchParams", () => {
  it("an empty query is the default filter", () => {
    expect(parseFiltersFromSearchParams(new URLSearchParams())).toEqual({
      sort: "created_at_desc",
    });
  });
  it("comma-separated values keep only catalog values", () => {
    const f = parseFiltersFromSearchParams(
      new URLSearchParams("types=factory,warehouse,castle&transactions=sale"),
    );
    expect(f.types).toEqual(["factory", "warehouse"]);
    expect(f.transactions).toEqual(["sale"]);
  });
  it("range parsing", () => {
    const f = parseFiltersFromSearchParams(
      new URLSearchParams(
        "min_area_m2=100&max_area_m2=2000&min_price_krw=0&max_price_krw=5000000000",
      ),
    );
    expect(f.min_area_m2).toBe(100);
    expect(f.max_area_m2).toBe(2000);
    expect(f.min_price_krw).toBe(0);
    expect(f.max_price_krw).toBe(5_000_000_000);
  });
  it("an unknown land use or a bad number is dropped", () => {
    const f = parseFiltersFromSearchParams(
      new URLSearchParams("land_use_type=castle&min_area_m2=abc"),
    );
    expect(f).toEqual({ sort: "created_at_desc" });
  });
});

describe("toSearchParams (round trip)", () => {
  it("filter → URLSearchParams → the same filter", () => {
    const f: ListingFilters = {
      types: ["factory", "office"],
      transactions: ["sale"],
      min_area_m2: 200,
      admin_code: "99999",
      land_use_type: "factory_site",
      sort: "price_asc",
    };
    expect(parseFiltersFromSearchParams(toSearchParams(f))).toEqual(f);
  });
});

describe("applyFiltersPatch", () => {
  it("undefined and empty lists clear a filter", () => {
    const set = applyFiltersPatch(DEFAULT_LISTING_FILTERS, { types: ["factory"], min_area_m2: 1 });
    expect(applyFiltersPatch(set, { types: [], min_area_m2: undefined })).toEqual(
      DEFAULT_LISTING_FILTERS,
    );
  });
});
