// Generates the web's zod schemas from the foundation's schema registry: for each
// registered subject the web consumes, the subject's current revision narrowed to the paths the
// web's pact in the registry says it reads, written where that pact names (`consumers[].at`).
// They are not committed: every script of this web that needs them runs `pnpm platform` first.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const REPOSITORY = resolve(dirname(fileURLToPath(import.meta.url)), "../../../../..");
const REGISTRY = "platforms/foundation-platform/contracts/schema-registry";
const CONSUMER = "web";

function pascal(name) {
  return name.replace(/(^|_)([a-z])/g, (_, __, letter) => letter.toUpperCase());
}

function types(node) {
  return node.type === undefined ? [] : [node.type].flat();
}

/// The zod expression of `node` at `path`, keeping the members `reads` reaches.
function zodOf(node, path, reads, indent) {
  const kinds = types(node).filter((kind) => kind !== "null");
  if (kinds.length !== 1) {
    throw new Error(`${path || "<root>"}: one type besides null, not ${types(node)}`);
  }
  const [kind] = kinds;
  if (node.enum !== undefined && !node["x-open-enum"]) {
    return `z.enum([${node.enum.map((value) => JSON.stringify(value)).join(", ")}])`;
  }
  switch (kind) {
    case "string":
      return node.pattern === undefined
        ? "z.string()"
        : `z.string().check(z.regex(/${node.pattern}/))`;
    case "integer":
      return "z.int()";
    case "number":
      return "z.number()";
    case "boolean":
      return "z.boolean()";
    case "array":
      return `z.array(${zodOf(node.items, `${path}[]`, reads, indent)})`;
    case "object":
      return objectOf(node, path, reads, indent);
    default:
      throw new Error(`${path || "<root>"}: type ${kind} is outside what the generator writes`);
  }
}

/// The zod object of `node` at `path`: the members `reads` reaches, each nullish unless required.
function objectOf(node, path, reads, indent) {
  const inner = `${indent}  `;
  const members = [];
  for (const [name, member] of Object.entries(node.properties ?? {})) {
    const at = path === "" ? name : `${path}.${name}`;
    const reached = (read) =>
      read === at || read.startsWith(`${at}.`) || read.startsWith(`${at}[]`);
    if (!reads.some(reached)) continue;
    const required = (node.required ?? []).includes(name);
    const nullable = types(member).includes("null");
    const written = zodOf(member, at, reads, inner);
    const wrap = !required ? "z.nullish" : nullable ? "z.nullable" : "";
    members.push(`${inner}${name}: ${wrap ? `${wrap}(${written})` : written},`);
  }
  return `z.object({\n${members.join("\n")}\n${indent}})`;
}

const registry = JSON.parse(readFileSync(resolve(REPOSITORY, REGISTRY, "registry.json"), "utf8"));
for (const entry of registry.subjects) {
  for (const consumer of entry.consumers.filter((c) => c.name === CONSUMER)) {
    const current = entry.revision;
    const short = entry.subject.replace(/^foundation-platform\./, "");
    const file = `${short}/${current.major}/${current.revision}.schema.json`;
    const schema = JSON.parse(readFileSync(resolve(REPOSITORY, REGISTRY, file), "utf8"));
    const reads = consumer.reads.map((read) => read.path);
    const name = pascal(short);
    writeFileSync(
      resolve(REPOSITORY, consumer.at),
      [
        `// Written by codegen/gen-schemas.mjs: ${entry.subject} major ${entry.major}, as far as the web's pact reads it.`,
        'import * as z from "zod/mini";',
        "",
        `export const ${name}Subject = ${JSON.stringify(entry.subject)};`,
        `export const ${name}Major = ${entry.major};`,
        "",
        `export const ${name}Schema = ${zodOf(schema, "", reads, "")};`,
        "",
      ].join("\n"),
    );
  }
}
