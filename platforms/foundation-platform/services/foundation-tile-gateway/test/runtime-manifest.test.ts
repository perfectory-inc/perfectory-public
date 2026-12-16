import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import { build } from "esbuild";
import { Miniflare } from "miniflare";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import connectionContract from "../../../config/r2-connections.contract.json";

// Root ADR-0254 §2, ADR-0636 §3: the runtime manifest the AWS asset tiles/runtime-manifest writes, served at the
// contract's path from the pointer object the publisher names.
const policy = connectionContract.vector_tile_gateway;
const manifest = policy.runtime_manifest;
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
      r2Buckets: [policy.r2_binding],
      bindings: { [policy.allowed_origins_binding]: ORIGIN },
      cache: true,
    });
  });

  afterEach(async () => { await runtime?.dispose(); });

  it("names the pointer object the publisher writes", () => {
    const kernel = readFileSync(fileURLToPath(new URL(
      "../../../crates/foundation-shared-kernel/src/events/catalog_v1.rs", import.meta.url)), "utf-8");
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

  it("refuses another origin and a write", async () => {
    expect((await runtime.dispatchFetch(URL_, { headers: { Origin: "https://elsewhere.example.test" } })).status).toBe(403);
    expect((await runtime.dispatchFetch(URL_, { method: "PUT", body: "x" })).status).toBe(405);
  });
});
