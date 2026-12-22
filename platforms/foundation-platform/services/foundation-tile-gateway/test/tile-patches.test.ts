import { zxyToTileId } from "pmtiles";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import connectionContract from "../../../config/r2-connections.contract.json";
import { archiveOf, FakeBucket, TILE_BYTES } from "./helpers/pmtiles";

// A patched unit's URL names its patch archive, /<source>/p<N>/z/x/y, and every answer is immutable.
const policy = connectionContract.vector_tile_gateway;
const patches = policy.patches;
const REVISION = policy.cache_key_revision;
const root = connectionContract.connections.tile_derivatives.expected_values.FOUNDATION_PLATFORM_R2_TILE_DERIVATIVES_PREFIX;
const UNIT = patches.units[0]!;
const SOURCE = `${UNIT}-00000000-0000-4000-8000-000000000004`;
const BASE = `${root}/${SOURCE}${policy.object_key.suffix}`;
const patchKey = (generation: number) => `${root}/${SOURCE}${patches.patch_infix}${generation}${policy.object_key.suffix}`;
const URL_ROOT = `https://tiles.example.test${policy.request_path.prefix}/${SOURCE}`;
const p = (generation: number) => `${patches.path_segment_prefix}${generation}`;
const PATCHED = new Uint8Array([0x1a, 0x01, 0x07]);
const REPATCHED = new Uint8Array([0x1a, 0x01, 0x08]);
const ID = { patched: zxyToTileId(1, 0, 0), gone: zxyToTileId(1, 0, 1) };

describe("foundation tile gateway patches", () => {
  let worker: typeof import("../src/index");
  let bucket: FakeBucket;
  let cached: Map<string, Response>;
  let pending: Promise<unknown>[];
  let env: Record<string, string | Pick<R2Bucket, "get"> | { limit(o: { key: string }): Promise<{ success: boolean }> }>;

  async function request(path: string, base = URL_ROOT): Promise<Response> {
    const response = await worker.default.fetch(new Request(`${base}/${path}`), env, {
      waitUntil(promise: Promise<unknown>) { pending.push(promise); },
    } as ExecutionContext);
    await Promise.all(pending);
    return response;
  }

  beforeEach(async () => {
    vi.resetModules();
    worker = await import("../src/index");
    bucket = new FakeBucket();
    bucket.objects.set(BASE, archiveOf(TILE_BYTES.map((bytes, id): [number, Uint8Array] => [id, bytes]), {
      tileCompression: 2,
    }));
    bucket.objects.set(patchKey(2), archiveOf([[ID.patched, PATCHED], [ID.gone, new Uint8Array()]], { tileCompression: 2 }));
    bucket.objects.set(patchKey(3), archiveOf([[ID.patched, REPATCHED]], { tileCompression: 2 }));
    cached = new Map();
    pending = [];
    env = { [policy.r2_binding]: bucket.binding(), [policy.allowed_origins_binding]: "https://app.example.test" };
    vi.stubGlobal("caches", { default: {
      async match(req: Request) { return cached.get(req.url)?.clone(); },
      async put(req: Request, response: Response) { cached.set(req.url, response.clone()); },
    } });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  async function body(response: Response): Promise<Uint8Array> {
    const bytes = new Uint8Array(await response.arrayBuffer());
    return new Uint8Array(await new Response(new Response(bytes).body!.pipeThrough(new DecompressionStream("gzip"))).arrayBuffer());
  }

  it("serves the base alone, immutable, under the base URL and reads no patch", async () => {
    const response = await request("1/0/0");
    expect(response.status).toBe(200);
    expect(await body(response)).toEqual(TILE_BYTES[1]);
    expect(response.headers.get("Cache-Control")).toBe(policy.cache_control);
    expect(bucket.reads.every((read) => read.key === BASE)).toBe(true);
  });

  it("serves a patched tile from the patch the URL names, a tombstone as 204, and every other tile from the base", async () => {
    const patched = await request(`${p(2)}/1/0/0`);
    expect(patched.status).toBe(200);
    expect(await body(patched)).toEqual(PATCHED);
    expect(patched.headers.get("Cache-Control")).toBe(policy.cache_control);
    expect(cached.has(`${URL_ROOT}/${p(2)}/1/0/0?v=${REVISION}`)).toBe(true);
    const gone = await request(`${p(2)}/1/0/1`);
    expect(gone.status).toBe(204);
    expect(gone.headers.get("Cache-Control")).toBe(policy.cache_control);
    const base = await request(`${p(2)}/0/0/0`);
    expect(await body(base)).toEqual(TILE_BYTES[0]);
    expect(base.headers.get("Cache-Control")).toBe(policy.cache_control);
    // A tile the patch does not hold keeps the base URL's edge copy.
    expect(cached.has(`${URL_ROOT}/0/0/0?v=${REVISION}`)).toBe(true);
    expect(cached.has(`${URL_ROOT}/${p(2)}/0/0/0?v=${REVISION}`)).toBe(false);
    // A tile in neither archive stays empty.
    expect((await request(`${p(2)}/1/1/1`)).status).toBe(204);
  });

  it("serves each patch generation under its own URL, and a new patch reads no base tile its edge copy holds", async () => {
    expect(await body(await request("0/0/0"))).toEqual(TILE_BYTES[0]);
    expect(await body(await request(`${p(2)}/1/0/0`))).toEqual(PATCHED);
    expect(await body(await request(`${p(3)}/1/0/0`))).toEqual(REPATCHED);
    // The earlier generation's URL still answers its own bytes: a rollback is the manifest naming it again.
    expect(await body(await request(`${p(2)}/1/0/0`))).toEqual(PATCHED);
    const baseTileReads = () => bucket.reads.filter((read) => read.key === BASE).length;
    const before = baseTileReads();
    expect(await body(await request(`${p(3)}/0/0/0`))).toEqual(TILE_BYTES[0]);
    expect(baseTileReads()).toBe(before);
  });

  it("answers 404 for a patch no publish wrote, and caches nothing", async () => {
    const response = await request(`${p(9)}/1/0/0`);
    expect(response.status).toBe(404);
    expect(cached.size).toBe(0);
  });

  it.each([
    ["a zero generation", `${patches.path_segment_prefix}0/1/0/0`],
    ["a padded generation", `${patches.path_segment_prefix}02/1/0/0`],
    ["a bare prefix", `${patches.path_segment_prefix}/1/0/0`],
    ["another prefix", "q2/1/0/0"],
  ])("refuses %s as noncanonical", async (_, path) => {
    expect((await request(path)).status).toBe(404);
    expect(bucket.reads.length).toBe(0);
  });

  it("refuses a patch URL for a unit the contract does not patch, and leaves its base immutable", async () => {
    const other = "synthetic_layer-00000000-0000-4000-8000-000000000001";
    bucket.objects.set(`${root}/${other}${policy.object_key.suffix}`, archiveOf([[0, TILE_BYTES[0]!]]));
    const base = `https://tiles.example.test${policy.request_path.prefix}/${other}`;
    expect((await request(`${p(2)}/0/0/0`, base)).status).toBe(404);
    const response = await request("0/0/0", base);
    expect(response.status).toBe(200);
    expect(response.headers.get("Cache-Control")).toBe(policy.cache_control);
  });

  it("answers a visitor who spent the period's allowance 429 before any read (visitor_rate_limit, W139b)", async () => {
    env[connectionContract.visitor_rate_limit.binding] = { limit: async () => ({ success: false }) };
    const response = await worker.default.fetch(new Request(`${URL_ROOT}/${p(2)}/0/0/0`, {
      headers: { "CF-Connecting-IP": "198.51.100.9" },
    }), env, { waitUntil(promise: Promise<unknown>) { pending.push(promise); } } as ExecutionContext);
    await Promise.all(pending);
    expect(response.status).toBe(429);
    expect(response.headers.get("Cache-Control")).toBe("no-store");
    expect(bucket.reads.length).toBe(0);
    expect(cached.size).toBe(0);
  });

  it("answers a warm patched tile from the edge copy without reading R2", async () => {
    await request(`${p(2)}/1/0/0`);
    const reads = bucket.reads.length;
    const warm = await request(`${p(2)}/1/0/0`);
    expect(await body(warm)).toEqual(PATCHED);
    expect(warm.headers.get("Cache-Control")).toBe(policy.cache_control);
    expect(bucket.reads.length).toBe(reads);
  });
});
