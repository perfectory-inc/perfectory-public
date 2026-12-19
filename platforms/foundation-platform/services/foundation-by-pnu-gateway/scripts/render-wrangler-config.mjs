import { readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { rateLimitBinding } from "../../edge-visitor/limits.mjs";

/// One source, one Wrangler config per by-PNU lane: `wrangler.building.jsonc`,
/// `wrangler.parcel.jsonc` and one per pack-only lane of the contract's `by_pnu_lanes` (root
/// ADR-0190), each the lane's gateway block and a `define` that fixes the lane the bundle serves
/// (`src/lane.ts`). Deploy one with `wrangler deploy -c <file>`. A lane written as a host and a kind
/// has no Worker of its own: its host's Worker serves it by path.
const contractUrl = new URL("../../../config/r2-connections.contract.json", import.meta.url);
const frontDoorUrl = new URL("../../../config/cdn-front-door.contract.json", import.meta.url);
// The per-visitor limit (visitor_rate_limit, W139b) follows the load test's visitor.
const load = JSON.parse(await readFile(new URL("../../../config/load-test.contract.json", import.meta.url), "utf8"));

export const LANES = [
  "building",
  "parcel",
  ...Object.entries(JSON.parse(await readFile(contractUrl, "utf8")).by_pnu_lanes ?? {})
    .filter(([, entry]) => entry.host === undefined)
    .map(([lane]) => lane),
];

export function outputUrl(lane) {
  return new URL(`../wrangler.${lane}.jsonc`, import.meta.url);
}

export function render(contract, lane, frontDoor = { doors: {} }) {
  const block = contract.by_pnu_lanes?.[lane] === undefined ? `${lane}_by_pnu_gateway` : `by_pnu_lanes.${lane}`;
  const gateway = contract[`${lane}_by_pnu_gateway`] ?? contract.by_pnu_lanes?.[lane];
  if (gateway === undefined) throw new Error(`the contract has no ${block}`);
  const connection = contract.connections[gateway.connection];
  if (connection === undefined) {
    throw new Error(`${block}.connection does not exist: ${gateway.connection}`);
  }
  const bucket = connection.expected_values.FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET;
  if (typeof bucket !== "string" || bucket === "") {
    throw new Error("lakehouse expected bucket is missing from the R2 connection contract");
  }
  // The public hostname lives in the contract, nowhere else: the deploy attaches exactly the
  // domains the contract names, so moving the serving address is a one-line contract change.
  // The Seoul front door: the Worker also answers the door's origin hostname, which
  // CloudFront reads; once the door is switched to CloudFront the public hostname is its CNAME and no
  // longer this Worker's custom domain (Wrangler drops a domain the config no longer names).
  const door = Object.values(frontDoor.doors ?? {}).find((entry) => entry.gateway === block);
  if (door !== undefined && (!["cloudflare", "cloudfront"].includes(door.answered_by) ||
    typeof door.origin_hostname !== "string" || door.origin_hostname === gateway.public_hostname)) {
    throw new Error(`the ${block} front door needs answered_by cloudflare|cloudfront and its own origin_hostname`);
  }
  const hostnames = [
    ...(door?.answered_by === "cloudfront" ? [] : [gateway.public_hostname]),
    ...(gateway.public_hostname_aliases ?? []),
    ...(door === undefined ? [] : [door.origin_hostname]),
  ];
  if (hostnames.some((hostname) => typeof hostname !== "string" || hostname === "")) {
    throw new Error(`${block}.public_hostname(_aliases) must be non-empty strings`);
  }
  // An explicit CPU limit (Workers Paid, root ADR-0151 Revision): the contract's value, never the
  // plan's 30 s default, and inherited by the preview so the gate measures what the live Worker runs.
  const cpuMs = gateway.cpu_limit_ms;
  if (!Number.isSafeInteger(cpuMs) || cpuMs < 1 || typeof gateway.cpu_limit_reason !== "string") {
    throw new Error(`${block}.cpu_limit_ms must be a positive integer with a reason`);
  }
  // Where the Worker runs: beside the bucket, for the live Worker and the preview alike,
  // so the cut-over gate compares the two paths under one placement.
  const region = gateway.placement?.region;
  if (typeof region !== "string" || !/^(aws|gcp|azure):[a-z0-9-]+$/.test(region) || typeof gateway.placement_reason !== "string") {
    throw new Error(`${block}.placement must name a cloud region hint, with a reason`);
  }
  // Every answer names the version that produced it, from Cloudflare's version metadata
  // binding; bindings are not inherited, so the preview gets its own.
  const versionBinding = gateway.version_metadata_binding;
  if (typeof versionBinding !== "string" || !/^FOUNDATION_PLATFORM_[A-Z0-9_]+$/.test(versionBinding)) {
    throw new Error(`${block}.version_metadata_binding must name a FOUNDATION_PLATFORM_ binding`);
  }
  const versionMetadata = { binding: versionBinding };
  // Bindings are not inherited either: the preview counts its visitors under the live Worker's namespace.
  const ratelimits = [rateLimitBinding(contract, load, block)];
  // `define` is not inherited by an environment either: the preview bundles the same lane.
  const define = { __FOUNDATION_BY_PNU_LANE__: JSON.stringify(lane) };
  const packs = gateway.section_packs;
  // The cut-over gate's preview: its own Worker on its own hostname, so the
  // edge cache behaves as on the live custom domains, never a live route, and the binding that
  // lets it serve an unpublished pack generation set on it alone.
  const preview = packs?.preview_worker;
  if (preview !== undefined) {
    if (preview.worker_name === gateway.worker_name || hostnames.includes(preview.public_hostname)) {
      throw new Error("the preview Worker must not share the live Worker's name or hostnames");
    }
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
      define,
      limits: { cpu_ms: cpuMs },
      placement: { region },
      routes: hostnames.map((hostname) => ({ pattern: hostname, custom_domain: true })),
      r2_buckets: [{ binding: gateway.r2_binding, bucket_name: bucket }],
      version_metadata: versionMetadata,
      ratelimits,
      // Workers Logs (r2-connections worker_observability, W141): the contract's setting, verbatim.
      observability: contract.worker_observability.wrangler,
      ...(preview === undefined
        ? {}
        : {
            env: {
              [preview.wrangler_env]: {
                name: preview.worker_name,
                workers_dev: false,
                define,
                placement: { region },
                routes: [{ pattern: preview.public_hostname, custom_domain: true }],
                r2_buckets: [{ binding: gateway.r2_binding, bucket_name: bucket }],
                version_metadata: versionMetadata,
                ratelimits,
                observability: contract.worker_observability.wrangler,
                vars: { ...vars, [packs.preview_binding]: "true" },
              },
            },
          }),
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
  for (const lane of LANES) {
    const expected = render(contract, lane, frontDoor);
    if (mode === "--write") {
      await writeFile(outputUrl(lane), expected, "utf8");
      continue;
    }
    const actual = await readFile(outputUrl(lane), "utf8");
    if (actual !== expected) {
      throw new Error(`${fileURLToPath(outputUrl(lane))} drifted; run pnpm run config:render`);
    }
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  await main();
}
