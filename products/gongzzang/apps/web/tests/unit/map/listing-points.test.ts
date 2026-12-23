// @vitest-environment node
import { describe, expect, it } from "vitest";
import { nearestListing } from "@/lib/map/listing-points";

const dot = (listing_id: string, x: number) => ({
  geometry: { coordinates: [x, 0] },
  properties: { listing_id },
});
const project = (at: unknown) => ({ x: (at as number[])[0] ?? 0, y: 0 });

describe("a press near listing dots", () => {
  it("opens the nearest one, whatever order they are drawn in", () => {
    expect(nearestListing([dot("far", 30), dot("near", 12)], { x: 10, y: 0 }, project)).toBe(
      "near",
    );
    expect(nearestListing([dot("near", 12), dot("far", 30)], { x: 10, y: 0 }, project)).toBe(
      "near",
    );
  });

  it("opens the top one when the map cannot say where they are, and nothing where there is none", () => {
    expect(nearestListing([dot("top", 30), dot("under", 12)], undefined, undefined)).toBe("top");
    expect(nearestListing([], { x: 0, y: 0 }, project)).toBeUndefined();
  });
});
