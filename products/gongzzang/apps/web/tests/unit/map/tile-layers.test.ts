// @vitest-environment node

import { afterEach, expect, it, vi } from "vitest";
import { fetchTileLayers } from "@/lib/map/tile-layers";
import { env } from "@/lib/public-env";

const layer = {
  feature_id_property: "complex_id",
  tile_min_zoom: 6,
  tile_max_zoom: 16,
  render_min_zoom: 6,
  render_max_zoom: 22,
  feature_filter_properties: {},
};

afterEach(() => vi.unstubAllGlobals());

it("gives each layer the whole address of its map's tiles, two of one map the same", async () => {
  const asked = vi.fn(async () =>
    Response.json({
      maps: {
        map_places: {
          tiles: "/v1/maps/map_places/one/{z}/{x}/{y}",
          layers: { admin: layer, complex: layer },
        },
        map_zoning: { tiles: "/v1/maps/map_zoning/two/{z}/{x}/{y}", layers: { zoning: layer } },
      },
    }),
  );
  vi.stubGlobal("fetch", asked);
  const base = env.NEXT_PUBLIC_PLATFORM_API_BASE_URL;
  const places = `${base}/v1/maps/map_places/one/{z}/{x}/{y}`;
  expect(await fetchTileLayers()).toEqual({
    admin: { ...layer, tiles: places },
    complex: { ...layer, tiles: places },
    zoning: { ...layer, tiles: `${base}/v1/maps/map_zoning/two/{z}/{x}/{y}` },
  });
  expect(asked).toHaveBeenCalledWith(`${base}/v1/maps`, expect.anything());
});

it("fails when the platform does not say", async () => {
  vi.stubGlobal("fetch", async () => new Response(null, { status: 503 }));
  await expect(fetchTileLayers()).rejects.toMatchObject({ status: 503 });
});
