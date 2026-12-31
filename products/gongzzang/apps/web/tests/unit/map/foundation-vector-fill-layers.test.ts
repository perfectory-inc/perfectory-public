// @vitest-environment node

import { describe, expect, it, vi } from "vitest";
import { MAP_LAYER_COLORS } from "@/lib/map/colors";
import {
  FOUNDATION_VECTOR_FILL_STYLES,
  FOUNDATION_VECTOR_ZOOM_BAND_LEVELS,
  foundationVectorFillLayerId,
  foundationVectorOutlineLayerId,
  foundationVectorUnitLayerIds,
  foundationVectorZoomBands,
  registerFoundationVectorUnit,
} from "@/lib/map/foundation-vector-fill-layers";
import {
  registerComplexClick,
  registerParcelClick,
  setupPolygonLayers,
} from "@/lib/map/listing-map-runtime";
import { LISTING_POINT_TOUCH_LAYER_ID } from "@/lib/map/listing-points";
import type { TileLayer } from "@/lib/map/tile-layers";

const PLACES = "https://api.example.test/v1/maps/map_places/one/{z}/{x}/{y}";

const layer = (
  tiles: string,
  feature_id_property: string,
  tile_min_zoom: number,
  tile_max_zoom: number,
): TileLayer => ({
  tiles,
  feature_id_property,
  tile_min_zoom,
  tile_max_zoom,
  render_min_zoom: tile_min_zoom,
  render_max_zoom: 22,
  feature_filter_properties: {},
});

/** The layers with the zooms the platform cuts them at. */
const complex = layer(PLACES, "complex_id", 6, 16);
const parcels = layer(
  "https://api.example.test/v1/maps/map_parcels/two/{z}/{x}/{y}",
  "pnu",
  14,
  16,
);
const zoning = layer(
  "https://api.example.test/v1/maps/map_zoning/three/{z}/{x}/{y}",
  "zone_id",
  10,
  14,
);

type AddedLayer = { layer: Record<string, unknown>; beforeId?: string };

function fakeMapbox(existingLayerIds: string[] = []) {
  const sources = new Map<string, Record<string, unknown>>();
  const added: AddedLayer[] = [];
  const existing = new Set(existingLayerIds);
  return {
    sources,
    added,
    layerIds: () => added.map((entry) => entry.layer.id as string),
    layer: (id: string) => added.find((entry) => entry.layer.id === id)?.layer,
    entry: (id: string) => added.find((entry) => entry.layer.id === id),
    addSource: (id: string, source: Record<string, unknown>) => {
      sources.set(id, source);
    },
    addLayer: (layer: Record<string, unknown>, beforeId?: string) => {
      added.push({ layer, beforeId });
    },
    getSource: (id: string) => sources.get(id),
    getLayer: (id: string) =>
      existing.has(id) ? { id } : added.find((entry) => entry.layer.id === id)?.layer,
  };
}

describe("Foundation vector fill layers", () => {
  it("draws the industrial-complex boundary", () => {
    const mb = fakeMapbox();
    const registered = registerFoundationVectorUnit(mb, { complex }, "complex");

    expect(registered).toEqual([
      "complex-fill",
      "complex-outline",
      "complex-opened",
      "complex@z6-fill",
      "complex@z6-outline",
      "complex@z6-opened",
      "complex@z8-fill",
      "complex@z8-outline",
      "complex@z8-opened",
      "complex@z11-fill",
      "complex@z11-outline",
      "complex@z11-opened",
    ]);
    // The top band stops at the last zoom there are tiles of, so nothing ever requests a tile
    // outside 6..16; its layers are drawn past it from the overzoomed z16 tile.
    expect(mb.sources.get("complex")).toEqual({
      type: "vector",
      tiles: [PLACES],
      minzoom: 14,
      maxzoom: 16,
      promoteId: "complex_id",
    });
    expect(mb.sources.get("complex@z6")).toMatchObject({ minzoom: 6, maxzoom: 7 });
    expect(mb.layer("complex@z6-fill")).toMatchObject({
      source: "complex@z6",
      minzoom: 6,
      maxzoom: 8,
    });
    expect(mb.layer("complex-fill")).toMatchObject({
      type: "fill",
      source: "complex",
      "source-layer": "complex",
      minzoom: 14,
      maxzoom: 22,
      paint: {
        "fill-color": MAP_LAYER_COLORS.complex.fill,
        "fill-outline-color": MAP_LAYER_COLORS.complex.outline,
      },
    });
    expect(mb.layer("complex-outline")).toMatchObject({
      type: "line",
      source: "complex",
      paint: { "line-color": MAP_LAYER_COLORS.complex.outline, "line-width": 1.5 },
    });
  });

  it("keeps the complex fill lighter than the parcel fill it is context for", () => {
    const { complex, parcels } = FOUNDATION_VECTOR_FILL_STYLES;
    if (!complex || !parcels) throw new Error("both units must be styled");
    expect(complex.fillOpacity).toBeLessThan(parcels.fillOpacity);
  });

  it("inserts the complex layers under the lowest layer that must stay above them", () => {
    for (const above of [foundationVectorFillLayerId("parcels"), LISTING_POINT_TOUCH_LAYER_ID]) {
      const mb = fakeMapbox([above]);
      registerFoundationVectorUnit(mb, { complex }, "complex");
      expect(mb.entry(foundationVectorFillLayerId("complex"))?.beforeId).toBe(above);
      expect(mb.entry(foundationVectorOutlineLayerId("complex"))?.beforeId).toBe(above);
    }
  });

  it("registers nothing for a unit that was not drawn yet", () => {
    const mb = fakeMapbox();
    const registered = registerFoundationVectorUnit(mb, { parcels }, "complex");

    expect(registered).toEqual([]);
    expect(mb.sources.size).toBe(0);
    expect(mb.added).toEqual([]);
  });
});

describe("Foundation polygon layer setup", () => {
  it("puts the complex polygons under the parcel polygons", () => {
    const mb = fakeMapbox();
    setupPolygonLayers(
      mb,
      () => undefined,
      { parcels, complex },
      () => undefined,
    );

    // The admin edit overlay sits directly above the complex base layers it hides
    // features from, and still under the parcels.
    expect(mb.layerIds()).toEqual([
      "complex-fill",
      "complex-outline",
      "complex-opened",
      "complex@z6-fill",
      "complex@z6-outline",
      "complex@z6-opened",
      "complex@z8-fill",
      "complex@z8-outline",
      "complex@z8-opened",
      "complex@z11-fill",
      "complex@z11-outline",
      "complex@z11-opened",
      "complex-edits-fill",
      "complex-edits-outline",
      "parcels-fill",
      "parcels-opened",
    ]);
    expect(mb.sources.has("complex")).toBe(true);
    expect(mb.sources.has("parcels")).toBe(true);
  });

  it("puts the regulation zones above the complex and under the parcels, every family off", () => {
    const mb = fakeMapbox();
    setupPolygonLayers(
      mb,
      () => undefined,
      { parcels, complex, zoning },
      () => undefined,
    );

    expect(mb.layerIds()).toEqual([
      "complex-fill",
      "complex-outline",
      "complex-opened",
      "complex@z6-fill",
      "complex@z6-outline",
      "complex@z6-opened",
      "complex@z8-fill",
      "complex@z8-outline",
      "complex@z8-opened",
      "complex@z11-fill",
      "complex@z11-outline",
      "complex@z11-opened",
      "complex-edits-fill",
      "complex-edits-outline",
      "zoning-fill",
      "zoning-outline",
      "zoning@z10-fill",
      "zoning@z10-outline",
      "parcels-fill",
      "parcels-opened",
    ]);
    const emptyFilter = ["in", ["get", "layer_code"], ["literal", []]];
    expect(mb.layer("zoning-fill")).toMatchObject({
      type: "fill",
      source: "zoning",
      "source-layer": "zoning",
      minzoom: 12,
      maxzoom: 22,
      filter: emptyFilter,
    });
    expect(mb.layer("zoning-outline")).toMatchObject({ type: "line", filter: emptyFilter });
    // Off, and so none of its tiles is fetched.
    for (const id of ["zoning-fill", "zoning-outline", "zoning@z10-fill", "zoning@z10-outline"])
      expect(mb.layer(id)).toMatchObject({ layout: { visibility: "none" } });
    expect(mb.sources.get("zoning")).toMatchObject({
      minzoom: 12,
      maxzoom: 14,
      promoteId: "zone_id",
    });
    expect(mb.layer("zoning@z10-outline")).toMatchObject({
      minzoom: 10,
      maxzoom: 12,
      filter: emptyFilter,
    });
  });

  it("leaves the rest of the map intact when the complexes were not drawn yet", () => {
    const info = vi.spyOn(console, "info").mockImplementation(() => undefined);
    const mb = fakeMapbox();
    try {
      setupPolygonLayers(
        mb,
        () => undefined,
        { parcels },
        () => undefined,
      );

      expect(mb.layerIds()).toEqual(["parcels-fill", "parcels-opened"]);
      expect(mb.sources.has("complex")).toBe(false);
      // Silence is what makes "not drawn yet" indistinguishable from "registration threw".
      expect(info.mock.calls.map(([, payload]) => String(payload))).toContainEqual(
        expect.stringContaining('"unit":"complex"'),
      );
    } finally {
      info.mockRestore();
    }
  });

  it("skips a layer this client does not know and draws those it does", () => {
    const info = vi.spyOn(console, "info").mockImplementation(() => undefined);
    const mb = fakeMapbox();
    try {
      setupPolygonLayers(
        mb,
        () => undefined,
        { parcels, complex, anchors: parcels },
        () => undefined,
      );

      expect(mb.sources.has("parcels")).toBe(true);
      expect(mb.sources.has("complex")).toBe(true);
      expect(mb.sources.has("anchors")).toBe(false);
    } finally {
      info.mockRestore();
    }
  });
});

/**
 * A fake bridge that can answer clicks.
 *
 * `queryRenderedFeatures` reports a hit for every layer id in `hitLayerIds`, which is how a test
 * says "a parcel / a marker is drawn at the point the user clicked".
 */
function clickableMapbox(options: { existingLayerIds?: string[]; hitLayerIds?: string[] } = {}) {
  const existing = new Set(options.existingLayerIds ?? []);
  const hits = new Set(options.hitLayerIds ?? []);
  const handlers = new Map<string, (e: unknown) => void>();
  return {
    handlers,
    on: (event: string, layerId: string, handler: (e: unknown) => void) => {
      if (event === "click") handlers.set(layerId, handler);
    },
    getLayer: (id: string) => (existing.has(id) || hits.has(id) ? { id } : undefined),
    queryRenderedFeatures: (_point: unknown, opts?: { layers?: readonly string[] }) =>
      (opts?.layers ?? []).filter((layerId) => hits.has(layerId)).map((layerId) => ({ layerId })),
  };
}

const COMPLEX_ID = "7df3859c-1e0a-51fa-8b7d-9a1c2e3f4a5b";

describe("industrial-complex boundary click", () => {
  it("opens the panel on the lakehouse id the tile promotes", () => {
    const opened: string[] = [];
    const mb = clickableMapbox();
    registerComplexClick(mb, (id) => opened.push(id));

    mb.handlers.get("complex-fill")?.({
      point: { x: 1, y: 2 },
      features: [{ id: COMPLEX_ID, properties: { complex_id: COMPLEX_ID } }],
    });

    expect(opened).toEqual([COMPLEX_ID]);
  });

  it("falls back to the promoted feature id when the property is absent", () => {
    const opened: string[] = [];
    const mb = clickableMapbox();
    registerComplexClick(mb, (id) => opened.push(id));

    mb.handlers.get("complex-fill")?.({ point: { x: 1, y: 2 }, features: [{ id: COMPLEX_ID }] });

    expect(opened).toEqual([COMPLEX_ID]);
  });

  it("yields the click to a parcel drawn at the same point", () => {
    // The failure this prevents: a complex spans kilometres, so every parcel click inside one is
    // also a complex click, and both panels would open from one tap.
    const opened: string[] = [];
    const mb = clickableMapbox({ hitLayerIds: [foundationVectorFillLayerId("parcels")] });
    registerComplexClick(mb, (id) => opened.push(id));

    mb.handlers.get("complex-fill")?.({
      point: { x: 1, y: 2 },
      features: [{ properties: { complex_id: COMPLEX_ID } }],
    });

    expect(opened).toEqual([]);
  });

  it("yields the click to a listing marker drawn at the same point", () => {
    const opened: string[] = [];
    const mb = clickableMapbox({ hitLayerIds: [LISTING_POINT_TOUCH_LAYER_ID] });
    registerComplexClick(mb, (id) => opened.push(id));

    mb.handlers.get("complex-fill")?.({
      point: { x: 1, y: 2 },
      features: [{ properties: { complex_id: COMPLEX_ID } }],
    });

    expect(opened).toEqual([]);
  });

  it("opens the listing alone when a parcel lies under its dot", () => {
    const opened: string[] = [];
    const parcel = {
      point: { x: 1, y: 2 },
      features: [{ properties: { pnu: "9999900501107370000" } }],
    };
    for (const hitLayerIds of [[LISTING_POINT_TOUCH_LAYER_ID], []]) {
      const mb = clickableMapbox({ hitLayerIds });
      registerParcelClick(mb, (pnu) => opened.push(pnu));
      mb.handlers.get("parcels-fill")?.(parcel);
      expect(opened).toHaveLength(hitLayerIds.length === 0 ? 1 : 0);
    }
  });

  it("says where a parcel and a complex were pressed", () => {
    const at = { lng: 127.123, lat: 36.123 };
    const told: unknown[] = [];
    const mb = clickableMapbox();
    registerParcelClick(mb, (...press) => told.push(press));
    registerComplexClick(mb, (...press) => told.push(press));
    const pnu = "9999900501107370000";
    mb.handlers.get("parcels-fill")?.({ lngLat: at, features: [{ properties: { pnu } }] });
    mb.handlers.get("complex-fill")?.({ lngLat: at, features: [{ id: COMPLEX_ID }] });
    expect(told).toEqual([
      [pnu, at],
      [COMPLEX_ID, at],
    ]);
  });

  it("hears a press on a parcel in every zoom it is drawn at", () => {
    const opened: string[] = [];
    const far = foundationVectorFillLayerId("parcels", 14);
    const mb = clickableMapbox({ existingLayerIds: [far] });
    registerParcelClick(mb, (pnu) => opened.push(pnu));
    for (const id of ["parcels-fill", far])
      mb.handlers.get(id)?.({
        point: { x: 1, y: 2 },
        features: [{ properties: { pnu: "9999900501107370000" } }],
      });
    expect(opened).toHaveLength(2);
  });

  it("still opens when only the nationwide admin tint is under the cursor", () => {
    // `admin-fill` is drawn above `complex-fill` and covers the whole country. Treating it as a
    // more specific answer would make the boundary unclickable everywhere.
    const opened: string[] = [];
    const mb = clickableMapbox({ hitLayerIds: [foundationVectorFillLayerId("admin")] });
    registerComplexClick(mb, (id) => opened.push(id));

    mb.handlers.get("complex-fill")?.({
      point: { x: 1, y: 2 },
      features: [{ properties: { complex_id: COMPLEX_ID } }],
    });

    expect(opened).toEqual([COMPLEX_ID]);
  });

  it("opens when the bridge cannot answer which layers were hit", () => {
    const opened: string[] = [];
    const handlers = new Map<string, (e: unknown) => void>();
    registerComplexClick(
      {
        on: (event: string, layerId: string, handler: (e: unknown) => void) => {
          if (event === "click") handlers.set(layerId, handler);
        },
      },
      (id) => opened.push(id),
    );

    handlers.get("complex-fill")?.({
      point: { x: 1, y: 2 },
      features: [{ properties: { complex_id: COMPLEX_ID } }],
    });

    expect(opened).toEqual([COMPLEX_ID]);
  });
});

describe("zoom bands", () => {
  // W41, 2026-11-09: one z6..16 complex source drew a z8 tile at z15 while the z15 tiles loaded,
  // edges 36 m (19 px) off. Mapbox takes a placeholder ancestor only down to its source's minzoom.
  const windows = [
    { tile_min_zoom: 6, tile_max_zoom: 16, render_min_zoom: 6, render_max_zoom: 22 },
    { tile_min_zoom: 6, tile_max_zoom: 17, render_min_zoom: 6, render_max_zoom: 22 },
    { tile_min_zoom: 14, tile_max_zoom: 17, render_min_zoom: 14, render_max_zoom: 22 },
    { tile_min_zoom: 10, tile_max_zoom: 17, render_min_zoom: 10, render_max_zoom: 22 },
    { tile_min_zoom: 5, tile_max_zoom: 16, render_min_zoom: 5, render_max_zoom: 16 },
    { tile_min_zoom: 6, tile_max_zoom: 16, render_min_zoom: 9, render_max_zoom: 22 },
  ];

  it.each(windows)(
    "draws every zoom of $tile_min_zoom..$tile_max_zoom from exactly one band",
    (layer) => {
      const bands = foundationVectorZoomBands(layer);
      for (let zoom = layer.render_min_zoom; zoom < layer.render_max_zoom; zoom += 0.5) {
        const drawing = bands.filter((b) => b.renderMinZoom <= zoom && zoom < b.renderMaxZoom);
        expect(drawing).toHaveLength(1);
        const [band] = drawing;
        // The tile the band asks for at this zoom, and the coarsest ancestor it may stand in with.
        const wanted = Math.min(Math.floor(zoom), band?.tileMaxZoom ?? 0);
        expect(wanted - (band?.tileMinZoom ?? 0)).toBeLessThan(FOUNDATION_VECTOR_ZOOM_BAND_LEVELS);
      }
      expect(bands.at(-1)?.cell).toBeNull();
      expect(bands.at(-1)?.tileMaxZoom).toBe(layer.tile_max_zoom);
    },
  );

  it("keeps a three-zoom unit in one source", () => {
    expect(
      foundationVectorZoomBands({
        tile_min_zoom: 14,
        tile_max_zoom: 16,
        render_min_zoom: 14,
        render_max_zoom: 22,
      }),
    ).toEqual([
      { cell: null, tileMinZoom: 14, tileMaxZoom: 16, renderMinZoom: 14, renderMaxZoom: 22 },
    ]);
  });

  it("opens the complex panel from a click on any band", () => {
    const mb = fakeMapbox();
    registerFoundationVectorUnit(mb, { complex }, "complex");
    const clicks: string[] = [];
    registerComplexClick(
      { ...mb, on: (_e: string, layerId: string) => clicks.push(layerId) },
      () => undefined,
    );
    expect(clicks.sort()).toEqual(foundationVectorUnitLayerIds(mb, "complex", "fill").sort());
    expect(clicks).toContain("complex@z8-fill");
  });
});
