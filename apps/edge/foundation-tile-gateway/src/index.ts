import { Compression, PMTiles, ResolvedValueCache, TileType, type RangeResponse, type Source } from "pmtiles";
import { corsHeaders, parseAllowedOrigins, preflight } from "@perfectory/edge-worker/cors";
import { edition as editionFile, editionPolicy } from "@perfectory/edge-worker/edition";
import connectionContract from "../../../../config/r2-connections.contract.json";
import { tooManyRequests, type VisitorRateLimit, visitorRateLimitBinding, visitorSpent } from "@perfectory/edge-worker/visitor";

const policy = connectionContract.vector_tile_gateway;
// Every tile address sits under this prefix: CloudFront hands api.perfectory.io's path on unchanged.
const prefix = policy.request_path.prefix;
// The active v2 runtime manifest, the pointer object the AWS asset tiles/runtime-manifest
// writes, at a path no tile address can take.
const runtimeManifest = policy.runtime_manifest;
const connection = connectionContract.connections[policy.connection as keyof typeof connectionContract.connections];
const expectedValues: Readonly<Record<string, string>> = connection.expected_values;
const objectRoot = expectedValues[policy.object_key.root.expected_value];
const sourcePattern = new RegExp(`^(?:${policy.object_key.source_id_pattern})$`);
// The official cache owns bounded header/directory eviction, keyed by Source.getKey().
// Resolved values are safe across Worker requests; failed reads cannot poison later requests.
const archiveCache = new ResolvedValueCache(64);
const emptyTileCacheHeader = "X-Foundation-Empty-Tile";

interface Env {
  [binding: string]: string | Pick<R2Bucket, "get"> | VisitorRateLimit;
}

/// What this Worker reads of a runtime manifest; the rest passes through.
interface RuntimeManifest {
  publication_units: Record<string, { canonical_iceberg_snapshot_id: string }>;
}

interface TileAddress {
  sourceId: string;
  z: number;
  x: number;
  y: number;
}

class MissingArchive extends Error {}

// An archive's header and directories in the colo's edge cache: the
// isolate cache above is one isolate's, and on 2026-12-12 a cold tile through the front door spent 175-680 ms in the
// Worker (cfWorker), the slow half reading the header and directories again before the tile. The key names the
// immutable archive key and the range, under a synthetic origin no client URL can name.
const archiveCacheOrigin = `https://${policy.worker_name}.invalid/archive/`;
const ARCHIVE_ETAG_HEADER = "X-Archive-Etag";

class R2Source implements Source {
  /// Where tile data starts, once the header is known: every range before it is header or directory.
  tileDataOffset: number | undefined;
  /// Ranges read from R2 that go to the edge cache once they have parsed (`share`): bytes that did not
  /// make a valid header or directory are never shared.
  private fresh: [Request, Response][] = [];

  constructor(
    private readonly bucket: Pick<R2Bucket, "get">,
    private readonly key: string,
    private readonly ctx: ExecutionContext,
  ) {}

  getKey(): string {
    return this.key;
  }

  async getBytes(offset: number, length: number, _signal?: AbortSignal, etag?: string): Promise<RangeResponse> {
    const directory = offset === 0 || (this.tileDataOffset !== undefined && offset + length <= this.tileDataOffset);
    const cacheRequest = directory ? new Request(`${archiveCacheOrigin}${this.key}?offset=${offset}&length=${length}`) : null;
    if (cacheRequest !== null) {
      const cached = await caches.default.match(cacheRequest);
      const cachedEtag = cached?.headers.get(ARCHIVE_ETAG_HEADER);
      if (cached !== undefined && cachedEtag && (etag === undefined || cachedEtag === etag)) {
        return { data: await cached.arrayBuffer(), etag: cachedEtag };
      }
    }
    const object = await this.bucket.get(this.key, { range: { offset, length } });
    if (object === null) throw new MissingArchive();
    if (!("body" in object) || (etag !== undefined && object.etag !== etag)) {
      // Release keys are immutable: never combine cached directories with changed tile bytes.
      throw new Error("Immutable archive changed");
    }
    const data = await object.arrayBuffer();
    if (cacheRequest !== null) {
      this.fresh.push([cacheRequest, new Response(data.slice(0), {
        headers: { "Cache-Control": policy.cache_control, [ARCHIVE_ETAG_HEADER]: object.etag },
      })]);
    }
    return { data, etag: object.etag };
  }

  /// Puts the header and directory ranges this request read from R2 in the edge cache.
  share(): void {
    for (const [cacheRequest, response] of this.fresh) this.ctx.waitUntil(caches.default.put(cacheRequest, response));
    this.fresh = [];
  }
}

function canonicalTile(url: URL): TileAddress | null {
  // URL.search is empty for a bare '?', which is still a noncanonical request.
  if (url.href.includes("?") || url.hash !== "") return null;
  if (!url.pathname.startsWith(`${prefix}/`)) return null;
  const parts = url.pathname.slice(prefix.length).split("/");
  if (parts.length !== 5) return null;
  const sourceId = parts[1];
  if (sourceId === undefined || !sourcePattern.test(sourceId)) return null;
  const [zText, xText, yText] = parts.slice(2);
  if (![zText, xText, yText].every((part) => part !== undefined && /^(0|[1-9][0-9]*)$/.test(part))) {
    return null;
  }
  const z = Number(zText);
  const x = Number(xText);
  const y = Number(yText);
  if (!Number.isSafeInteger(z) || z > policy.max_zoom ||
    !Number.isSafeInteger(x) || !Number.isSafeInteger(y) || x >= 2 ** z || y >= 2 ** z) {
    return null;
  }
  return { sourceId, z, x, y };
}

function notModified(request: Request, etag: string | null): boolean {
  if (etag === null) return false;
  return (request.headers.get("If-None-Match") ?? "").split(",").some((entry) => {
    const candidate = entry.trim();
    return candidate === "*" || candidate.replace(/^W\//, "") === etag;
  });
}

function clientResponse(
  response: Response,
  request: Request,
  origin: string | null,
  allowed: ReadonlySet<string>,
  cacheControl: string,
): Response {
  const headers = new Headers(response.headers);
  headers.set("Cache-Control", cacheControl);
  for (const [name, value] of corsHeaders(origin, allowed)) headers.set(name, value);
  const tileStatus = headers.get(emptyTileCacheHeader) === "1" ? 204 : response.status;
  headers.delete(emptyTileCacheHeader);
  if (tileStatus === 204) headers.delete("Content-Length");
  const status = notModified(request, headers.get("ETag")) ? 304 : tileStatus;
  const noBody = request.method === "HEAD" || status === 304 || status === 204;
  if (noBody) void response.body?.cancel();
  return new Response(noBody ? null : response.body, {
    status,
    headers,
    // Both fresh and cache-hit gzip bodies are already encoded.
    encodeBody: "manual",
  });
}

interface Admitted {
  bucket: Pick<R2Bucket, "get">;
  origin: string | null;
  allowed: ReadonlySet<string>;
}

/// What every route asks before it reads: the method, the Worker's settings, the request's origin (a preflight is
/// answered here) and the visitor's allowance. A Response is the answer; otherwise what the route reads with.
async function admit(request: Request, env: Env): Promise<Response | Admitted> {
  if (!["GET", "HEAD", "OPTIONS"].includes(request.method)) {
    return new Response(null, { status: 405, headers: { Allow: "GET, HEAD, OPTIONS" } });
  }

  const bucket = env[policy.r2_binding];
  const rawAllowedOrigins = env[policy.allowed_origins_binding];
  if (
    typeof rawAllowedOrigins !== "string" ||
    typeof bucket !== "object" || bucket === null || !("get" in bucket) ||
    typeof objectRoot !== "string" || objectRoot === ""
  ) {
    return new Response(null, { status: 500 });
  }
  const allowed = parseAllowedOrigins(rawAllowedOrigins);
  if (allowed === null) return new Response(null, { status: 500 });
  const origin = request.headers.get("Origin");
  if (origin !== null && !allowed.has(origin)) return new Response(null, { status: 403 });
  if (request.method === "OPTIONS") return preflight(request, origin, allowed);
  // Each visitor's allowance (contract visitor_rate_limit, W139b): counted before any R2 or cache work.
  if (await visitorSpent(request, env[visitorRateLimitBinding], env[policy.load_token_binding])) {
    return tooManyRequests(corsHeaders(origin, allowed));
  }
  return { bucket, origin, allowed };
}

/// The edition in service and, where it names a list of tiles, the parcels' unit in it. Null where no edition is said yet;
/// it throws where the edition or its list cannot be read.
async function editionParcels(bucket: Admitted["bucket"], env: Env, ctx: ExecutionContext) {
  const lake = env[editionPolicy.r2_binding];
  const edition = await editionFile.served({
    read: async () => {
      if (typeof lake !== "object" || !("get" in lake)) throw new Error("the edition's bucket is not bound");
      const file = await lake.get(editionPolicy.object_key);
      return file !== null && "body" in file ? file.text() : null;
    },
    copyUrl: `https://${policy.worker_name}.invalid/serving-edition`,
    ctx,
  });
  if (edition === null) return null;
  const named = edition.files[editionPolicy.files.tiles];
  if (named === undefined) return { name: edition.name, etag: "", parcels: null };
  const list = await bucket.get(named);
  if (list === null || !("body" in list)) throw new Error("the edition's list of tiles is gone");
  const parcels = (await list.json<RuntimeManifest>()).publication_units[editionPolicy.tiles_unit];
  if (parcels === undefined) throw new Error("the edition's list of tiles names no parcels");
  return { name: edition.name, etag: list.etag, parcels };
}

/// The runtime manifest as last released, with the parcels of the edition in service (contract serving_edition): tiles
/// baked for the next one wait for it. It moves with every publication, so the client asks again each time (contract
/// runtime_manifest.cache_control) and an unchanged one is a 304 by its ETag.
async function fetchRuntimeManifest(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
  const admitted = await admit(request, env);
  if (admitted instanceof Response) return admitted;
  const { bucket, origin, allowed } = admitted;
  const [object, edition] = await Promise.all([
    bucket.get(runtimeManifest.object_key),
    // Without its header the answer says it is no edition's, which the probe outside refuses.
    editionParcels(bucket, env, ctx).catch(() => null),
  ]);
  if (object === null || !("body" in object)) return new Response(null, { status: 404, headers: corsHeaders(origin, allowed) });
  const headers = new Headers({
    "Content-Type": runtimeManifest.content_type,
    ETag: object.httpEtag,
    "X-Content-Type-Options": "nosniff",
  });
  let body: BodyInit = object.body;
  if (edition !== null) {
    headers.set(editionPolicy.header, edition.name);
    // A cache that is told 304 may keep the headers it has, the edition's name among them.
    headers.set("ETag", `"${edition.name}.${object.etag}.${edition.etag}"`);
    if (edition.parcels !== null) {
      const manifest = await object.json<RuntimeManifest>();
      const units = manifest.publication_units;
      // Baked again from the same snapshot (another address, other tiles of the same parcels): the edition's still.
      if (units[editionPolicy.tiles_unit]?.canonical_iceberg_snapshot_id !== edition.parcels.canonical_iceberg_snapshot_id) {
        units[editionPolicy.tiles_unit] = edition.parcels;
      }
      body = JSON.stringify(manifest);
    }
  }
  return clientResponse(new Response(body, { headers }), request, origin, allowed, runtimeManifest.cache_control);
}

async function fetchTile(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
  const tile = canonicalTile(new URL(request.url));
  if (tile === null) return new Response(null, { status: 404 });
  const admitted = await admit(request, env);
  if (admitted instanceof Response) return admitted;
  const { bucket, origin, allowed } = admitted;

  const key = `${objectRoot}/${tile.sourceId}${policy.object_key.suffix}`;
  // The revision keys out entries stored under older response headers (contract cache_key_revision).
  const cacheRequest = new Request(`${request.url}?v=${policy.cache_key_revision}`);
  const cached = await caches.default.match(cacheRequest);
  if (cached !== undefined) return clientResponse(cached, request, origin, allowed, policy.cache_control);

  // Directory decompression remains in archiveCache. Only tile bytes pass through unchanged.
  const source = new R2Source(bucket, key, ctx);
  const archive = new PMTiles(source, archiveCache, async (bytes) => bytes);
  const header = await archive.getHeader();
  source.tileDataOffset = header.tileDataOffset;
  if (header.specVersion !== 3 || header.tileType !== TileType.Mvt ||
    ![Compression.None, Compression.Gzip].includes(header.tileCompression) || header.etag === undefined) {
    return new Response(null, { status: 500 });
  }
  const data = await archive.getZxy(tile.z, tile.x, tile.y);
  source.share();
  const headers = new Headers({
    "Cache-Control": policy.cache_control,
    "Content-Type": policy.content_type,
    ETag: `"${header.etag}-${tile.z}-${tile.x}-${tile.y}"`,
    "X-Content-Type-Options": "nosniff",
  });
  if (data !== undefined) {
    headers.set("Content-Length", String(data.data.byteLength));
    if (header.tileCompression === Compression.Gzip) headers.set("Content-Encoding", "gzip");
  }
  const response = new Response(data?.data ?? null, {
    status: data === undefined ? 204 : 200,
    headers,
    encodeBody: "manual",
  });
  if (request.method === "GET") {
    // Cache backends do not reliably store null-body status 204 (including pinned Miniflare).
    // Store an empty 200 with a private marker; clientResponse restores 204 and strips it.
    const cacheHeaders = new Headers(headers);
    if (response.status === 204) cacheHeaders.set(emptyTileCacheHeader, "1");
    // workerd Response.clone() resets encodeBody to automatic. Reassert manual encoding on
    // the cache copy too, or a gzip archive becomes double-compressed on cache hits.
    ctx.waitUntil(caches.default.put(cacheRequest, new Response(response.clone().body, {
      status: 200,
      headers: cacheHeaders,
      encodeBody: "manual",
    })));
  }
  return clientResponse(response, request, origin, allowed, policy.cache_control);
}

export default {
  async fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    try {
      return new URL(request.url).pathname === runtimeManifest.path
        ? await fetchRuntimeManifest(request, env, ctx)
        : await fetchTile(request, env, ctx);
    } catch (error) {
      return new Response(null, { status: error instanceof MissingArchive ? 404 : 500 });
    }
  },
};

export { canonicalTile };
