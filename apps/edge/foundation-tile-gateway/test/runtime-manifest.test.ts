import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import { build } from "esbuild";
import { Miniflare } from "miniflare";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import connectionContract from "../../../../config/r2-connections.contract.json";

// The runtime manifest the AWS asset tiles/runtime-manifest writes, served at the
// contract's path from the pointer object the publisher names.
const policy = connectionContract.vector_tile_gateway;
const manifest = policy.runtime_manifest;
const edition = connectionContract.serving_edition;
const URL_ = `https://tiles.example.test${manifest.path}`;
const ORIGIN = "https://app.example.test";
const BODY = JSON.stringify({ schema_version: 2, current_version: "00000000-0000-7000-8000-000000000001" });

describe("runtime manifest route", () => {
  let runtime: Miniflare;

  beforeEach(async () => {
    const bundle = await build({
      entryPoints: [fileURLToPath(new URL("../src/index.ts", import.meta.url))],
      bundle: true, format: "esm", platform: "browser", write: false,
      absWorkingDir: fileURLToPath(new URL("..", import.meta.url)),
    });
    const output = bundle.outputFiles[0];
    if (output === undefined) throw new Error("esbuild emitted no Worker module");
    runtime = new Miniflare({
      compatibilityDate: policy.compatibility_date,
      modules: [{ type: "ESModule", path: "index.mjs", contents: output.text }],
      r2Buckets: [policy.r2_binding, edition.r2_binding],
      bindings: { [policy.allowed_origins_binding]: ORIGIN },
      cache: true,
    });
  });

  afterEach(async () => { await runtime?.dispose(); });

  it("names the pointer object the publisher writes", () => {
    const kernel = readFileSync(fileURLToPath(new URL(
      "../../../../crates/foundation-shared-kernel/src/vector_tile_manifest.rs", import.meta.url)), "utf-8");
    expect(kernel).toMatch(new RegExp(`VECTOR_TILE_RUNTIME_MANIFEST_POINTER_OBJECT_KEY: &str =\\s*"${manifest.object_key}";`));
    // Its immutable copies, which every tile lane's credentials reach beside the pointer (infra/aws collect.tf).
    expect(kernel).toContain(`format!("${manifest.copies_prefix}{manifest_id}.json")`);
  });

  it("is 404 until the asset wrote it, then serves it fresh with its ETag and CORS", async () => {
    expect((await runtime.dispatchFetch(URL_)).status).toBe(404);
    const bucket = await runtime.getR2Bucket(policy.r2_binding);
    await bucket.put(manifest.object_key, BODY);
    const response = await runtime.dispatchFetch(URL_, { headers: { Origin: ORIGIN } });
    expect(response.status).toBe(200);
    expect(await response.text()).toBe(BODY);
    expect(response.headers.get("Content-Type")).toBe(manifest.content_type);
    expect(response.headers.get("Cache-Control")).toBe(manifest.cache_control);
    expect(response.headers.get("Access-Control-Allow-Origin")).toBe(ORIGIN);
    const etag = response.headers.get("ETag");
    expect(etag).not.toBeNull();
    const again = await runtime.dispatchFetch(URL_, { headers: { "If-None-Match": etag ?? "" } });
    expect(again.status).toBe(304);
    await bucket.put(manifest.object_key, BODY.replace("0001", "0002"));
    expect((await runtime.dispatchFetch(URL_, { headers: { "If-None-Match": etag ?? "" } })).status).toBe(200);
  });

  describe("in an edition", () => {
    const named = `${manifest.copies_prefix}edition.json`;
    const release = (snapshot: string, active_release_id: string) => ({ canonical_iceberg_snapshot_id: snapshot, active_release_id });
    const written = (parcels: object, zoning: object) =>
      JSON.stringify({ schema_version: 2, manifest_generation: 2, publication_units: { [edition.tiles_unit]: parcels, zoning } });
    const file = JSON.stringify({ schema_version: edition.schema_version, edition: "209912-1", files: { [edition.files.tiles]: named } });

    /// The answer while the pointer holds `active`, the edition's file `said` and the list it names `list`.
    async function answered(active: string, said: string, list: string | null) {
      const tiles = await runtime.getR2Bucket(policy.r2_binding);
      await tiles.put(manifest.object_key, active);
      if (list !== null) await tiles.put(named, list);
      await (await runtime.getR2Bucket(edition.r2_binding)).put(edition.object_key, said);
      const response = await runtime.dispatchFetch(URL_);
      return { response, body: await response.text() };
    }

    it("shows the edition's parcels and every other unit as last released, and says which edition", async () => {
      const { response, body } = await answered(
        written(release("2", "next"), release("8", "new")), file, written(release("1", "edition"), release("7", "old")));
      expect(JSON.parse(body)).toEqual(JSON.parse(written(release("1", "edition"), release("8", "new"))));
      expect(response.headers.get(edition.header)).toBe("209912-1");
      const again = await runtime.dispatchFetch(URL_, { headers: { "If-None-Match": response.headers.get("ETag") ?? "" } });
      expect(again.status).toBe(304);
    });

    it("shows the same parcels baked again at once", async () => {
      const active = written(release("1", "again"), release("8", "new"));
      const { response, body } = await answered(active, file, written(release("1", "edition"), release("7", "old")));
      expect(JSON.parse(body)).toEqual(JSON.parse(active));
      expect(response.headers.get(edition.header)).toBe("209912-1");
    });

    it("is the pointer's where the edition names no list of tiles, and says which edition", async () => {
      const active = written(release("2", "next"), release("8", "new"));
      const { response, body } = await answered(active, JSON.stringify({ ...JSON.parse(file), files: {} }), null);
      expect(body).toBe(active);
      expect(response.headers.get(edition.header)).toBe("209912-1");
      expect(response.headers.get("ETag")).toContain("209912-1");
    });

    it.each([["its file is torn", "{", null], ["its list is gone", file, null], ["its list is no manifest", file, "{}"]])(
      "is the pointer's while %s", async (_, said, list) => {
        const active = written(release("2", "next"), release("8", "new"));
        const { response, body } = await answered(active, said, list);
        expect(body).toBe(active);
        expect(response.headers.get(edition.header)).toBeNull();
      });
  });

  it("refuses another origin and a write", async () => {
    expect((await runtime.dispatchFetch(URL_, { headers: { Origin: "https://elsewhere.example.test" } })).status).toBe(403);
    expect((await runtime.dispatchFetch(URL_, { method: "PUT", body: "x" })).status).toBe(405);
  });
});
