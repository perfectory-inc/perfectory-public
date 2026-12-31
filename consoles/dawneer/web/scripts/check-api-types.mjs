// Fails when a committed type file in src/api is not exactly what its platform's OpenAPI document
// generates. The documents themselves are pinned to the Rust code by the platform's tests, so together
// the two checks keep the screens' types equal to the API.
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import openapiTS, { astToString } from "openapi-typescript";
import { DOORS, staffDoors } from "./staff-doors.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const foundation = resolve(here, "../../../../platforms/foundation-platform/generated/openapi");
// Each committed type file and the OpenAPI document it must equal.
const pairs = [
  ["lineage-review.v1.json", "foundation.d.ts"],
  ["catalog.v1.json", "catalog.d.ts"],
  ["data-catalog.v1.json", "data-catalog.d.ts"],
  ["listing.v1.json", "listing.d.ts"],
  ["member.v1.json", "member.d.ts"],
  ["data.v1.json", "data.d.ts"],
  ["staff-accounts.v1.json", "staff-accounts.d.ts"],
];

const normalize = (text) => text.replaceAll("\r\n", "\n").trim();
let stale = 0;
for (const [spec, types] of pairs) {
  const url = new URL(`file:///${resolve(foundation, spec).replaceAll("\\", "/")}`);
  const generated = normalize(astToString(await openapiTS(url)));
  const current = normalize(readFileSync(resolve(here, "../src/api", types), "utf8"));
  // The committed file carries openapi-typescript's banner; compare the generated body only.
  if (!current.endsWith(generated)) {
    console.error(`src/api/${types} is stale against ${spec}: run \`pnpm api:generate\` and commit the result.`);
    stale += 1;
  }
}
if (readFileSync(DOORS, "utf8").replaceAll("\r\n", "\n") !== staffDoors()) {
  console.error("src/api/staff-doors.json is stale: run `pnpm api:generate` and commit the result.");
  stale += 1;
}
if (stale) process.exit(1);
console.log(`OK dawneer api types match ${pairs.length} OpenAPI documents`);
