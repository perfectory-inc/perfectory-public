import { readFile } from "node:fs/promises";

import { describe, expect, it } from "vitest";

import frontDoor from "../../../config/cdn-front-door.contract.json";
import connectionContract from "../../../config/r2-connections.contract.json";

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
    // The front door's origin is the Worker's custom domain; a door switched to CloudFront keeps the public
    // hostname off the Worker. A domain attached by hand in the dashboard leaves at the first
    // deploy with routes, because Wrangler's publish replaces the Worker's set (W123i).
    expect(config.routes).toEqual(
      [
        ...(frontDoor.doors.profiles.answered_by === "cloudfront" ? [] : [gateway.public_hostname]),
        ...gateway.public_hostname_aliases,
        frontDoor.doors.profiles.origin_hostname,
      ].map((pattern) => ({ pattern, custom_domain: true })),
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
  });
});
