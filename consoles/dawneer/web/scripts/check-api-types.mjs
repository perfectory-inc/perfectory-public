// Fails when a committed type file in src/api is not exactly what its platform's OpenAPI document
// generates. The documents themselves are pinned to the Rust code by the platforms' tests, so together
// the two checks keep the screens' types equal to the API.
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import openapiTS, { astToString } from "openapi-typescript";

const here = dirname(fileURLToPath(import.meta.url));
const foundation = resolve(here, "../../../../platforms/foundation-platform/generated/openapi");
const identity = resolve(here, "../../../../platforms/identity-platform/generated/openapi");
// Each committed type file and the OpenAPI document it must equal.
const pairs = [
  [foundation, "lineage-review.v1.json", "foundation.d.ts"],
  [foundation, "catalog.v1.json", "catalog.d.ts"],
  [foundation, "data-catalog.v1.json", "data-catalog.d.ts"],
  [foundation, "listing.v1.json", "listing.d.ts"],
  [foundation, "member.v1.json", "member.d.ts"],
  [foundation, "data.v1.json", "data.d.ts"],
  [identity, "identity.v1.json", "identity.d.ts"],
];

const normalize = (text) => text.replaceAll("\r\n", "\n").trim();
let stale = 0;
for (const [docs, spec, types] of pairs) {
  const url = new URL(`file:///${resolve(docs, spec).replaceAll("\\", "/")}`);
  const generated = normalize(astToString(await openapiTS(url)));
  const current = normalize(readFileSync(resolve(here, "../src/api", types), "utf8"));
  // The committed file carries openapi-typescript's banner; compare the generated body only.
  if (!current.endsWith(generated)) {
    console.error(`src/api/${types} is stale against ${spec}: run \`pnpm api:generate\` and commit the result.`);
    stale += 1;
  }
}
if (stale) process.exit(1);
console.log(`OK dawneer api types match ${pairs.length} OpenAPI documents`);
