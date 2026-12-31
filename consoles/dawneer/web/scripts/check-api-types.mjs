// Fails when a committed type file in src/api is not exactly what the platform's own document of the API generates: an
// OpenAPI document, or the schemas of published documents in the registry. The documents themselves are pinned to the
// Rust code by the platform's tests, so together the two checks keep the screens' types equal to the API.
// `write` (`pnpm api:generate`) writes the files instead.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import openapiTS, { astToString, COMMENT_HEADER } from "openapi-typescript";
import { DOORS, staffDoors } from "./staff-doors.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const foundation = resolve(here, "../../../../platforms/foundation-platform/generated/openapi");
const registry = resolve(here, "../../../../platforms/foundation-platform/contracts/schema-registry");

const spec = (documents, name) => pathToFileURL(resolve(documents, name));
const read = (path) => JSON.parse(readFileSync(path, "utf8"));

/** The published documents named here, each at its current revision, as an OpenAPI document of their schemas alone. */
function published(names) {
  const { subjects } = read(resolve(registry, "registry.json"));
  const schemas = Object.entries(names).map(([name, subject]) => {
    const { major, revision } = subjects.find((one) => one.subject === `foundation-platform.${subject}`).revision;
    return [name, read(resolve(registry, subject, `${major}/${revision}.schema.json`))];
  });
  return {
    openapi: "3.1.0",
    info: { title: "published documents", version: "1" },
    paths: {},
    components: { schemas: Object.fromEntries(schemas) },
  };
}

// Each committed type file and the document it must equal.
const sources = {
  "foundation.d.ts": spec(foundation, "lineage-review.v1.json"),
  "data-catalog.d.ts": spec(foundation, "data-catalog.v1.json"),
  "listing.d.ts": spec(foundation, "listing.v1.json"),
  "member.d.ts": spec(foundation, "member.v1.json"),
  "data.d.ts": spec(foundation, "data.v1.json"),
  "staff-accounts.d.ts": spec(foundation, "staff-accounts.v1.json"),
  "complexes.d.ts": published({
    ComplexIndex: "industrial_complex_index",
    ComplexProfile: "industrial_complex_gold_profile",
  }),
};

const write = process.argv[2] === "write";
let stale = 0;
for (const [types, source] of Object.entries(sources)) {
  const file = resolve(here, "../src/api", types);
  const generated = COMMENT_HEADER + astToString(await openapiTS(source));
  if (write) writeFileSync(file, generated);
  else if (readFileSync(file, "utf8").replaceAll("\r\n", "\n") !== generated) {
    console.error(`src/api/${types} is stale: run \`pnpm api:generate\` and commit the result.`);
    stale += 1;
  }
}
if (write) writeFileSync(DOORS, staffDoors());
else if (readFileSync(DOORS, "utf8").replaceAll("\r\n", "\n") !== staffDoors()) {
  console.error("src/api/staff-doors.json is stale: run `pnpm api:generate` and commit the result.");
  stale += 1;
}
if (stale) process.exit(1);
console.log(`OK dawneer api types ${write ? "written from" : "match"} ${Object.keys(sources).length} documents`);
