import { readFile } from "node:fs/promises";

import { describe, expect, it } from "vitest";

import frontDoor from "../../../../config/cdn-front-door.contract.json";
import connectionContract from "../../../../config/r2-connections.contract.json";

describe("generated Wrangler configuration", () => {
  it("projects the single R2 contract without credentials", async () => {
    const text = await readFile(new URL("../wrangler.parcel.jsonc", import.meta.url), "utf8");
    const config = JSON.parse(text) as Record<string, unknown>;
    const gateway = connectionContract.parcel_by_pnu_gateway;
    const lakehouse = connectionContract.connections.lakehouse;

    expect(gateway.r2_binding).toMatch(/^FOUNDATION_PLATFORM_(?!R2_)[A-Z0-9_]+$/);
    expect(config.name).toBe(gateway.worker_name);
    expect(config.main).toBe("src/index.ts");
    expect(config.compatibility_date).toBe(gateway.compatibility_date);
    expect(config.workers_dev).toBe(false);
    expect(config.r2_buckets).toEqual([
      {
        binding: gateway.r2_binding,
        bucket_name: lakehouse.expected_values.FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET,
      },
    ]);
    // The CORS list comes from the contract and the deploy sets it (no keep_vars).
    expect(config.keep_vars).toBeUndefined();
    expect(config.vars).toEqual({ [gateway.allowed_origins_binding]: connectionContract.browser_origins.origins.join(",") });
    expect(text).not.toMatch(/remote|account_id|access_key|secret/i);
    expect(text).not.toContain('"*"');
  });

  it("serves exactly the hostnames the contract names, and nothing wildcarded", async () => {
    const text = await readFile(new URL("../wrangler.parcel.jsonc", import.meta.url), "utf8");
    const config = JSON.parse(text) as { routes?: { pattern: string; custom_domain: boolean }[] };
    const gateway = connectionContract.parcel_by_pnu_gateway;

    // 앞문의 원점 이름만 붙는다: 공개 주소(api.perfectory.io)는 CloudFront 의 CNAME 이고 경로를 그대로 넘긴다.
    const door = frontDoor.doors.catalog;
    expect(config.routes).toEqual(
      [...gateway.public_hostname_aliases, door.origin_hostname].map((pattern) => ({ pattern, custom_domain: true })),
    );
    expect(text).not.toContain(frontDoor.fronts.api.public_hostname);
    for (const route of config.routes ?? []) {
      expect(route.pattern).toMatch(/^[a-z0-9.-]+$/);
    }
  });

  it("manifest and objects live under one serving root the binding can reach", () => {
    const layout = connectionContract.parcel_by_pnu_gateway.object_key;
    expect(layout.manifest_object.startsWith(`${layout.root}/`)).toBe(true);
    expect(layout.manifest_object.slice(layout.root.length + 1)).not.toContain("/");
  });
});
