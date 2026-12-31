// @vitest-environment node
import { expect, it } from "vitest";
import { refreshFoundationVectorSources } from "@/lib/map/foundation-vector-source-refresh";
import type { TileLayer } from "@/lib/map/tile-layers";

const at = (list: string): TileLayer => ({
  tiles: `https://api.example.test/v1/maps/one/${list}/{z}/{x}/{y}`,
  feature_id_property: "pnu",
  tile_min_zoom: 14,
  tile_max_zoom: 16,
  render_min_zoom: 14,
  render_max_zoom: 22,
  feature_filter_properties: {},
});

it("points every zoom band of a layer drawn anew at its new tiles, and touches no other", () => {
  const moved = new Map<string, string[]>();
  const known = ["parcels", "parcels@z11", "complex"];
  const map = {
    getSource: (id: string) =>
      known.includes(id) ? { setTiles: (tiles: string[]) => void moved.set(id, tiles) } : undefined,
  };
  const before = { parcels: at("a"), complex: at("c") };
  refreshFoundationVectorSources(map, before, before);
  expect(moved.size).toBe(0);
  // `zoning` was not on the map when it opened: it comes with the next one.
  refreshFoundationVectorSources(map, before, { ...before, parcels: at("b"), zoning: at("z") });
  expect(Object.fromEntries(moved)).toEqual({
    parcels: [at("b").tiles],
    "parcels@z11": [at("b").tiles],
  });
});
