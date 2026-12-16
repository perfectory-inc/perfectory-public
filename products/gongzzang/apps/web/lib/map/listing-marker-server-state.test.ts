// @vitest-environment node
import { describe, expect, it } from "vitest";
import type { ListingFilters } from "@/lib/listings/filters";
import {
  buildListingMarkerCountUrl,
  buildListingMarkerFilterRequest,
  buildListingMarkerServerKey,
} from "@/lib/map/listing-marker-server-state";

describe("listing marker server state", () => {
  it("builds a stable request coalescing key from filter and projection metadata", () => {
    expect(
      buildListingMarkerServerKey({
        filterHash: "all-active-v1",
        projectionVersion: 123,
        anchorSnapshotId: "snapshot-test-v1",
      }),
    ).toBe("listing|all-active-v1|123|snapshot-test-v1");
  });

  it("registers the same catalog filter the card list sends, without the sort", () => {
    const filters: ListingFilters = {
      types: ["factory"],
      transactions: ["sale"],
      min_area_m2: 100,
      max_price_krw: 900_000_000,
      admin_code: "99999",
      land_use_type: "factory_site",
      sort: "price_asc",
    };

    expect(buildListingMarkerFilterRequest(filters)).toEqual({
      types: ["factory"],
      transactions: ["sale"],
      min_area_m2: 100,
      max_price_krw: 900_000_000,
      admin_code: "99999",
      land_use_type: "factory_site",
    });
  });

  it("builds count URLs from a stable filter hash without viewport coordinates", () => {
    const url = buildListingMarkerCountUrl(
      `lst_filter_v2_${"a".repeat(64)}`,
      "http://localhost:3900",
    );

    expect(url).toBe(
      `http://localhost:3900/api/proxy/map/v1/marker-counts/listing?filter_hash=lst_filter_v2_${"a".repeat(64)}`,
    );
    expect(url).not.toContain("bbox=");
    expect(url).not.toContain("bounds=");
    expect(url).not.toContain("lat=");
    expect(url).not.toContain("lng=");
  });
});
