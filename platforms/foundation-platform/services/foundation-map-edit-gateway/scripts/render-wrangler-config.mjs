import { readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

const contractUrl = new URL("../../../config/r2-connections.contract.json", import.meta.url);
const frontDoorUrl = new URL("../../../config/cdn-front-door.contract.json", import.meta.url);
const outputUrl = new URL("../wrangler.jsonc", import.meta.url);

export function render(contract, frontDoor) {
  const gateway = contract.map_edit_gateway;
  if (gateway === undefined) throw new Error("map_edit_gateway is missing from the connection contract");
  // The Worker answers only its front door's origin hostname (config/cdn-front-door.contract.json): the
  // public hostname is CloudFront's CNAME, and the deploy attaches exactly the domains this config names
  // (Wrangler drops the rest).
  const doors = Object.values(frontDoor.doors ?? {}).filter((entry) => entry.gateway === "map_edit_gateway");
  const fronts = Object.values(frontDoor.fronts ?? {}).map((front) => front.public_hostname);
  const origin = doors[0]?.origin_hostname;
  if (doors.length !== 1 || typeof origin !== "string" || origin === "" ||
    origin === gateway.public_hostname || fronts.includes(origin)) {
    throw new Error("map_edit_gateway needs exactly one front door with its own origin_hostname");
  }
  const hostnames = [...(gateway.public_hostname_aliases ?? []), origin];
  if (hostnames.some((hostname) => typeof hostname !== "string" || hostname === "")) {
    throw new Error("map_edit_gateway.public_hostname_aliases must be non-empty strings");
  }
  for (const key of ["d1_binding", "d1_database_name", "write_token_binding", "allowed_origins_binding"]) {
    if (typeof gateway[key] !== "string" || gateway[key] === "") {
      throw new Error(`map_edit_gateway.${key} must be a non-empty string`);
    }
  }
  const rum = gateway.real_user_metrics;
  for (const key of ["analytics_engine_binding", "analytics_engine_dataset"]) {
    if (typeof rum?.[key] !== "string" || rum[key] === "") {
      throw new Error(`map_edit_gateway.real_user_metrics.${key} must be a non-empty string`);
    }
  }
  // The browser apps that may read this Worker (r2-connections browser_origins): set by the deploy, never by hand.
  const origins = contract.browser_origins?.origins;
  if (!Array.isArray(origins) || origins.length === 0 || origins.some((o) => URL.parse(o)?.origin !== o)) {
    throw new Error("browser_origins.origins must be a non-empty list of origins");
  }
  const vars = { [gateway.allowed_origins_binding]: origins.join(",") };
  // No database_id: Wrangler provisions the database on first deploy and keeps it linked, so no
  // account-specific identifier is committed. The write token is a secret and never rendered.
  return `${JSON.stringify(
    {
      $schema: "node_modules/wrangler/config-schema.json",
      name: gateway.worker_name,
      main: "src/index.ts",
      upload_source_maps: true,
      compatibility_date: gateway.compatibility_date,
      workers_dev: false,
      vars,
      routes: hostnames.map((hostname) => ({ pattern: hostname, custom_domain: true })),
      d1_databases: [
        {
          binding: gateway.d1_binding,
          database_name: gateway.d1_database_name,
          migrations_dir: "migrations",
        },
      ],
      // The Gongzzang web's real-user timings; the dataset is made on first write.
      analytics_engine_datasets: [
        { binding: rum.analytics_engine_binding, dataset: rum.analytics_engine_dataset },
      ],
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
