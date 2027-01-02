import { readFile } from "node:fs/promises";

import { describe, expect, it } from "vitest";

import frontDoor from "../../../../config/cdn-front-door.contract.json";
import connectionContract from "../../../../config/r2-connections.contract.json";

describe("generated Wrangler configuration", () => {
  it("projects the single R2 contract and the contract's custom domains without credentials", async () => {
    const text = await readFile(new URL("../wrangler.jsonc", import.meta.url), "utf8");
    const config = JSON.parse(text) as Record<string, unknown>;
    const gateway = connectionContract.profile_gateway;
    const lakehouse = connectionContract.connections.lakehouse;

    expect(gateway.r2_binding).toMatch(/^FOUNDATION_PLATFORM_(?!R2_)[A-Z0-9_]+$/);
    expect(config.name).toBe(gateway.worker_name);
    expect(config.main).toBe("src/index.ts");
    expect(config.compatibility_date).toBe(gateway.compatibility_date);
    expect(config.workers_dev).toBe(false);
    expect(config.keep_vars).toBeUndefined();
    expect(config.vars).toEqual({ [gateway.allowed_origins_binding]: connectionContract.browser_origins.origins.join(",") });
    // Only the front door's origin: the public hostname is CloudFront's. A domain attached by hand in the
    // dashboard leaves at the first deploy with routes, because Wrangler's publish replaces the Worker's set.
    expect(config.routes).toEqual(
      [...gateway.public_hostname_aliases, frontDoor.doors.profiles.origin_hostname]
        .map((pattern) => ({ pattern, custom_domain: true })),
    );
    expect(config.r2_buckets).toEqual([
      {
        binding: gateway.r2_binding,
        bucket_name: lakehouse.expected_values.FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET,
      },
    ]);
    // Workers Logs (r2-connections worker_observability, W141).
    expect(config.observability).toEqual(connectionContract.worker_observability.wrangler);
    expect(text).not.toMatch(/remote|account_id|access_key|secret/i);
    expect(text).not.toContain('"*"');
    expect(text).not.toContain(frontDoor.fronts.api.public_hostname);
  });

  it("refuses a gateway without its front door", async () => {
    const { render } = await import(new URL("../scripts/render-wrangler-config.mjs", import.meta.url).href);
    const { profiles: _, ...otherDoors } = frontDoor.doors;
    expect(() => render(connectionContract, { ...frontDoor, doors: otherDoors })).toThrow(/front door/);
  });
});
