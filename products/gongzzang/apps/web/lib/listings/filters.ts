import {
  type CardSearchSort,
  cardSearchSortValues,
  type ListingFilter,
  type ListingType,
  listingFilterSchema,
  type TransactionType,
  valueListOf,
} from "@gongzzang/api-types";

export type { ListingType, TransactionType };
export type SortKey = CardSearchSort;

/** The card list's filter (the catalog's `ListingFilter`) plus its sort. */
export type ListingFilters = ListingFilter & { sort: SortKey };

/** A change to the filters; `undefined` clears a filter. */
export type ListingFiltersPatch = { [K in keyof ListingFilters]?: ListingFilters[K] | undefined };

export const DEFAULT_LISTING_FILTERS: ListingFilters = { sort: "created_at_desc" };

type CatalogProperty = {
  type?: string;
  items?: { $ref?: string };
  allOf?: { $ref?: string }[];
};

const PROPERTIES = listingFilterSchema.properties as Record<string, CatalogProperty>;

function valuesOf(property: CatalogProperty): readonly string[] | undefined {
  const reference = property.items?.$ref ?? property.allOf?.[0]?.$ref;
  return reference ? valueListOf(reference) : undefined;
}

/** Reads one catalog filter from its query-string form; `undefined` when absent or invalid. */
function parseValue(property: CatalogProperty, raw: string): unknown {
  const values = valuesOf(property);
  if (property.type === "array") {
    const items = raw
      .split(",")
      .map((s) => s.trim())
      .filter((s) => s !== "" && (!values || values.includes(s)));
    return items.length > 0 ? items : undefined;
  }
  if (property.type === "number" || property.type === "integer") {
    const n = Number(raw);
    return raw !== "" && Number.isFinite(n) ? n : undefined;
  }
  if (values && !values.includes(raw)) return undefined;
  return raw === "" ? undefined : raw;
}

/** Drops cleared filters so the object holds only set ones. */
export function applyFiltersPatch(
  filters: ListingFilters,
  patch: ListingFiltersPatch,
): ListingFilters {
  const next: Record<string, unknown> = { ...filters, ...patch };
  for (const [name, value] of Object.entries(next)) {
    if (value === undefined || (Array.isArray(value) && value.length === 0)) delete next[name];
  }
  return next as ListingFilters;
}

export function parseFiltersFromSearchParams(sp: URLSearchParams): ListingFilters {
  const sortRaw = sp.get("sort");
  const sort: SortKey = cardSearchSortValues.includes(sortRaw as SortKey)
    ? (sortRaw as SortKey)
    : "created_at_desc";
  const patch: Record<string, unknown> = { sort };
  for (const [name, property] of Object.entries(PROPERTIES)) {
    const raw = sp.get(name);
    if (raw !== null) patch[name] = parseValue(property, raw);
  }
  return applyFiltersPatch(DEFAULT_LISTING_FILTERS, patch as ListingFiltersPatch);
}

/** The filter alone (no sort): the marker filter registration body. */
export function filterOf(filters: ListingFilters): ListingFilter {
  const { sort: _sort, ...filter } = filters;
  return filter;
}

export function toSearchParams(f: ListingFilters): URLSearchParams {
  const sp = new URLSearchParams();
  const filter = filterOf(f) as Record<string, unknown>;
  for (const name of Object.keys(PROPERTIES)) {
    const value = filter[name];
    if (value === undefined) continue;
    sp.set(name, Array.isArray(value) ? value.join(",") : String(value));
  }
  if (f.sort !== "created_at_desc") sp.set("sort", f.sort);
  return sp;
}
