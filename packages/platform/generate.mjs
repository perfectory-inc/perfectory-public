// Writes generated/ from the platform services' OpenAPI documents: for each service its types, one function an
// operation and the TanStack Query options of each, and the table of what a web's relay passes on (relay.ts).
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { createClient } from "@hey-api/openapi-ts";

process.chdir(fileURLToPath(new URL(".", import.meta.url)));

/** The services a web calls as its member; each is a folder here and an entry of package.json `exports`. */
const SERVICES = ["listing", "member"];
const document = (service) =>
  JSON.parse(
    readFileSync(
      `../../platforms/foundation-platform/generated/openapi/${service}.v1.json`,
      "utf8",
    ),
  );

/** As a caller here meets it: `through` names every write that does not name itself. */
function forCallers(service) {
  const given = document(service);
  for (const { post } of Object.values(given.paths)) {
    const key = post?.parameters?.find(({ name }) => name === "Idempotency-Key");
    if (key) key.required = false;
  }
  return given;
}

for (const service of SERVICES) {
  await createClient({
    input: forCallers(service),
    output: { path: `generated/${service}` },
    logs: { level: "error" },
    plugins: [
      // `through` puts the address before the path, so the document's own server is not the client's.
      {
        name: "@hey-api/client-next",
        throwOnError: true,
        runtimeConfigPath: "./browser",
        baseUrl: false,
      },
      "@hey-api/typescript",
      "@hey-api/sdk",
      { name: "@tanstack/react-query", mutationOptions: true },
    ],
  });
}

// An operation is relayed when its service answers a member's token, or anyone (`{}`); the latter says `signedIn: false`.
// A staff's, a service's or an undeclared operation is not in the table, so no relay can reach it.
const forWeb = (door) => "memberToken" in door || Object.keys(door).length === 0;
const operations = SERVICES.flatMap((service) =>
  Object.entries(document(service).paths).flatMap(([path, methods]) =>
    Object.entries(methods)
      .filter(([, operation]) => operation.security?.some(forWeb))
      .map(([method, { operationId, security }]) => ({
        service,
        operationId,
        method: method.toUpperCase(),
        path,
        signedIn: security.every((door) => "memberToken" in door),
      })),
  ),
);
const twice = operations.find(
  (one, at) =>
    operations.findIndex((other) => other.method === one.method && other.path === one.path) !== at,
);
if (twice) throw new Error(`two services answer ${twice.method} ${twice.path}`);

writeFileSync(
  "generated/relay.ts",
  `// Written by generate.mjs.
export type Service = ${SERVICES.map((service) => JSON.stringify(service)).join(" | ")};
export type RelayedOperation = {
  readonly service: Service;
  readonly operationId: string;
  readonly method: string;
  readonly path: string;
  readonly signedIn: boolean;
};
export const RELAYED: readonly RelayedOperation[] = ${JSON.stringify(operations, null, 2)};
`,
);
