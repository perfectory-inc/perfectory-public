// Who may call each route of staff, from the platform's OpenAPI documents: the session's answer says by it what a person
// can do. `pnpm api:generate` writes it, and check-api-types.mjs holds it equal.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const documents = resolve(here, "../../../../platforms/foundation-platform/generated/openapi");
export const DOORS = resolve(here, "../src/api/staff-doors.json");

// The documents that hold a route of staff.
const DOCUMENTS = [
  "catalog.v1.json",
  "data-catalog.v1.json",
  "lineage-review.v1.json",
  "listing.v1.json",
  "member.v1.json",
  "staff-accounts.v1.json",
];

/** The roles that open each operation; none where anybody of the staff may. */
export function staffDoors() {
  const doors = {};
  for (const document of DOCUMENTS) {
    const { paths } = JSON.parse(readFileSync(resolve(documents, document), "utf8"));
    for (const { operationId, security = [] } of Object.values(paths).flatMap(Object.values)) {
      const door = security.find((asked) => asked.staffToken);
      if (!door) continue;
      if (operationId in doors) throw new Error(`two routes of staff are named ${operationId}`);
      doors[operationId] = door.staffToken;
    }
  }
  return `${JSON.stringify(doors, null, 2)}\n`;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) writeFileSync(DOORS, staffDoors());
