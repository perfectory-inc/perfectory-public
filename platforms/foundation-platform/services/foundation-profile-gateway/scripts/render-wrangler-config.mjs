import { readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

const contractUrl = new URL("../../../config/r2-connections.contract.json", import.meta.url);
const frontDoorUrl = new URL("../../../config/cdn-front-door.contract.json", import.meta.url);
const outputUrl = new URL("../wrangler.jsonc", import.meta.url);

export function render(contract, frontDoor = { doors: {} }) {
  const gateway = contract.profile_gateway;
  const connection = contract.connections[gateway.connection];
  if (connection === undefined) {
    throw new Error(`profile_gateway.connection does not exist: ${gateway.connection}`);
  }
  const bucket = connection.expected_values.FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET;
  if (typeof bucket !== "string" || bucket === "") {
    throw new Error("lakehouse expected bucket is missing from the R2 connection contract");
  }
  // The deploy attaches exactly the domains this config names and drops the rest (Wrangler's
  // custom-domain publish replaces the Worker's set), so a hostname attached by hand in the
  // dashboard, as profiles.gongzzang.app was, leaves at the first deploy with routes (W123i).
  // Behind the Seoul front door the Worker answers the door's origin hostname, and
  // the public hostname is CloudFront's CNAME, not this Worker's custom domain.
  const door = Object.values(frontDoor.doors ?? {}).find((entry) => entry.gateway === "profile_gateway");
  if (door !== undefined && (!["cloudflare", "cloudfront"].includes(door.answered_by) ||
    typeof door.origin_hostname !== "string" || door.origin_hostname === gateway.public_hostname)) {
    throw new Error("the profiles front door needs answered_by cloudflare|cloudfront and its own origin_hostname");
  }
  const hostnames = [
    ...(door?.answered_by === "cloudfront" ? [] : [gateway.public_hostname]),
    ...(gateway.public_hostname_aliases ?? []),
    ...(door === undefined ? [] : [door.origin_hostname]),
  ];
  if (hostnames.some((hostname) => typeof hostname !== "string" || hostname === "")) {
    throw new Error("profile_gateway.public_hostname(_aliases) must be non-empty strings");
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
      r2_buckets: [{ binding: gateway.r2_binding, bucket_name: bucket }],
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
  const frontDoor = JSON.parse(await readFile(frontDoorUrl, "utf8"));
  const expected = render(contract, frontDoor);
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
