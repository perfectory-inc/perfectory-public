// @vitest-environment node
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { buildListingMarkerLayerFilter } from "@/lib/map/listing-marker-filter";
import { LISTING_MARKER_ID_PROPERTY } from "@/lib/map/marker-tile-contract";

// The tile writers alias the marker id to this Rust constant; the web must read the same name.
const rustMarkerIdProperty = readFileSync(
  resolve(__dirname, "../../../../crates/listing-domain/src/repository/marker_tile.rs"),
  "utf8",
).match(/pub const LISTING_MARKER_ID_PROPERTY: &str = "([^"]+)";/)?.[1];

describe("listing marker id property", () => {
  it("is the name the Rust tile writers emit", () => {
    expect(rustMarkerIdProperty).toBeDefined();
    expect(LISTING_MARKER_ID_PROPERTY).toBe(rustMarkerIdProperty);
  });
});

const passes = (column: string, clause: unknown[]) => ["any", ["!", ["has", column]], clause];

describe("buildListingMarkerLayerFilter", () => {
  it("returns an all expression when no filter is set", () => {
    expect(buildListingMarkerLayerFilter({ sort: "created_at_desc" })).toEqual(["all"]);
  });

  it("builds one clause per catalog filter, in catalog order, over the column property", () => {
    expect(
      buildListingMarkerLayerFilter({
        types: ["factory", "industrial_land"],
        transactions: ["sale"],
        min_area_m2: 300,
        max_area_m2: 1000,
        min_price_krw: 100_000_000,
        max_price_krw: 5_000_000_000,
        admin_code: "99999",
        sort: "created_at_desc",
      }),
    ).toEqual([
      "all",
      passes("admin_code", ["==", ["slice", ["to-string", ["get", "admin_code"]], 0, 5], "99999"]),
      passes("area_m2", ["<=", ["to-number", ["get", "area_m2"]], 1000]),
      passes("price_krw", ["<=", ["to-number", ["get", "price_krw"]], 5_000_000_000]),
      passes("area_m2", [">=", ["to-number", ["get", "area_m2"]], 300]),
      passes("price_krw", [">=", ["to-number", ["get", "price_krw"]], 100_000_000]),
      passes("transaction_type", ["in", ["get", "transaction_type"], ["literal", ["sale"]]]),
      passes("listing_type", [
        "in",
        ["get", "listing_type"],
        ["literal", ["factory", "industrial_land"]],
      ]),
    ]);
  });

  it("adds tombstone ids as a hide predicate before listing predicates", () => {
    expect(
      buildListingMarkerLayerFilter({ types: ["factory"], sort: "created_at_desc" }, [
        "lm_lst_01HXY3NK0Z9F6S1B2C3D4E5F6G",
      ]),
    ).toEqual([
      "all",
      ["!", ["in", ["get", "id"], ["literal", ["lm_lst_01HXY3NK0Z9F6S1B2C3D4E5F6G"]]]],
      passes("listing_type", ["in", ["get", "listing_type"], ["literal", ["factory"]]]),
    ]);
  });
});
