import * as z from "zod/mini";
import type { components } from "@/lib/api/foundation-catalog.generated";
import platformHosts from "@/lib/platform-hosts.json";
import { env } from "@/lib/public-env";

type Contract = components["schemas"];
type SameKeys<A, B> = [Exclude<keyof A, keyof B> | Exclude<keyof B, keyof A>] extends [never]
  ? unknown
  : never;

/**
 * Ties a trust-boundary schema to its type generated from the pinned Catalog OpenAPI snapshot: the
 * parsed output must be assignable to the contract type and name exactly its fields, so a contract
 * field added, removed or retyped fails `tsc` instead of drifting silently.
 */
function contract<Generated>() {
  return <S extends z.ZodMiniType<Generated>>(schema: S & SameKeys<z.output<S>, Generated>): S =>
    schema;
}

type EnvLike = Record<string, string | undefined>;

const uuidSchema = z.uuid();

const safeGenerationSchema = z.int().check(z.minimum(1), z.maximum(Number.MAX_SAFE_INTEGER));

/** The tile URL path segment naming patch archive N is `p<N>` (Catalog OpenAPI `patch_generation`). */
const PATCH_PATH_SEGMENT_PREFIX = "p";

const runtimeTilesUrlTemplateSchema = z.string().check(
  z.minLength(1),
  z.superRefine((value, ctx) => {
    for (const placeholder of ["{z}", "{x}", "{y}"]) {
      if (value.split(placeholder).length - 1 !== 1) {
        ctx.addIssue({
          code: "custom",
          message: `${placeholder} must occur exactly once`,
        });
      }
    }
    if (/[{}]/.test(value.replaceAll("{z}", "").replaceAll("{x}", "").replaceAll("{y}", ""))) {
      ctx.addIssue({ code: "custom", message: "unknown URL placeholder" });
    }
    let parsed: URL;
    try {
      parsed = new URL(value);
    } catch {
      ctx.addIssue({ code: "custom", message: "tile URL must be absolute" });
      return;
    }
    if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
      ctx.addIssue({ code: "custom", message: "tile URL must use http or https" });
    }
    if (
      parsed.protocol === "http:" &&
      !["localhost", "127.0.0.1", "[::1]"].includes(parsed.hostname)
    ) {
      ctx.addIssue({ code: "custom", message: "http tile URLs are loopback-only" });
    }
  }),
);

const zoomSchema = z.int().check(z.minimum(0), z.maximum(24));
const martinIdentifierSchema = z
  .string()
  .check(
    z.minLength(1),
    z.maxLength(128),
    z.regex(/^[A-Za-z][A-Za-z0-9_-]*$/, "Martin identifiers must be stable safe names"),
  );

export type VectorTileSource = {
  type: "vector";
  tiles: [string];
  minzoom: number;
  maxzoom: number;
  promoteId?: string;
};

const RuntimeTileLayerSchema = contract<Contract["VectorTileRuntimeLayerResponse"]>()(
  z
    .strictObject({
      source_layer: z
        .string()
        .check(
          z.minLength(1),
          z.regex(/^[A-Za-z][A-Za-z0-9_-]{0,127}$/, "source_layer must be a Martin identifier"),
        ),
      feature_id_property: z
        .string()
        .check(
          z.minLength(1),
          z.regex(/^[a-z][a-z0-9_]*$/, "feature_id_property must be lower-case"),
        ),
      tile_min_zoom: zoomSchema,
      tile_max_zoom: zoomSchema,
      render_min_zoom: zoomSchema,
      render_max_zoom: zoomSchema,
      feature_filter_properties: z.record(z.string(), z.string()),
    })
    .check(
      z.superRefine((layer, ctx) => {
        if (layer.tile_min_zoom > layer.tile_max_zoom) {
          ctx.addIssue({ code: "custom", message: "tile zoom range is inverted" });
        }
        if (layer.render_min_zoom > layer.render_max_zoom) {
          ctx.addIssue({ code: "custom", message: "render zoom range is inverted" });
        }
      }),
    ),
);

const DynamicPostgisSourceSchema = contract<
  Extract<Contract["VectorTileRuntimeSourceResponse"], { kind: "dynamic_postgis" }>
>()(
  z
    .strictObject({
      kind: z.literal("dynamic_postgis"),
      martin_source_id: martinIdentifierSchema,
      tiles_url_template: runtimeTilesUrlTemplateSchema,
      cache_policy: z.literal("no_store"),
    })
    .check(
      z.superRefine((source, ctx) => {
        if (/[?#]/.test(source.tiles_url_template)) {
          ctx.addIssue({
            code: "custom",
            message: "dynamic PostGIS tile URLs must not use query/hash cache selectors",
            path: ["tiles_url_template"],
          });
        }
      }),
    ),
);

const StaticPmtilesSourceSchema = contract<
  Extract<Contract["VectorTileRuntimeSourceResponse"], { kind: "static_pmtiles" }>
>()(
  z.strictObject({
    kind: z.literal("static_pmtiles"),
    martin_source_id: martinIdentifierSchema,
    tiles_url_template: runtimeTilesUrlTemplateSchema,
    pmtiles_object_key: z.string().check(z.minLength(1)),
    pmtiles_file_asset_id: uuidSchema,
    pmtiles_sha256: z.string().check(z.regex(/^[0-9a-f]{64}$/)),
    pmtiles_bytes: z.int().check(z.positive()),
    patch_generation: z.optional(z.nullable(safeGenerationSchema)),
  }),
);

const RuntimeLineageSchema = contract<Contract["VectorTileRuntimeLineageResponse"]>()(
  z.strictObject({
    source_record_id: uuidSchema,
    source_file_asset_ids: z.array(uuidSchema).check(z.minLength(1)),
  }),
);

const RuntimePublicationUnitSchema = contract<Contract["VectorTilePublicationUnitResponse"]>()(
  z.strictObject({
    data_revision: uuidSchema,
    serving_generation: safeGenerationSchema,
    active_release_id: uuidSchema,
    canonical_iceberg_snapshot_id: z.string().check(z.regex(/^[1-9][0-9]*$/)),
    source: z.discriminatedUnion("kind", [DynamicPostgisSourceSchema, StaticPmtilesSourceSchema]),
    layers: z
      .record(z.string().check(z.minLength(1)), RuntimeTileLayerSchema)
      .check(z.refine((value) => Object.keys(value).length > 0)),
    lineage: RuntimeLineageSchema,
  }),
);

// Not strict at this level: the manifest file the gateway serves keeps `refresh_after_seconds` until the next tile
// release writes it again, and refusing it would leave the map without tiles.
const VectorTileRuntimeManifestSchema = contract<Contract["VectorTileRuntimeManifestResponse"]>()(
  z
    .object({
      schema_version: z.literal(2),
      current_version: uuidSchema,
      manifest_generation: safeGenerationSchema,
      published_at: z.iso.datetime({ offset: true }),
      publication_units: z
        .record(z.string().check(z.minLength(1)), RuntimePublicationUnitSchema)
        .check(z.refine((units) => Object.keys(units).length > 0)),
    })
    .check(
      z.superRefine((manifest, ctx) => {
        const sourceIds = new Set<string>();
        for (const [unitName, unit] of Object.entries(manifest.publication_units)) {
          if (!martinIdentifierSchema.safeParse(unitName).success) {
            ctx.addIssue({
              code: "custom",
              message: "publication unit names must be safe Martin identifiers",
              path: ["publication_units", unitName],
            });
          }
          validateRuntimePublicationUnit(unitName, unit, ctx);
          if (sourceIds.has(unit.source.martin_source_id)) {
            ctx.addIssue({
              code: "custom",
              message: "Martin source ids must be globally unique",
              path: ["publication_units", unitName, "source", "martin_source_id"],
            });
          } else {
            sourceIds.add(unit.source.martin_source_id);
          }
        }
      }),
    ),
);

function validateRuntimePublicationUnit(
  unitName: string,
  unit: z.infer<typeof RuntimePublicationUnitSchema>,
  ctx: z.core.$RefinementCtx,
): void {
  // A static unit's URL names the patch archive the manifest selects, `p<N>`.
  const patchGeneration =
    unit.source.kind === "static_pmtiles" ? unit.source.patch_generation : null;
  const routeSuffix =
    patchGeneration == null
      ? `/${unit.source.martin_source_id}/{z}/{x}/{y}`
      : `/${unit.source.martin_source_id}/${PATCH_PATH_SEGMENT_PREFIX}${patchGeneration}/{z}/{x}/{y}`;
  if (!unit.source.tiles_url_template.endsWith(routeSuffix)) {
    ctx.addIssue({
      code: "custom",
      message: "Martin tile URL must end with its declared source id and tile placeholders",
      path: ["publication_units", unitName, "source", "tiles_url_template"],
    });
  }
  const sourceLayers = new Set<string>();
  for (const [layerName, layer] of Object.entries(unit.layers)) {
    if (!martinIdentifierSchema.safeParse(layerName).success) {
      ctx.addIssue({
        code: "custom",
        message: "runtime layer names must be safe Martin identifiers",
        path: ["publication_units", unitName, "layers", layerName],
      });
    }
    if (sourceLayers.has(layer.source_layer)) {
      ctx.addIssue({
        code: "custom",
        message: "Martin source-layer ids must be unique within a publication unit",
        path: ["publication_units", unitName, "layers", layerName, "source_layer"],
      });
    } else {
      sourceLayers.add(layer.source_layer);
    }
  }
  if (unit.source.kind !== "static_pmtiles") return;

  const expectedFilename = `${unitName}-${unit.active_release_id}.pmtiles`;
  const objectFilename = unit.source.pmtiles_object_key.split("/").at(-1);
  if (
    objectFilename !== expectedFilename ||
    unit.source.martin_source_id !== expectedFilename.slice(0, -".pmtiles".length)
  ) {
    ctx.addIssue({
      code: "custom",
      message: "static PMTiles source id must equal its release-addressed filename stem",
      path: ["publication_units", unitName, "source"],
    });
  }
}

export type VectorTileRuntimeManifest = z.infer<typeof VectorTileRuntimeManifestSchema>;
export type VectorTileRuntimePublicationUnit = z.infer<typeof RuntimePublicationUnitSchema>;
export type VectorTileRuntimeFetchResult = {
  manifest: VectorTileRuntimeManifest;
  etag: string | undefined;
  notModified: boolean;
};

export function resolveVectorTileRuntimeEnv(): EnvLike {
  return {
    NEXT_PUBLIC_TILES_MANIFEST_URL: env.NEXT_PUBLIC_TILES_MANIFEST_URL,
  };
}

// The runtime manifest the tile gateway serves, which the map reads when the environment names no other.
const TILE_GATEWAY_RUNTIME_MANIFEST = platformHosts.vector_tile_runtime_manifest;

export function resolveVectorTileAllowedOrigins(
  env: EnvLike = resolveVectorTileRuntimeEnv(),
): string[] {
  // The runtime manifest's host: the tiles it names are on it, and connect-src is fixed before it is read.
  return [new URL(resolveVectorTileRuntimeManifestUrl(env)).origin];
}

/** The one runtime manifest the map reads. */
export function resolveVectorTileRuntimeManifestUrl(
  env: EnvLike = resolveVectorTileRuntimeEnv(),
): string {
  return nonempty(env.NEXT_PUBLIC_TILES_MANIFEST_URL) ?? TILE_GATEWAY_RUNTIME_MANIFEST;
}

/** Fetches v2 with a standards-compliant conditional ETag request. */
export async function fetchVectorTileRuntimeManifest(
  fetcher: typeof fetch = fetch,
  env: EnvLike = resolveVectorTileRuntimeEnv(),
  options: { etag?: string; previous?: VectorTileRuntimeManifest; signal?: AbortSignal } = {},
): Promise<VectorTileRuntimeFetchResult> {
  const manifestUrl = resolveVectorTileRuntimeManifestUrl(env);
  const headers: Record<string, string> = { accept: "application/json" };
  if (options.etag) headers["if-none-match"] = options.etag;
  const response = await fetcher(manifestUrl, {
    headers,
    cache: "no-store",
    signal: options.signal,
  });
  if (response.status === 304) {
    if (!options.previous) throw new Error("v2 manifest returned 304 without a previous manifest");
    return { manifest: options.previous, etag: options.etag, notModified: true };
  }
  if (!response.ok)
    throw new Error(`vector tile runtime manifest fetch failed: ${response.status}`);
  const manifest = parseVectorTileRuntimeManifest(await response.json());
  return { manifest, etag: response.headers.get("etag") ?? undefined, notModified: false };
}

/** Parses v2 only; unknown schema versions fail closed. */
export function parseVectorTileRuntimeManifest(input: unknown): VectorTileRuntimeManifest {
  return VectorTileRuntimeManifestSchema.parse(input);
}

/** Builds a Mapbox vector source from a complete v2 unit without object-key substitution. */
export function buildVectorTileRuntimeSource(
  unit: VectorTileRuntimePublicationUnit,
  layer: string,
): VectorTileSource {
  const layerMetadata = unit.layers[layer];
  if (!layerMetadata) throw new Error(`vector tile runtime layer is missing: ${layer}`);
  const source: VectorTileSource = {
    type: "vector",
    tiles: [unit.source.tiles_url_template],
    minzoom: layerMetadata.tile_min_zoom,
    maxzoom: layerMetadata.tile_max_zoom,
    promoteId: layerMetadata.feature_id_property,
  };
  return source;
}

function nonempty(value: string | undefined): string | undefined {
  const trimmed = value?.trim();
  return trimmed ? trimmed : undefined;
}
