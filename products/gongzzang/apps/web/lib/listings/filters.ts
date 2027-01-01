import catalog from "./listing-filters.json";

/**
 * One listing filter as declared_definitions.py writes it: a listing contract property with `x-listing.filter`, or a
 * place attribute of the filter catalog (`prefix`: a code prefix). `slider.stops`: the amounts its handles stop at.
 */
export type ListingFilterSpec = {
  name: string;
  op: "in" | "range" | "eq" | "prefix";
  type: string;
  values?: readonly (string | boolean)[];
  slider?: { stops?: readonly number[] };
};

/** The listing filters, in the contract's order: the ones the platform's list takes in a CQL2 filter. */
export const LISTING_FILTERS = catalog.filters as readonly ListingFilterSpec[];

/** The amounts a range filter's slider stops at. */
export const stopsOf = (name: string): number[] => [
  ...(LISTING_FILTERS.find((spec) => spec.name === name)?.slider?.stops ?? []),
];

/** A range filter's two bounds; an unset bound is unbounded. */
export type RangeValue = [number | undefined, number | undefined];

/** The set filters by contract name: `in` → the values, `range` → its bounds, `eq` → the value. */
export type ListingFilters = Readonly<
  Record<string, readonly (string | boolean)[] | RangeValue | string | boolean>
>;

/** A change to the filters; `undefined` clears a filter. */
export type ListingFiltersPatch = Record<string, ListingFilters[string] | undefined>;

export const DEFAULT_LISTING_FILTERS: ListingFilters = {};

/** Unset: absent, an empty list, or a range with neither bound. */
const unset = (value: ListingFilters[string] | undefined) =>
  value === undefined || (Array.isArray(value) && !value.some((item) => item !== undefined));

/** Drops cleared filters so the object holds only set ones. */
export function applyFiltersPatch(
  filters: ListingFilters,
  patch: ListingFiltersPatch,
): ListingFilters {
  return Object.fromEntries(
    Object.entries({ ...filters, ...patch }).filter(([, value]) => !unset(value)),
  ) as ListingFilters;
}

type Cql2 = { op: string; args: unknown[] };

const property = (name: string) => ({ property: name });

/** `or`, as `and`, takes two or more. */
const joined = (op: "and" | "or", args: Cql2[]): Cql2 =>
  args.length === 1 && args[0] ? args[0] : { op, args };

const startsWith = (name: string, codes: readonly unknown[]): Cql2 =>
  joined(
    "or",
    codes.map((code) => ({ op: "like", args: [property(name), `${code}%`] })),
  );

/**
 * The filters as the CQL2-JSON the platform's list takes (`filter`): `in` → in, a range →
 * `>=` and `<=` on its set bounds, `eq` → `=`, `prefix` → `like '<code>%'`, any of several codes joined by `or`; all of
 * them joined by `and`. `undefined` when none is set.
 */
export function toCql2(filters: ListingFilters): string | undefined {
  const args = LISTING_FILTERS.flatMap((filter): Cql2[] => {
    const value = filters[filter.name];
    if (unset(value)) return [];
    if (filter.op === "in") return [{ op: "in", args: [property(filter.name), value] }];
    if (filter.op === "prefix") return [startsWith(filter.name, [value].flat())];
    if (filter.op === "range") {
      const [low, high] = value as RangeValue;
      return [
        ...(low === undefined ? [] : [{ op: ">=", args: [property(filter.name), low] }]),
        ...(high === undefined ? [] : [{ op: "<=", args: [property(filter.name), high] }]),
      ];
    }
    return [{ op: "=", args: [property(filter.name), value] }];
  });
  return args.length === 0 ? undefined : JSON.stringify(joined("and", args));
}
