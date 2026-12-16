import { spawn, spawnSync } from "node:child_process";
import { mkdtemp, open, readFile, rm, writeFile } from "node:fs/promises";
import http from "node:http";
import { tmpdir } from "node:os";
import { dirname, join, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { gunzipSync } from "node:zlib";

// One proof per lane (root ADR-0160): `node scripts/verify-local.mjs building|parcel` runs that
// lane's Wrangler config against a local R2.
const lane = process.argv[2];
if (lane !== "building" && lane !== "parcel") {
  throw new Error("usage: verify-local.mjs <building|parcel>");
}
const packageRoot = fileURLToPath(new URL("..", import.meta.url));
const contract = JSON.parse(
  await readFile(new URL("../../../config/r2-connections.contract.json", import.meta.url), "utf8"),
);
const gateway = contract[`${lane}_by_pnu_gateway`];
const wranglerConfig = `wrangler.${lane}.jsonc`;
const connection = contract.connections[gateway.connection];
const bucket = connection.expected_values.FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET;
// Synthetic PNU in the repository-reserved namespace (scripts/guard/public-fixture-safety.py).
const pnu = "9999900000100000000";
// The Worker reads format 1 until January (src/lane.ts packPolicy); the contract states the bake's format.
const packPolicy = { ...contract.by_pnu_section_packs, format_version: 1 };
// The lane serves from section packs only (root ADR-0274): the publisher's golden pack of the
// PNU's dong, under the lane's pack root. An object at the object lane's key is never read.
const fixtures = new URL("../test/fixtures/section-packs-format-1/", import.meta.url);
const packKey = `${gateway.section_packs.root}/documents/g1/${pnu.slice(0, packPolicy.unit_prefix_length)}${packPolicy.suffix}`;
const objectKey = `${gateway.object_key.root}/v7/${pnu}${gateway.object_key.suffix}`;
const requestPath = `${gateway.request_path.prefix}${pnu}`;
const bronzeKey = "bronze/vworld/2026/raw.jsonl";
const port = Number.parseInt(
  process.env.FOUNDATION_BY_PNU_GATEWAY_LOCAL_PORT ?? (lane === "building" ? "18789" : "18788"),
  10,
);
const prefix = join(tmpdir(), `foundation-${lane}-gateway-`);
const proofRoot = await mkdtemp(prefix);
const persistDir = join(proofRoot, "r2-state");
const objectFixture = join(proofRoot, "object.json");
const manifestFixture = join(proofRoot, "manifest.json");
const bronzeFixture = join(proofRoot, "bronze.jsonl");
const wranglerLogPath = join(proofRoot, "wrangler.log");
const wranglerBin = fileURLToPath(
  new URL("../node_modules/wrangler/bin/wrangler.js", import.meta.url),
);
const childEnv = {
  ...process.env,
  CI: "true",
  WRANGLER_SEND_METRICS: "false",
};
let server;
let logHandle;

function runWrangler(args) {
  const result = spawnSync(process.execPath, [wranglerBin, ...args], {
    cwd: packageRoot,
    env: childEnv,
    encoding: "utf8",
    timeout: 60_000,
  });
  if (result.error !== undefined || result.status !== 0) {
    process.stderr.write(result.stdout ?? "");
    process.stderr.write(result.stderr ?? "");
    throw result.error ?? new Error(`wrangler ${args[0]} exited ${String(result.status)}`);
  }
}

function request(path, { method = "GET", headers = {}, body } = {}) {
  return new Promise((resolveRequest, rejectRequest) => {
    const client = http.request(
      { hostname: "127.0.0.1", port, path, method, headers },
      (response) => {
        const chunks = [];
        response.on("data", (chunk) => chunks.push(chunk));
        response.on("end", () => {
          resolveRequest({
            status: response.statusCode ?? 0,
            headers: response.headers,
            body: Buffer.concat(chunks),
          });
        });
      },
    );
    client.setTimeout(5_000, () => client.destroy(new Error("local request timed out")));
    client.on("error", rejectRequest);
    if (body !== undefined) client.write(body);
    client.end();
  });
}

function assertStatus(label, actual, expected) {
  process.stdout.write(`${label.padEnd(28)} ${String(actual)}\n`);
  if (actual !== expected) throw new Error(`${label}: expected ${expected}, got ${actual}`);
}

async function waitForReady() {
  for (let attempt = 1; attempt <= 60; attempt += 1) {
    if (server.exitCode !== null) throw new Error("wrangler dev exited before readiness");
    try {
      const response = await request(requestPath);
      if (response.status === 200) return;
    } catch {
      // The listener is expected to refuse connections while workerd starts.
    }
    await new Promise((resolveTimer) => setTimeout(resolveTimer, 250));
  }
  throw new Error("wrangler dev readiness timed out");
}

async function stopServer() {
  if (server === undefined || server.exitCode !== null) return;
  if (process.platform === "win32") {
    spawnSync("taskkill", ["/pid", String(server.pid), "/t", "/f"], {
      encoding: "utf8",
      timeout: 10_000,
    });
  } else {
    server.kill("SIGTERM");
  }
  await Promise.race([
    new Promise((resolveExit) => server.once("exit", resolveExit)),
    new Promise((resolveTimer) => setTimeout(resolveTimer, 5_000)),
  ]);
  if (server.exitCode === null) server.kill("SIGKILL");
}

async function removeProofRoot(path) {
  for (let attempt = 1; attempt <= 20; attempt += 1) {
    try {
      await rm(path, { recursive: true, force: true });
      return;
    } catch (error) {
      if (error?.code !== "EBUSY" || attempt === 20) throw error;
      await new Promise((resolveTimer) => setTimeout(resolveTimer, 250));
    }
  }
}

try {
  const documents = JSON.parse(await readFile(new URL("documents.json", fixtures), "utf8"));
  const documentBody = Buffer.from(documents.base[pnu]);
  const documentSchema = `foundation-platform.${lane}_by_pnu_profile.v${lane === "building" ? 2 : 1}`;
  const manifestBody = Buffer.from(
    `${JSON.stringify({
      schema_version: 2,
      unit: `${lane}-by-pnu`,
      base_generation: 7,
      base_object_count: 2,
      document_schema_version: documentSchema,
      gold_table: `gold.${lane}_panel`,
      gold_iceberg_snapshot_id: "999990000000000001",
      reflected_gold_iceberg_snapshot_id: "999990000000000001",
      pnu_prefix_length: 5,
      patches: [],
      object_count: 2,
      published_at_utc: "2026-01-01T00:00:00Z",
      section_packs: {
        schema_version: packPolicy.manifest_section_packs_schema_version,
        format_version: packPolicy.format_version,
        unit_prefix_length: packPolicy.unit_prefix_length,
        document_schema_version: documentSchema,
        gold_table: `gold.${lane}_panel`,
        reflected_gold_iceberg_snapshot_id: "999990000000000001",
        document_count: 2,
        sections: [
          {
            name: "documents",
            generation: 1,
            gold_iceberg_snapshot_id: "999990000000000001",
            document_count: 2,
            pack_count: 1,
            patch_floor: 0,
          },
        ],
        patches: [],
      },
    })}\n`,
  );
  await writeFile(objectFixture, `{"pnu":"${pnu}","served_by":"objects"}\n`);
  await writeFile(manifestFixture, manifestBody);
  await writeFile(bronzeFixture, "{}\n");
  for (const [key, file] of [
    [packKey, fileURLToPath(new URL("g1-documents.pack", fixtures))],
    [objectKey, objectFixture],
    [gateway.object_key.manifest_object, manifestFixture],
  ]) {
    runWrangler([
      "r2",
      "object",
      "put",
      `${bucket}/${key}`,
      "--file",
      file,
      "--content-type",
      gateway.content_type,
      "--local",
      "--persist-to",
      persistDir,
    ]);
  }
  runWrangler([
    "r2",
    "object",
    "put",
    `${bucket}/${bronzeKey}`,
    "--file",
    bronzeFixture,
    "--local",
    "--persist-to",
    persistDir,
  ]);

  logHandle = await open(wranglerLogPath, "w");
  server = spawn(
    process.execPath,
    [
      wranglerBin,
      "dev",
      "--config",
      wranglerConfig,
      "--local",
      "--persist-to",
      persistDir,
      "--port",
      String(port),
      "--var",
      `${gateway.allowed_origins_binding}:http://localhost:3000`,
    ],
    { cwd: packageRoot, env: childEnv, stdio: ["ignore", logHandle.fd, logHandle.fd] },
  );
  await waitForReady();

  const canonical = await request(requestPath);
  assertStatus("canonical GET", canonical.status, 200);
  const served =
    canonical.headers["content-encoding"] === "gzip" ? gunzipSync(canonical.body) : canonical.body;
  if (!served.equals(documentBody)) {
    throw new Error("canonical GET bytes drifted — the manifest's packs were not what was served");
  }
  if (canonical.headers["cache-control"] !== gateway.cache_control) {
    throw new Error(`canonical GET cache-control drifted: ${canonical.headers["cache-control"]}`);
  }
  const etag = canonical.headers.etag;
  if (typeof etag !== "string" || etag === "") throw new Error("canonical GET omitted ETag");

  assertStatus(
    "conditional GET",
    (await request(requestPath, { headers: { "If-None-Match": etag } })).status,
    304,
  );
  assertStatus(
    `unbaked ${lane}`,
    (await request(`${gateway.request_path.prefix}9999900000200000000`)).status,
    404,
  );
  assertStatus(
    "malformed PNU",
    (await request(`${gateway.request_path.prefix}999990000010000000`)).status,
    404,
  );
  assertStatus("raw object key", (await request(`/${objectKey}`)).status, 404);
  assertStatus("Bronze allowlist", (await request(`/${bronzeKey}`)).status, 404);
  assertStatus(
    "raw traversal",
    (await request(`${gateway.request_path.prefix}../../bronze/x`)).status,
    404,
  );
  assertStatus(
    "encoded dot traversal",
    (await request(`${gateway.request_path.prefix}%2e%2e/%2e%2e/bronze/x`)).status,
    404,
  );
  assertStatus(
    "encoded slash traversal",
    (await request(`${gateway.request_path.prefix}${pnu}%2f..%2fbronze.json`)).status,
    404,
  );
  assertStatus(
    "PUT denied",
    (await request(requestPath, { method: "PUT", body: "mutated" })).status,
    405,
  );
  assertStatus(
    "disallowed Origin",
    (
      await request(requestPath, {
        headers: { Origin: "https://attacker.example.test" },
      })
    ).status,
    403,
  );
  process.stdout.write(`OK ${gateway.worker_name} local Wrangler/R2 proof\n`);
} catch (error) {
  if (logHandle !== undefined) {
    await logHandle.sync();
    process.stderr.write(await readFile(wranglerLogPath, "utf8"));
  }
  throw error;
} finally {
  await stopServer();
  await logHandle?.close();
  const resolved = resolve(proofRoot);
  const safePrefix = `${resolve(tmpdir())}${sep}foundation-${lane}-gateway-`;
  if (!resolved.startsWith(safePrefix) || dirname(resolved) !== resolve(tmpdir())) {
    throw new Error(`refusing to remove unexpected proof path: ${resolved}`);
  }
  await removeProofRoot(resolved);
}
