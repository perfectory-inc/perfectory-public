// @vitest-environment node
import { describe, expect, it } from "vitest";
import {
  LISTING_MARKER_DELTA_MIN_ZOOM,
  LISTING_MARKER_RENDER_MAX_ZOOM,
  LISTING_MARKER_RENDER_MIN_ZOOM,
} from "@/lib/map/map-zoom-policy";

describe("listing marker zooms", () => {
  it("are the tile API's published ranges: markers in the exact band, deltas over every served zoom", () => {
    expect([LISTING_MARKER_RENDER_MIN_ZOOM, LISTING_MARKER_RENDER_MAX_ZOOM]).toEqual([14, 22]);
    expect(LISTING_MARKER_DELTA_MIN_ZOOM).toBe(0);
  });
});
