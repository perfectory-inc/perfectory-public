// Writes generated/ from the platform's own documents: for each service its types, one function an operation and the
// TanStack Query options of each; the types of the documents it publishes; and what each web's relay passes on.
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { createClient } from "@hey-api/openapi-ts";

process.chdir(fileURLToPath(new URL(".", import.meta.url)));
const FOUNDATION = "../../platforms/foundation-platform";
const REGISTRY = `${FOUNDATION}/contracts/schema-registry`;
/** The generator reads that a value may be null in its type, and not among the values it may be. */
const nullSaid = (_, node) =>
  Array.isArray(node?.enum) && node.enum.includes(null) && !node.type
    ? { ...node, type: ["string", "null"] }
    : node;
const read = (path) => JSON.parse(readFileSync(path, "utf8"), nullSaid);

/** The services, each a folder here and an entry of package.json `exports`, and the webs whose relays pass it on. */
const SERVICES = {
  listing: ["member", "staff"],
  member: ["member", "staff"],
  "data-catalog": ["staff"],
  "lineage-review": ["staff"],
  "staff-accounts": ["staff"],
  data: ["staff"],
  catalog: [],
};
/** The published documents a web reads by their schema alone: their subjects in the registry, by the name of the type. */
const DOCUMENTS = {
  ComplexIndex: "industrial_complex_index",
  ComplexProfile: "industrial_complex_gold_profile",
};

const document = (service) => `${FOUNDATION}/generated/openapi/${service}.v1.json`;
const write = (folder, input, plugins) =>
  createClient({
    input,
    // The generator's own code is written for looser compilers than ours; its types are used as they are.
    output: { path: `generated/${folder}`, header: "// @ts-nocheck" },
    logs: { level: "silent" },
    // `page_token` is how a list of ours is asked for its next page; the others are the generator's own.
    parser: {
      pagination: {
        keywords: [
          "page_token",
          "before_seq",
          "after",
          "before",
          "cursor",
          "offset",
          "page",
          "start",
        ],
      },
    },
    plugins,
  });

for (const service of Object.keys(SERVICES)) {
  await write(service, read(document(service)), [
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
  ]);
}

const { subjects } = read(`${REGISTRY}/registry.json`);
const schemaOf = (subject) => {
  const { major, revision } = subjects.find(
    (one) => one.subject === `foundation-platform.${subject}`,
  ).revision;
  return read(`${REGISTRY}/${subject}/${major}/${revision}.schema.json`);
};
await write(
  "documents",
  {
    openapi: "3.1.0",
    info: { title: "published documents", version: "1" },
    paths: {},
    components: {
      schemas: Object.fromEntries(
        Object.entries(DOCUMENTS).map(([name, subject]) => [name, schemaOf(subject)]),
      ),
    },
  },
  ["@hey-api/typescript"],
);

const UUID = "[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}";
/** What a path's value may be, as a group of a URLPattern: an id of ours, a number, or a name of plain letters. */
const valuePattern = ({ name, schema }) => {
  if (schema.format === "uuid") return `:${name}(${UUID})`;
  return schema.type === "integer" ? `:${name}([0-9]{1,10})` : `:${name}([A-Za-z0-9_\\-]{1,128})`;
};
const patternOf = (path, parameters = []) =>
  parameters
    .filter((one) => one.in === "path")
    .reduce(
      (so, one) => so.replace(`{${one.name}}`, valuePattern(one)),
      path.replaceAll(":", "\\:"),
    );

/**
 * What the relay of the web for `who` passes on: what its service answers their token, or anyone (`{}`; those say
 * `signedIn: false`). A service's own or an undeclared operation is in no table, so no relay can reach it. `roles` are
 * the staff's the operation is for; none where all of them may.
 */
function relayed(who) {
  const token = `${who}Token`;
  const table = Object.keys(SERVICES)
    .filter((service) => SERVICES[service].includes(who))
    .flatMap((service) =>
      Object.entries(read(document(service)).paths).flatMap(([path, methods]) =>
        Object.entries(methods).flatMap(([method, { operationId, security = [], parameters }]) => {
          const anyone = security.some((door) => Object.keys(door).length === 0);
          const door = security.find((one) => token in one);
          if (!anyone && !door) return [];
          return {
            service,
            operationId,
            method: method.toUpperCase(),
            path,
            pattern: patternOf(path, parameters),
            signedIn: !anyone,
            roles: door?.[token] ?? [],
          };
        }),
      ),
    );
  // The documents everyone may read have no operation: the platform's own contract says where they are.
  if (who === "staff") {
    const at = read(
      `${FOUNDATION}/config/r2-connections.contract.json`,
    ).industrial_complex_documents;
    const keys = [at.index_object.replaceAll(".", "\\."), at.profile_path_pattern];
    const names = keys.map((key) => key.slice(at.key_root.length)).join("|");
    table.push({
      service: "documents",
      operationId: "industrialComplexDocument",
      method: "GET",
      path: `${at.request_prefix}*`,
      pattern: `${at.request_prefix}:document(${names})`,
      signedIn: false,
      roles: [],
    });
  }
  for (const key of [({ method, path }) => `${method} ${path}`, (one) => one.operationId]) {
    const twice = table.find((one, at) => table.findIndex((other) => key(other) === key(one)) < at);
    if (twice) throw new Error(`the ${who}'s relay would have two of ${key(twice)}`);
  }
  return table;
}

for (const [who, file] of [
  ["member", "relay"],
  ["staff", "relay-staff"],
]) {
  const table = relayed(who);
  const names = (pick) =>
    [...new Set(table.map(pick))].map((name) => JSON.stringify(name)).join(" | ");
  writeFileSync(
    `generated/${file}.ts`,
    `// Written by generate.mjs.
export type Service = ${names((one) => one.service)};
export type Operation = ${names((one) => one.operationId)};
export type RelayedOperation = {
  readonly service: Service;
  readonly operationId: Operation;
  readonly method: string;
  readonly path: string;
  readonly pattern: string;
  readonly signedIn: boolean;
  readonly roles: readonly string[];
};
export const RELAYED: readonly RelayedOperation[] = ${JSON.stringify(table, null, 2)};
`,
  );
}
