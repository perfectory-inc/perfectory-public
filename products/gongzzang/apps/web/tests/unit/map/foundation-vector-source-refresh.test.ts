// @vitest-environment node
import { describe, expect, it } from "vitest";
import { validateFoundationVectorManifest } from "@/lib/map/foundation-vector-layer-registry";
import { refreshFoundationVectorSources } from "@/lib/map/foundation-vector-source-refresh";
import { parseVectorTileRuntimeManifest } from "@/lib/map/vector-tile-manifest";

function manifest(servingGeneration: number, url: string) {
  return parseVectorTileRuntimeManifest({
    schema_version: 2,
    current_version: "0196e7e0-3c20-7000-8000-000000000052",
    manifest_generation: servingGeneration,
    refresh_after_seconds: 4,
    published_at: "2026-07-24T00:00:00Z",
    publication_units: {
      parcels: {
        data_revision: "0196e7e0-3c20-7000-8000-000000000061",
        serving_generation: servingGeneration,
        active_release_id: "0196e7e0-3c20-7000-8000-000000000062",
        canonical_iceberg_snapshot_id: "70000000000000001",
        source: {
          kind: "dynamic_postgis",
          martin_source_id: "parcels",
          tiles_url_template: url,
          cache_policy: "no_store",
        },
        layers: {
          parcels: {
            source_layer: "parcels",
            feature_id_property: "pnu",
            tile_min_zoom: 14,
            tile_max_zoom: 16,
            render_min_zoom: 14,
            render_max_zoom: 22,
            feature_filter_properties: { pnu: "pnu" },
          },
        },
        lineage: {
          source_record_id: "0196e7e0-3c20-7000-8000-000000000064",
          source_file_asset_ids: ["0196e7e0-3c20-7000-8000-000000000065"],
        },
      },
    },
  });
}

/** The parcels unit served from a static release, under patch archive `patch` when it is not null. */
function staticManifest(patch: number | null) {
  const release = "0196e7e0-3c20-7000-8000-000000000062";
  const id = `parcels-${release}`;
  const url =
    patch === null
      ? `https://tiles.example.com/${id}/{z}/{x}/{y}`
      : `https://tiles.example.com/${id}/p${patch}/{z}/{x}/{y}`;
  const base = manifest(3, "https://tiles.example.com/parcels/{z}/{x}/{y}");
  const parcels = base.publication_units.parcels;
  if (!parcels) throw new Error("test manifest must contain parcels");
  return parseVectorTileRuntimeManifest({
    ...base,
    publication_units: {
      parcels: {
        ...parcels,
        source: {
          kind: "static_pmtiles",
          martin_source_id: id,
          tiles_url_template: url,
          pmtiles_object_key: `gold/vector-tiles/releases/${id}.pmtiles`,
          pmtiles_file_asset_id: "0196e7e0-3c20-7000-8000-000000000067",
          pmtiles_sha256: "a".repeat(64),
          pmtiles_bytes: 10,
          patch_generation: patch,
        },
      },
    },
  });
}

describe("Foundation vector source refresh", () => {
  // Root ADR-0650: a patch keeps the release and its serving generation and moves the immutable URL.
  it("retargets a static unit when the manifest selects a new patch over the same release", () => {
    const tiles: string[] = [];
    const source = { setTiles: (next: string[]) => tiles.splice(0, tiles.length, ...next) };
    const mapbox = { getSource: () => source };
    const base = staticManifest(null);
    expect(refreshFoundationVectorSources(mapbox, base, staticManifest(null))).toEqual([]);
    const patched = staticManifest(2);
    expect(refreshFoundationVectorSources(mapbox, base, patched)).toEqual(["parcels"]);
    expect(tiles).toEqual([
      "https://tiles.example.com/parcels-0196e7e0-3c20-7000-8000-000000000062/p2/{z}/{x}/{y}",
    ]);
    expect(refreshFoundationVectorSources(mapbox, patched, staticManifest(3))).toEqual(["parcels"]);
    expect(tiles[0]).toContain("/p3/");
  });

  it("refuses a static URL that does not name the patch the manifest selects", () => {
    const patched = staticManifest(2);
    const parcels = patched.publication_units.parcels;
    if (parcels?.source.kind !== "static_pmtiles") throw new Error("static parcels expected");
    expect(() =>
      parseVectorTileRuntimeManifest({
        ...patched,
        publication_units: {
          parcels: { ...parcels, source: { ...parcels.source, patch_generation: 3 } },
        },
      }),
    ).toThrow(/tile URL/);
    expect(() =>
      parseVectorTileRuntimeManifest({
        ...patched,
        publication_units: {
          parcels: { ...parcels, source: { ...parcels.source, patch_generation: null } },
        },
      }),
    ).toThrow(/tile URL/);
  });

  it("retargets the existing source only when its serving generation changes", () => {
    const tiles = ["http://127.0.0.1:3110/parcels/{z}/{x}/{y}"];
    const source = { setTiles: (next: string[]) => tiles.splice(0, tiles.length, ...next) };
    const mapbox = { getSource: () => source };
    const previous = manifest(1, "http://127.0.0.1:3110/parcels/{z}/{x}/{y}");
    const unchanged = refreshFoundationVectorSources(mapbox, previous, previous);
    expect(unchanged).toEqual([]);
    expect(tiles).toEqual(["http://127.0.0.1:3110/parcels/{z}/{x}/{y}"]);

    const next = manifest(2, "https://tiles.example.com/parcels/{z}/{x}/{y}");
    const changed = refreshFoundationVectorSources(mapbox, previous, next);
    expect(changed).toEqual(["parcels"]);
    expect(tiles).toEqual(["https://tiles.example.com/parcels/{z}/{x}/{y}"]);
  });

  it("retargets every zoom band of a unit to the new release", () => {
    const retargeted = new Map<string, string[]>();
    const band = (id: string) => ({ setTiles: (next: string[]) => retargeted.set(id, next) });
    const sources: Record<string, ReturnType<typeof band>> = {
      parcels: band("parcels"),
      "parcels@z14": band("parcels@z14"),
    };
    const mapbox = { getSource: (id: string) => sources[id] };
    const next = manifest(2, "https://tiles.example.com/parcels/{z}/{x}/{y}");
    refreshFoundationVectorSources(
      mapbox,
      manifest(1, "http://127.0.0.1:3110/parcels/{z}/{x}/{y}"),
      next,
    );
    expect([...retargeted.keys()].sort()).toEqual(["parcels", "parcels@z14"]);
    expect(retargeted.get("parcels@z14")).toEqual([
      "https://tiles.example.com/parcels/{z}/{x}/{y}",
    ]);
  });

  it("fails closed when the manifest layer identity drifts from the registry", () => {
    const previous = manifest(1, "http://127.0.0.1:3110/parcels/{z}/{x}/{y}");
    const previousParcels = previous.publication_units.parcels;
    if (!previousParcels) throw new Error("test manifest must contain parcels");
    const previousLayer = previousParcels.layers.parcels;
    if (!previousLayer) throw new Error("test manifest must contain parcels layer");
    const drifted = parseVectorTileRuntimeManifest({
      ...previous,
      manifest_generation: 2,
      publication_units: {
        ...previous.publication_units,
        parcels: {
          ...previousParcels,
          serving_generation: 2,
          layers: {
            parcels: {
              ...previousLayer,
              source_layer: "parcel-boundaries",
            },
          },
        },
      },
    });
    expect(() =>
      refreshFoundationVectorSources(
        { getSource: () => ({ setTiles: () => undefined }) },
        previous,
        drifted,
      ),
    ).toThrow(/contract drift/);
  });

  it("skips a unit the Catalog publishes that this client does not own", () => {
    const previous = manifest(1, "http://127.0.0.1:3110/parcels/{z}/{x}/{y}");
    const parcels = previous.publication_units.parcels;
    if (!parcels) throw new Error("test manifest must contain parcels");
    const parcelLayer = parcels.layers.parcels;
    if (!parcelLayer) throw new Error("test manifest must contain parcels layer");
    const unknown = parseVectorTileRuntimeManifest({
      ...previous,
      manifest_generation: 2,
      publication_units: {
        ...previous.publication_units,
        anchors: {
          ...parcels,
          active_release_id: "0196e7e0-3c20-7000-8000-000000000066",
          serving_generation: 1,
          source: {
            ...parcels.source,
            martin_source_id: "anchors",
            tiles_url_template: "https://tiles.example.com/anchors/{z}/{x}/{y}",
          },
          layers: {
            anchors: {
              ...parcelLayer,
              source_layer: "anchors",
            },
          },
        },
      },
    });
    // Root ADR-0225 step 1b: the Catalog publishes a unit before a web release knows it. It is
    // never registered, and the units this client owns keep refreshing.
    const added: string[] = [];
    expect(
      refreshFoundationVectorSources(
        { getSource: () => undefined, addSource: (id) => void added.push(id) },
        previous,
        unknown,
      ),
    ).toEqual([]);
    expect(added).toEqual([]);
  });

  it("requires static Martin source ids to match the immutable release filename", () => {
    const dynamic = manifest(1, "http://127.0.0.1:3110/parcels/{z}/{x}/{y}");
    const parcels = dynamic.publication_units.parcels;
    if (!parcels) throw new Error("test manifest must contain parcels");
    const staticManifest = parseVectorTileRuntimeManifest({
      ...dynamic,
      publication_units: {
        parcels: {
          ...parcels,
          source: {
            kind: "static_pmtiles",
            martin_source_id: "parcels-0196e7e0-3c20-7000-8000-000000000062",
            tiles_url_template:
              "https://tiles.example.com/parcels-0196e7e0-3c20-7000-8000-000000000062/{z}/{x}/{y}",
            pmtiles_object_key:
              "gold/vector-tiles/releases/0196e7e0-3c20-7000-8000-000000000062/parcels-0196e7e0-3c20-7000-8000-000000000062.pmtiles",
            pmtiles_file_asset_id: "0196e7e0-3c20-7000-8000-000000000063",
            pmtiles_sha256: "a".repeat(64),
            pmtiles_bytes: 123,
          },
        },
      },
    });
    expect(() => validateFoundationVectorManifest(staticManifest)).not.toThrow();

    const staticParcels = staticManifest.publication_units.parcels;
    if (!staticParcels) throw new Error("static manifest must contain parcels");
    const drifted = {
      ...staticManifest,
      publication_units: {
        ...staticManifest.publication_units,
        parcels: {
          ...staticParcels,
          source: {
            kind: "static_pmtiles" as const,
            martin_source_id: "parcels",
            tiles_url_template:
              "https://tiles.example.com/parcels-0196e7e0-3c20-7000-8000-000000000062/{z}/{x}/{y}",
            pmtiles_object_key:
              "gold/vector-tiles/releases/0196e7e0-3c20-7000-8000-000000000062/parcels-0196e7e0-3c20-7000-8000-000000000062.pmtiles",
            pmtiles_file_asset_id: "0196e7e0-3c20-7000-8000-000000000063",
            pmtiles_sha256: "a".repeat(64),
            pmtiles_bytes: 123,
          },
        },
      },
    };
    expect(() => validateFoundationVectorManifest(drifted)).toThrow(
      /static Martin source identity/,
    );
  });
});
