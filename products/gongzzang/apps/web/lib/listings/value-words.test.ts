import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { listingWords } from "./words";

type Schema = {
  $ref?: string;
  const?: string;
  enum?: string[];
  items?: Schema;
  oneOf?: Schema[];
};
const CONTRACT = resolve(
  __dirname,
  "../../../../../../platforms/foundation-platform/generated/openapi/listing.v1.json",
);
const schemas: Record<string, Schema & { properties?: Record<string, Schema> }> = JSON.parse(
  readFileSync(CONTRACT, "utf8"),
).components.schemas;
const words: Record<string, Record<string, string>> = listingWords.listings.values;

/** Lists no screen names a value of from `listings.values`; a new list is titled in the contract or joins these. */
const UNSAID = new Set([
  "building_register_type",
  "installation_type",
  "listing_source",
  "operation_type",
  "place_unresolved_reason",
  // "All of it" is another thing of a sale and of a lease: the form and the detail word it by the deal.
  "scope",
  "status",
  "structure_type",
]);

function valuesOf(schema: Schema): string[] {
  const named = schema.$ref ? (schemas[schema.$ref.split("/").at(-1) ?? ""] ?? {}) : schema;
  return [
    ...(named.const ? [named.const] : []),
    ...(named.enum ?? []),
    ...(named.items ? valuesOf(named.items) : []),
    ...(named.oneOf ?? []).flatMap(valuesOf),
  ];
}

/** `deal_type` is worded as `DealType`, an option's list under its own name. */
function wordsOf(property: string): Record<string, string> {
  const pascal = property.replace(/(^|_)([a-z])/g, (_, _start, letter) => letter.toUpperCase());
  return words[pascal] ?? words[property] ?? {};
}

describe("the listing contract's values", () => {
  it("each have a word, so no screen shows a message's own name", () => {
    const said = ["Listing", "Space", "Parcel", "Facilities", "HoistCrane", "Occupancy"]
      .flatMap((name) => {
        const properties = Object.entries(schemas[name]?.properties ?? {});
        expect(properties, name).not.toEqual([]);
        // A `kind` is worded by what it is a kind of.
        return properties.map(
          ([property, schema]) => [property === "kind" ? `${name}Kind` : property, schema] as const,
        );
      })
      .filter(([property]) => !UNSAID.has(property))
      .flatMap(([property, schema]) => valuesOf(schema).map((value) => [property, value] as const));
    expect(said).toContainEqual(["OccupancyKind", "vacant"]);
    expect(said).toContainEqual(["directions", "north"]);
    expect(said.filter(([property, value]) => !wordsOf(property)[value])).toEqual([]);
  });
});
