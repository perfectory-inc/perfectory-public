import { listingFilterSchema } from "@gongzzang/api-types";
import { filterOf, type ListingFilters } from "@/lib/listings/filters";
import { LISTING_MARKER_ID_PROPERTY } from "@/lib/map/marker-tile-contract";

type MapboxFilterExpression = unknown[];

type FilterRule = { op: "in" | "gte" | "lte" | "prefix" | "eq"; column: string };

const RULES = Object.fromEntries(
  Object.entries(listingFilterSchema.properties).map(([name, property]) => [
    name,
    (property as { "x-filter": FilterRule })["x-filter"],
  ]),
) as Record<string, FilterRule>;

/** One catalog filter as a MapLibre expression over the tile property its column names. */
function clauseOf({ op, column }: FilterRule, value: unknown): MapboxFilterExpression {
  const property = ["get", column];
  switch (op) {
    case "in":
      return ["in", property, ["literal", value]];
    case "gte":
      return [">=", ["to-number", property], value];
    case "lte":
      return ["<=", ["to-number", property], value];
    case "prefix":
      return ["==", ["slice", ["to-string", property], 0, String(value).length], value];
    case "eq":
      return ["==", property, value];
  }
}

/**
 * The instant layer filter while the server's filtered tiles load. Every clause comes from the
 * filter catalog; a property the tile does not carry passes, since the server already applied it.
 */
export function buildListingMarkerLayerFilter(
  filters: ListingFilters,
  tombstoneIds: Iterable<string> = [],
): MapboxFilterExpression {
  const clauses: MapboxFilterExpression = ["all"];
  const hiddenMarkerIds = [...tombstoneIds];

  if (hiddenMarkerIds.length > 0) {
    clauses.push(["!", ["in", ["get", LISTING_MARKER_ID_PROPERTY], ["literal", hiddenMarkerIds]]]);
  }

  const filter = filterOf(filters) as Record<string, unknown>;
  for (const [name, rule] of Object.entries(RULES)) {
    const value = filter[name];
    if (value === undefined) continue;
    clauses.push(["any", ["!", ["has", rule.column]], clauseOf(rule, value)]);
  }

  return clauses;
}
