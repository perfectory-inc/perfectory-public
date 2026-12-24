// @vitest-environment node
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import openapiTS, { astToString } from "openapi-typescript";
import { describe, expect, it } from "vitest";

const webRoot = resolve(__dirname, "../../..");
// The provider's own document (SSOT item 20: no consumer copy); the generated types must be
// exactly what it produces.
const snapshot = resolve(
  webRoot,
  "../../../../platforms/foundation-platform/generated/openapi/catalog.v1.json",
);
const generated = resolve(webRoot, "lib/api/foundation-catalog.generated.ts");
const normalize = (text: string) => text.replaceAll("\r\n", "\n").trim();

describe("Foundation Catalog contract types", () => {
  it("are what the provider's OpenAPI document generates", async () => {
    const expected = normalize(
      astToString(await openapiTS(JSON.parse(readFileSync(snapshot, "utf8")))),
    );
    // The committed file carries openapi-typescript's banner; compare the generated body only.
    const current = normalize(readFileSync(generated, "utf8"));
    expect(
      current.endsWith(expected),
      "lib/api/foundation-catalog.generated.ts is stale: run `pnpm api:generate` and commit it",
    ).toBe(true);
  });
});
