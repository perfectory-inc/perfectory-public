import { readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { rateLimitBinding } from "@perfectory/edge-worker/limits";

const contractUrl = new URL("../../../../config/r2-connections.contract.json", import.meta.url);
const frontDoorUrl = new URL("../../../../config/cdn-front-door.contract.json", import.meta.url);
const outputUrl = new URL("../wrangler.jsonc", import.meta.url);
// The per-visitor limit (visitor_rate_limit, W139b) follows the load test's visitor.
const load = JSON.parse(await readFile(new URL("../../../../config/load-test.contract.json", import.meta.url), "utf8"));

export function render(contract, frontDoor) {
  const gateway = contract.vector_tile_gateway;
  const connection = contract.connections[gateway.connection];
  if (connection === undefined) {
    throw new Error(`vector_tile_gateway.connection does not exist: ${gateway.connection}`);
  }
  const bucket = connection.expected_values.FOUNDATION_PLATFORM_R2_TILE_DERIVATIVES_BUCKET;
  if (typeof bucket !== "string" || bucket === "") {
    throw new Error("tile_derivatives expected bucket is missing from the R2 connection contract");
  }
  const root = connection.expected_values[gateway.object_key.root.expected_value];
  if (typeof root !== "string" || root === "" || root.startsWith("/") || root.endsWith("/")) {
    throw new Error("vector_tile_gateway.object_key.root must reference a relative connection prefix");
  }
  // The file of the edition in service lies in another bucket than the tiles (serving_edition).
  const edition = contract.serving_edition;
  const editionBucket = contract.connections[edition.connection]?.expected_values.FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET;
  if (typeof editionBucket !== "string" || editionBucket === "") {
    throw new Error("serving_edition.connection names no bucket");
  }
  // The Worker answers only its front door's origin hostname (config/cdn-front-door.contract.json): the
  // public hostname is CloudFront's CNAME, and the deploy attaches exactly the domains this config names
  // (Wrangler drops the rest).
  const doors = Object.values(frontDoor.doors ?? {}).filter((entry) => entry.gateway === "vector_tile_gateway");
  const fronts = Object.values(frontDoor.fronts ?? {}).map((front) => front.public_hostname);
  const origin = doors[0]?.origin_hostname;
  if (doors.length !== 1 || typeof origin !== "string" || origin === "" ||
    origin === gateway.public_hostname || fronts.includes(origin)) {
    throw new Error("vector_tile_gateway needs exactly one front door with its own origin_hostname");
  }
  const hostnames = [...(gateway.public_hostname_aliases ?? []), origin];
  if (hostnames.some((hostname) => typeof hostname !== "string" || hostname === "")) {
    throw new Error("vector_tile_gateway.public_hostname_aliases must be non-empty strings");
  }
  // The browser apps that may read this Worker (r2-connections browser_origins): set by the deploy, never by hand.
  const origins = contract.browser_origins?.origins;
  if (!Array.isArray(origins) || origins.length === 0 || origins.some((o) => URL.parse(o)?.origin !== o)) {
    throw new Error("browser_origins.origins must be a non-empty list of origins");
  }
  const vars = { [gateway.allowed_origins_binding]: origins.join(",") };
  return `${JSON.stringify(
    {
      $schema: "node_modules/wrangler/config-schema.json",
      name: gateway.worker_name,
      main: "src/index.ts",
      compatibility_date: gateway.compatibility_date,
      workers_dev: false,
      vars,
      routes: hostnames.map((hostname) => ({ pattern: hostname, custom_domain: true })),
      r2_buckets: [
        { binding: gateway.r2_binding, bucket_name: bucket },
        { binding: edition.r2_binding, bucket_name: editionBucket },
      ],
      ratelimits: [rateLimitBinding(contract, load, "vector_tile_gateway")],
      // Workers Logs (r2-connections worker_observability, W141): the contract's setting, verbatim.
      observability: contract.worker_observability.wrangler,
    },
    null,
    2,
  )}\n`;
}

async function main() {
  const mode = process.argv[2];
  if (!["--write", "--check"].includes(mode)) {
    throw new Error("usage: render-wrangler-config.mjs <--write|--check>");
  }
  const contract = JSON.parse(await readFile(contractUrl, "utf8"));
  const expected = render(contract, JSON.parse(await readFile(frontDoorUrl, "utf8")));
  if (mode === "--write") {
    await writeFile(outputUrl, expected, "utf8");
    return;
  }
  const actual = await readFile(outputUrl, "utf8");
  if (actual !== expected) {
    throw new Error(`${fileURLToPath(outputUrl)} drifted; run pnpm run config:render`);
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  await main();
}
